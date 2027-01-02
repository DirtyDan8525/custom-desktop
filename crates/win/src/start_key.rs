//! Opens our Start menu when the Windows key is pressed alone.
//!
//! The usual way is a keyboard hook. Every key on the PC then waits for our answer, and Windows drops a
//! slow hook without telling us. This does not do that. It listens to a copy of the keys (raw input), so
//! nothing ever waits for us, and no key is held back or changed. To keep Windows' own menu closed it
//! presses a key that does not exist while the Windows key is down, as AutoHotkey and PowerToys do.
//!
//! That also hands the key back by itself. If we crash, hang, are late or may not press keys (an app
//! that runs as administrator is in front), then nothing is pressed and Windows opens its own menu.
//!
//! Anti-cheat software distrusts programs that press keys. EA does not start Battlefield 6 while
//! AutoHotkey runs, yet allows Keyboard Manager from PowerToys, which also hooks the keyboard. Nobody
//! says what is allowed for a new program like ours. So while anything is full screen we stop listening
//! and press nothing at all. A game in a window is not noticed, which is one reason this is off by
//! default.
//!
//! - Hooks are dropped silently, and raw input is advised instead:
//!   <https://learn.microsoft.com/windows/win32/winmsg/lowlevelkeyboardproc>
//! - Pressing an unassigned key: <https://www.autohotkey.com/docs/v2/lib/A_MenuMaskKey.htm>
//! - EA on AutoHotkey:
//!   <https://www.ea.com/games/battlefield/battlefield-6/news/battlefield-6-anticheat-update-season-4>
//! - EA on Keyboard Manager:
//!   <https://forums.ea.com/discussions/ea-forums-general-discussion-en/ea-javelin-anticheat--recent-software-blocks/12218073>
//!
//! Only whether a key is a Windows key is looked at. Which other keys are pressed is never kept.

use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use std::thread::JoinHandle;

use cd_core::start::lone_key::{Action, LoneKey, Press};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RegisterRawInputDevices,
};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GWL_STYLE,
    GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect, HWND_MESSAGE,
    KillTimer, MSG, PostMessageW, PostThreadMessageW, RI_KEY_BREAK, RegisterClassW, SMTO_ABORTIFHUNG,
    SMTO_BLOCK, SendMessageTimeoutW, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE, WINEVENT_OUTOFCONTEXT,
    WM_INPUT, WM_NULL, WM_QUIT, WM_TIMER, WNDCLASSW, WS_CAPTION,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("CustomDesktop.StartKey");

/// Microsoft lists this key code as unassigned.
const NO_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
/// Marks the press as ours.
const OURS: u32 = 0x4344_534B;

/// How long our menu may take to answer before the key is left to Windows. Must be well below the
/// length of a quick tap.
const ANSWER_MS: u32 = 20;
/// A game first comes to the front and only then fills the screen, so look again after this. While
/// something is full screen, keep looking this often: leaving full screen does not change what is in front.
const LOOK_AGAIN_MS: u32 = 2_000;

/// Listens until dropped. Then the key belongs to Windows again.
pub struct StartKey {
    id: u32,
    thread: Option<JoinHandle<()>>,
}

