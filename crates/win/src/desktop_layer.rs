//! Keeps windows on the desktop: above the wallpaper and the icons, below everything else.
//!
//! Each widget stays an ordinary top-level window. It is put directly in front of the window that
//! holds the desktop icons, and again whenever Windows moves that one. Nothing here runs unless
//! Windows reports a change. `docs/desktop-layer.md` has the reasons and the known weak spots.
//!
//! The idea of following the icons' window is Rainmeter's (GPL-2.0-or-later). No code was copied.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXCLUDED_FROM_PEEK, DwmSetWindowAttribute};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, FindWindowExW, GW_HWNDPREV,
    GetDesktopWindow, GetShellWindow, GetWindow, GetWindowThreadProcessId, HWND_TOP, IsWindowVisible,
    MA_NOACTIVATE, OBJID_WINDOW, RegisterWindowMessageW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WINDOW_EX_STYLE, WINDOW_STYLE, WINDOWPOS, WINEVENT_OUTOFCONTEXT,
    WM_MOUSEACTIVATE, WM_NCDESTROY, WM_WINDOWPOSCHANGING, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, Error, PCWSTR, Result, w};

/// Create widget windows with these styles.
pub const STYLE: WINDOW_STYLE = WS_POPUP;
pub const EXTRA_STYLE: WINDOW_EX_STYLE =
    WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOREDIRECTIONBITMAP.0);

const ICONS: PCWSTR = w!("SHELLDLL_DefView");

/// How many windows to look at, at most, when checking the order.
const FARTHEST: usize = 4096;

#[derive(Default)]
struct Layer {
    /// From front to back.
    widgets: Vec<HWND>,
    hooks: Vec<HWINEVENTHOOK>,
    explorer: u32,
}

thread_local! {
    static LAYER: RefCell<Layer> = RefCell::default();
    /// Set while the move is ours. Every other attempt to change the order is refused.
    static PLACING: Cell<bool> = const { Cell::new(false) };
}

/// A window that stays on the desktop until this is dropped or the window is destroyed. The
/// thread that made the window has to keep handling its messages.
pub struct OnDesktop {
    window: HWND,
    /// Windows wants all of this on the window's own thread.
    _not_send: PhantomData<*const ()>,
}

impl OnDesktop {
    pub fn new(window: HWND) -> Result<Self> {
        unsafe { SetWindowSubclass(window, Some(widget_proc), 1, 0) }.ok()?;
        // "Peek at desktop" would make it an empty frame otherwise.
        let on = BOOL(1);
        let _ = unsafe { DwmSetWindowAttribute(window, DWMWA_EXCLUDED_FROM_PEEK, (&raw const on).cast(), 4) };
        LAYER.with_borrow_mut(|layer| layer.widgets.push(window));
        let desktop = Self { window, _not_send: PhantomData };
        listen()?;
        place();
        Ok(desktop)
    }
}

impl Drop for OnDesktop {
    fn drop(&mut self) {
        forget(self.window);
    }
}

fn forget(window: HWND) {
    let _ = unsafe { RemoveWindowSubclass(window, Some(widget_proc), 1) };
    let hooks = LAYER.with_borrow_mut(|layer| {
        layer.widgets.retain(|widget| *widget != window);
        if layer.widgets.is_empty() { std::mem::take(layer).hooks } else { Vec::new() }
    });
    unhook(hooks);
}

fn unhook(hooks: Vec<HWINEVENTHOOK>) {
    for hook in hooks {
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

/// The top-level window with the desktop icons. Usually `Progman`. Before Windows 11 24H2 the
/// icons move into a `WorkerW` as soon as a program draws behind them or the desktop is shown.
fn icons_window() -> Option<HWND> {
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return None;
        }
        if FindWindowExW(Some(shell), None, ICONS, None).is_ok() {
            return Some(shell);
        }
        let mut previous = None;
        while let Ok(worker) = FindWindowExW(None, previous, w!("WorkerW"), None) {
            if FindWindowExW(Some(worker), None, ICONS, None).is_ok() {
                return Some(worker);
            }
            previous = Some(worker);
        }
        None
    }
}

/// Starts listening, or starts again after Explorer did.
fn listen() -> Result<()> {
    let mut explorer = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut explorer)) };
    if LAYER.with_borrow(|layer| !layer.hooks.is_empty() && layer.explorer == explorer) {
        return Ok(());
    }
    let hook = |from, to, process| {
        let hook =
            unsafe { SetWinEventHook(from, to, None, Some(on_event), process, 0, WINEVENT_OUTOFCONTEXT) };
        if hook.is_invalid() { Err(Error::from_thread()) } else { Ok(hook) }
    };
    let mut hooks = vec![hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0)?];
    if explorer != 0 {
        hooks.push(hook(EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER, explorer)?);
    }
    let old = LAYER.with_borrow_mut(|layer| {
        layer.explorer = explorer;
        std::mem::replace(&mut layer.hooks, hooks)
    });
    unhook(old);
    Ok(())
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // Explorer also reports every menu and button of its own.
    let matters = match event {
        EVENT_SYSTEM_FOREGROUND => true,
        EVENT_OBJECT_REORDER => window == unsafe { GetDesktopWindow() },
        EVENT_OBJECT_SHOW => object == OBJID_WINDOW.0 && Some(window) == icons_window(),
        _ => false,
    };
    if matters {
        log::trace!("desktop event {event:#x}");
        place();
    }
}

/// Puts the widgets directly in front of the icons' window, unless they are there already.
fn place() {
    let widgets = LAYER.with_borrow(|layer| layer.widgets.clone());
    // Without Explorer there is no desktop to be in front of. They stay where they are.
    let Some(icons) = icons_window() else { return };
    let above = |window| unsafe { GetWindow(window, GW_HWNDPREV) }.ok();
    // The order can change while we look at it, so this has to end by itself.
    let in_front = || std::iter::successors(above(icons), |window| above(*window)).take(FARTHEST);

    let in_place = in_front()
        .take_while(|window| widgets.contains(window) || !unsafe { IsWindowVisible(*window) }.as_bool())
        .filter(|window| widgets.contains(window))
        .count();
    if in_place == widgets.len() {
        return;
    }

    let behind = in_front().find(|window| !widgets.contains(window));
    let mut behind = behind.unwrap_or(HWND_TOP);
    log::debug!("putting {} widgets back on the desktop", widgets.len());
    PLACING.set(true);
    for widget in widgets {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        match unsafe { SetWindowPos(widget, Some(behind), 0, 0, 0, 0, flags) } {
            Ok(()) => behind = widget,
            Err(error) => log::warn!("a widget could not be put on the desktop: {error}"),
        }
    }
    PLACING.set(false);
}

unsafe extern "system" fn widget_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    thread_local! {
        /// Explorer sends this to every window once it has started again.
        static EXPLORER_STARTED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    }
    match message {
        WM_WINDOWPOSCHANGING if !PLACING.get() => {
            let change = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
            change.flags |= SWP_NOZORDER;
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_NCDESTROY => forget(window),
        _ if message == EXPLORER_STARTED.with(|message| *message) => {
            if let Err(error) = listen() {
                log::error!("widgets will not follow the desktop: {error}");
            }
            place();
        }
        _ => {}
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}