impl StartKey {
    /// Posts `message` to `owner` each time our menu should open or close. Only call this when the
    /// setting is on.
    pub fn listen(owner: HWND, message: u32) -> windows::core::Result<Self> {
        let owner = owner.0 as isize;
        let (ready, started) = mpsc::channel();
        let thread = std::thread::Builder::new().name("start-key".into()).spawn(move || {
            let (window, hook) = match start(HWND(owner as _), message) {
                Ok(started) => started,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
            run(window, hook);
        })?;
        match started.recv() {
            Ok(Ok(id)) => Ok(Self { id, thread: Some(thread) }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(std::io::Error::other("the start-key thread stopped").into()),
        }
    }
}

impl Drop for StartKey {
    fn drop(&mut self) {
        let asked = unsafe { PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let (Ok(()), Some(thread)) = (asked, self.thread.take()) {
            let _ = thread.join();
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Setup {
    window: HWND,
    owner: HWND,
    message: u32,
}

// Each thread has its own, and only the start-key thread uses them.
thread_local! {
    static SETUP: Cell<Setup> = Cell::new(Setup::default());
    static LISTENING: Cell<bool> = const { Cell::new(false) };
    static KEY: RefCell<LoneKey> = RefCell::new(LoneKey::default());
}

fn start(owner: HWND, message: u32) -> windows::core::Result<(HWND, HWINEVENTHOOK)> {
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // Fails when it was registered by an earlier listener, and then it is still there.
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module),
            None,
        )?;
        SETUP.set(Setup { window, owner, message });
        if let Err(error) = register(RIDEV_INPUTSINK, window) {
            let _ = DestroyWindow(window);
            return Err(error);
        }
        LISTENING.set(true);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(front_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.is_invalid() {
            // Without it we would not notice games, so the key stays with Windows.
            listen_if(false);
            let _ = DestroyWindow(window);
            return Err(std::io::Error::other("cannot tell when a game starts").into());
        }
        update();
        Ok((window, hook))
    }
}

fn run(window: HWND, hook: HWINEVENTHOOK) {
    unsafe {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        let _ = UnhookWinEvent(hook);
        listen_if(false);
        let _ = DestroyWindow(window);
    }
}

fn register(flags: RAWINPUTDEVICE_FLAGS, window: HWND) -> windows::core::Result<()> {
    // Page 1, usage 6: keyboards.
    let keyboards = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: flags, hwndTarget: window };
    unsafe { RegisterRawInputDevices(&[keyboards], size_of::<RAWINPUTDEVICE>() as u32) }
}

fn listen_if(wanted: bool) {
    if LISTENING.get() == wanted {
        return;
    }
    let done = if wanted {
        register(RIDEV_INPUTSINK, SETUP.get().window)
    } else {
        register(RIDEV_REMOVE, HWND::default())
    };
    KEY.take();
    match done {
        Ok(()) => LISTENING.set(wanted),
        Err(error) => log::error!("could not change who gets the Windows key: {error}"),
    }
}

fn update() {
    listen_if(!full_screen());
    if !LISTENING.get() {
        look_again();
    }
}

fn look_again() {
    // Starting a timer that is already running only starts it over.
    unsafe { SetTimer(Some(SETUP.get().window), 1, LOOK_AGAIN_MS, None) };
}

unsafe extern "system" fn front_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    update();
    look_again();
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_INPUT if LISTENING.get() => {
            if let Some(press) = read(HRAWINPUT(lparam.0 as _)) {
                act(press);
            }
        }
        WM_TIMER => {
            let _ = unsafe { KillTimer(Some(window), wparam.0) };
            update();
        }
        _ => {}
    }
    // Windows also wants to see WM_INPUT, to clean up after it.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn read(input: HRAWINPUT) -> Option<Press> {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let header = size_of::<RAWINPUTHEADER>() as u32;
    let read = unsafe { GetRawInputData(input, RID_INPUT, Some((&raw mut raw).cast()), &mut size, header) };
    if read == u32::MAX || read == 0 || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return None;
    }
    let key = unsafe { raw.data.keyboard };
    let up = u32::from(key.Flags) & RI_KEY_BREAK != 0;
    let right = key.VKey == VK_RWIN.0;
    match VIRTUAL_KEY(key.VKey) {
        NO_KEY if key.ExtraInformation == OURS => (!up).then_some(Press::Ours),
        // Some keyboards send this along with other keys. It means nothing.
        VIRTUAL_KEY(0xFF) => None,
        VK_LWIN | VK_RWIN if up => Some(Press::Up { right, others: any_held() }),
        VK_LWIN | VK_RWIN => {
            let others = held(VK_CONTROL) || held(VK_SHIFT) || held(VK_MENU);
            Some(Press::Down { right, others })
        }
        _ => Some(Press::Other),
    }
}

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0.into()) < 0 }
}

/// Whether any key is down now, apart from the Windows keys, our own, and the buttons of mice (below 8)
/// and game controllers (C3 to DA).
fn any_held() -> bool {
    (0x08..0xFF)
        .filter(|key| !(0xC3..=0xDA).contains(key))
        .map(VIRTUAL_KEY)
        .any(|key| ![VK_LWIN, VK_RWIN, NO_KEY].contains(&key) && held(key))
}

fn act(press: Press) {
    let action = KEY.with_borrow_mut(|key| key.press(press));
    let Setup { owner, message, .. } = SETUP.get();
    match action {
        Action::Nothing => {}
        // A game can fill the screen without coming to the front again, so look once more.
        Action::Cover if full_screen() => update(),
        Action::Cover if answers(owner) => cover(),
        Action::Cover => log::warn!("our Start menu does not answer, so Windows opens its own"),
        Action::Toggle => {
            if let Err(error) = unsafe { PostMessageW(Some(owner), message, WPARAM(0), LPARAM(0)) } {
                log::error!("could not open our Start menu: {error}");
            }
        }
    }
}

/// False when our own window hangs or is gone.
fn answers(owner: HWND) -> bool {
    let how = SMTO_ABORTIFHUNG | SMTO_BLOCK;
    unsafe { SendMessageTimeoutW(owner, WM_NULL, WPARAM(0), LPARAM(0), how, ANSWER_MS, None) }.0 != 0
}

fn cover() {
    send(&[(NO_KEY, false), (NO_KEY, true)], OURS);
}

/// Each key with whether it goes up.
fn send(keys: &[(VIRTUAL_KEY, bool)], mark: u32) -> u32 {
    let inputs: Vec<_> = keys
        .iter()
        .map(|&(key, up)| {
            let flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
            let ki =
                KEYBDINPUT { wVk: key, dwFlags: flags, dwExtraInfo: mark as usize, ..Default::default() };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        })
        .collect();
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) }
}

/// Whether a game, or anything else, fills the screen. Videos count too, because Windows cannot tell
/// them apart.
fn full_screen() -> bool {
    if unsafe { SHQueryUserNotificationState() } == Ok(QUNS_RUNNING_D3D_FULL_SCREEN) {
        return true;
    }
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return false;
    }
    let mut class = [0; 64];
    let length = unsafe { GetClassNameW(front, &mut class) };
    // The desktop itself fills the screen.
    if ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&class[..length.max(0) as usize]).as_str()) {
        return false;
    }
    // With the taskbar hidden a maximized window can fill the screen too, but it keeps its title bar.
    let style = unsafe { GetWindowLongPtrW(front, GWL_STYLE) } as u32;
    if style & WS_CAPTION.0 == WS_CAPTION.0 {
        return false;
    }
    let mut window = RECT::default();
    let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let known = unsafe {
        GetWindowRect(front, &mut window).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool()
    };
    known && fills(&window, &monitor.rcMonitor)
}

fn fills(window: &RECT, monitor: &RECT) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PM_REMOVE, PeekMessageW, SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER,
        SetForegroundWindow, SetWindowPos, WM_APP, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };

    use super::*;

    const TOGGLE: u32 = WM_APP + 7;

    /// Windows allows one listener for the whole program, so these tests take turns.
    static TURN: Mutex<()> = Mutex::new(());

    /// Straight to the output, so it is in the log of a passing test too.
    fn report(text: &str) {
        let _ = writeln!(std::io::stderr(), "start key: {text}");
    }

    fn window(style: WINDOW_STYLE, width: i32, height: i32) -> HWND {
        unsafe {
            let class = w!("STATIC");
            CreateWindowExW(WS_EX_TOPMOST, class, None, style, 0, 0, width, height, None, None, None, None)
        }
        .unwrap()
    }

    /// Keeps our windows answering, and counts how often the menu would open or close.
    fn wait(time: u64) -> usize {
        let (until, mut count) = (Instant::now() + Duration::from_millis(time), 0);
        let mut message = MSG::default();
        while Instant::now() < until {
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                count += usize::from(message.message == TOGGLE);
                unsafe { DispatchMessageW(&message) };
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        count
    }

    fn tap(keys: &[VIRTUAL_KEY]) -> usize {
        let mut count = 0;
        for key in keys {
            assert_eq!(send(&[(*key, false)], 0), 1);
            count += wait(80);
        }
        for key in keys.iter().rev() {
            send(&[(*key, true)], 0);
            count += wait(80);
        }
        count + wait(300)
    }

    fn front() -> String {
        let mut class = [0; 64];
        let length = unsafe { GetClassNameW(GetForegroundWindow(), &mut class) };
        String::from_utf16_lossy(&class[..length.max(0) as usize])
    }

    fn close_windows_menu() {
        if front() == "Windows.UI.Core.CoreWindow" {
            tap(&[VK_ESCAPE]);
        }
        wait(500);
        report(&format!("in front after closing the menu of Windows: {:?}", front()));
    }

    /// Presses the real Windows key, so it only runs where nobody is working.
    #[test]
    fn with_real_key_presses() {
        if std::env::var_os("CI").is_none() {
            return report("skipped, because it would press keys on this PC");
        }
        let _turn = TURN.lock();
        let menu = window(WS_POPUP | WS_VISIBLE, 200, 100);
        let key = StartKey::listen(menu, TOGGLE).unwrap();
        wait(300);
        report(&format!("in front before: {:?}", front()));

        assert_eq!(tap(&[VK_LWIN]), 1, "alone");
        assert_eq!(front(), "Static", "Windows opened its own menu as well");
        report(&format!("may come to the front: {:?}", unsafe { SetForegroundWindow(menu) }));
        assert_eq!(tap(&[VK_RWIN]), 1, "the right one");

        // F24 does nothing on any PC.
        let f24 = VIRTUAL_KEY(0x87);
        assert_eq!(tap(&[VK_LWIN, f24]), 0, "a shortcut");
        for (key, up) in [(VK_LWIN, false), (f24, false), (VK_LWIN, true), (f24, true)] {
            send(&[(key, up)], 0);
            assert_eq!(wait(80), 0, "a shortcut with the Windows key released first");
        }
        assert_eq!(tap(&[VK_SHIFT, VK_LWIN]), 0, "after Shift");
        assert_eq!(tap(&[VK_LWIN]), 1, "alone again");

        // A game fills the screen.
        let size = |which| unsafe { GetSystemMetrics(which) };
        let (width, height) = (size(SM_CXSCREEN), size(SM_CYSCREEN));
        let game = window(WS_POPUP | WS_VISIBLE, width, height);
        report(&format!("the game came to the front: {:?}", unsafe { SetForegroundWindow(game) }));
        wait(500);
        assert!(full_screen());
        assert_eq!(wait(u64::from(LOOK_AGAIN_MS) + 500), 0);
        // It leaves full screen while staying in front, and nothing tells us.
        let resize = |height| unsafe { SetWindowPos(game, None, 0, 0, width, height, SWP_NOZORDER) }.unwrap();
        resize(height / 2);
        wait(u64::from(LOOK_AGAIN_MS) + 500);
        assert_eq!(tap(&[VK_LWIN]), 1, "after leaving full screen");
        // It fills the screen again.
        resize(height);
        assert!(full_screen());
        assert_eq!(tap(&[VK_LWIN]), 0, "in a game");
        report(&format!("in front after the key in a game: {:?}", front()));
        close_windows_menu();
        let _ = unsafe { DestroyWindow(game) };
        wait(500);

        // Our menu hangs: it does not answer while this thread sleeps.
        send(&[(VK_LWIN, false)], 0);
        std::thread::sleep(Duration::from_millis(200));
        send(&[(VK_LWIN, true)], 0);
        assert_eq!(wait(1000), 0, "while hanging");
        report(&format!("in front after hanging: {:?}", front()));
        close_windows_menu();

        drop(key);
        assert_eq!(tap(&[VK_LWIN]), 0, "switched off");
        // Left open, it would be in the way of whatever runs next.
        close_windows_menu();
        let _ = unsafe { DestroyWindow(menu) };
    }

    #[test]
    fn can_be_switched_on_and_off() {
        let _turn = TURN.lock();
        // Window messages for no window fail, and that is fine here.
        drop(StartKey::listen(HWND::default(), TOGGLE).unwrap());
    }

    #[test]
    fn only_a_window_over_the_whole_monitor_fills_it() {
        let rect = |left, top, right, bottom| RECT { left, top, right, bottom };
        let monitor = rect(0, 0, 1920, 1080);
        assert!(fills(&monitor, &monitor));
        assert!(fills(&rect(-8, -8, 1928, 1088), &monitor));
        assert!(!fills(&rect(0, 0, 1920, 1032), &monitor));
    }
}
