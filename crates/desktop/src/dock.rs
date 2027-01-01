//! The dock window: where it sits, what it listens to, and what the mouse does.

use std::cell::{Cell, RefCell};

use cd_core::dock::{Click, Item, Layout, Model, Pin, Window};
use cd_core::{settings, tint};
use windows::UI::Color;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA,
    SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyMenu,
    DestroyWindow, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, GetCursorPos, GetForegroundWindow,
    GetWindowRect, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE, MF_SEPARATOR, MF_STRING,
    PBT_APMRESUMEAUTOMATIC, PostMessageW, RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW,
    SPI_SETDESKWALLPAPER, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, TPM_BOTTOMALIGN, TPM_CENTERALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_POWERBROADCAST, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::apps;
use crate::glass::Glass;

const CLASS: PCWSTR = w!("CustomDesktop.Dock");
const APPBAR: u32 = WM_APP + 10;
const PLACE: u32 = WM_APP + 11;
const REFRESH_TIMER: usize = 1;
/// Opening one app can cause dozens of events. Waiting a moment turns them into one redraw.
const REFRESH_DELAY: u32 = 30;

struct Dock {
    window: HWND,
    settings: settings::Dock,
    look: settings::Look,
    /// Worked out from the wallpaper, so it is only done again when that changes.
    color: tint::Color,
    glass: Glass,
    model: Model,
    pins: Vec<Pin>,
    known: Vec<Window>,
    layout: Layout,
    reserved: bool,
    fullscreen: bool,
    hovered: Option<usize>,
    pressed: Option<usize>,
    shell_message: u32,
    cloak_events: HWINEVENTHOOK,
}

/// What a pin or unpin asks the app to save.
pub type SavePins = fn(Vec<String>);

thread_local! {
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
    static SAVE: Cell<Option<SavePins>> = const { Cell::new(None) };
}

/// Windows can call back into us in the middle of something. Those calls are skipped, because
/// whatever is already running finishes with an up-to-date dock anyway.
fn with<R>(act: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCK.with(|dock| dock.try_borrow_mut().ok().and_then(|mut dock| dock.as_mut().map(act)))
}

fn post(window: HWND, message: u32) {
    let _ = unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) };
}

pub fn open(
    module: HINSTANCE,
    settings: &settings::Dock,
    look: &settings::Look,
    save: SavePins,
) -> Result<()> {
    SAVE.set(Some(save));
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        // Fails harmlessly when the dock is turned off and on again.
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            CLASS,
            w!("Dock"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )?;
        let glass = Glass::new(window).inspect_err(|_| {
            let _ = DestroyWindow(window);
        })?;
        let mut dock = Dock {
            window,
            settings: settings.clone(),
            look: look.clone(),
            color: apps::glass_color(&look.glass_color),
            glass,
            model: Model::default(),
            pins: settings.pinned.iter().map(|pin| apps::read_pin(pin)).collect(),
            known: Vec::new(),
            layout: Layout::new(settings, 1.0, &[]),
            reserved: false,
            fullscreen: false,
            hovered: None,
            pressed: None,
            shell_message: RegisterWindowMessageW(w!("SHELLHOOK")),
            cloak_events: SetWinEventHook(
                EVENT_OBJECT_CLOAKED,
                EVENT_OBJECT_UNCLOAKED,
                None,
                Some(cloaked),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ),
        };
        let _ = RegisterShellHookWindow(window);
        dock.refresh(true);
        log::info!("dock open with {} apps", dock.model.items().len());
        DOCK.set(Some(dock));
    }
    Ok(())
}

pub fn close() {
    let Some(mut dock) = DOCK.take() else { return };
    dock.release_space();
    unsafe {
        let _ = UnhookWinEvent(dock.cloak_events);
        let _ = DeregisterShellHookWindow(dock.window);
        let window = dock.window;
        drop(dock);
        let _ = DestroyWindow(window);
    }
}

pub fn is_open() -> bool {
    DOCK.with(|dock| dock.try_borrow().is_ok_and(|dock| dock.is_some()))
}

pub fn apply(settings: &settings::Dock, look: &settings::Look) {
    with(|dock| {
        if look.glass_color != dock.look.glass_color {
            dock.color = apps::glass_color(&look.glass_color);
        }
        dock.look = look.clone();
        if settings.pinned != dock.settings.pinned {
            dock.pins = settings.pinned.iter().map(|pin| apps::read_pin(pin)).collect();
        }
        dock.settings = settings.clone();
        dock.refresh(true);
    });
}

/// Explorer restarted and has forgotten that we reserved space.
pub fn explorer_restarted() {
    with(|dock| {
        dock.reserved = false;
        dock.refresh(true);
    });
}

unsafe extern "system" fn cloaked(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == 0 && child == 0 {
        with(Dock::refresh_soon);
    }
}

impl Dock {
    fn refresh_soon(&mut self) {
        unsafe { SetTimer(Some(self.window), REFRESH_TIMER, REFRESH_DELAY, None) };
    }

    fn refresh(&mut self, force: bool) {
        self.known = apps::windows(&self.known);
        let active = unsafe { GetForegroundWindow() }.0 as isize;
        if self.model.update(&self.pins, &self.known, Some(active)) || force {
            self.place();
        }
    }

    /// Works out the size, reserves the space, moves the window and draws.
    fn place(&mut self) {
        let (screen, work, scale) = primary_monitor();
        self.layout = Layout::new(&self.settings, scale, self.model.items());
        let bottom = if self.settings.reserve_space {
            self.reserve_space(screen)
        } else {
            self.release_space();
            work.bottom
        };
        let (width, height) = (self.layout.width(), self.layout.height());
        let x = (screen.left + screen.right - width) / 2;
        let y = bottom - self.layout.gap - height;
        let empty = self.model.items().is_empty();
        unsafe {
            let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE);
        }
        if self.glass.lost() {
            log::warn!("the graphics driver restarted, drawing again from scratch");
            match Glass::new(self.window) {
                Ok(glass) => self.glass = glass,
                Err(error) => log::error!("could not start drawing again: {error}"),
            }
        }
        let tint::Color { r, g, b } = self.color;
        let tint = Color { A: tint::alpha(self.look.glass_strength), R: r, G: g, B: b };
        if let Err(error) = self.glass.draw(self.model.items(), &self.layout, tint) {
            log::error!("could not draw the dock: {error}");
        }
        // The icons were made again, so grow the one that is still under the mouse.
        self.hovered = None;
        self.pressed = None;
        self.hover(self.under_mouse());
        let show = !empty && !self.fullscreen;
        let _ = unsafe { ShowWindow(self.window, if show { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
    }

    fn bar(&self) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.window,
            uCallbackMessage: APPBAR,
            uEdge: ABE_BOTTOM,
            ..Default::default()
        }
    }

    /// Asks Windows to keep a strip free, so maximized windows stop above the dock. Returns the
    /// bottom of that strip, which is the top of the Windows taskbar while that is still there.
    fn reserve_space(&mut self, screen: RECT) -> i32 {
        unsafe {
            if !self.reserved {
                self.reserved = SHAppBarMessage(ABM_NEW, &mut self.bar()) != 0;
            }
            let strip = self.layout.strip();
            let mut bar = self.bar();
            bar.rc = RECT { top: screen.bottom - strip, ..screen };
            SHAppBarMessage(ABM_QUERYPOS, &mut bar);
            bar.rc.top = bar.rc.bottom - strip;
            SHAppBarMessage(ABM_SETPOS, &mut bar);
            bar.rc.bottom
        }
    }

    fn release_space(&mut self) {
        if std::mem::take(&mut self.reserved) {
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut self.bar()) };
        }
    }

    fn hover(&mut self, index: Option<usize>) {
        if index == self.hovered {
            return;
        }
        if let Some(old) = self.hovered {
            self.glass.hover(old, false);
        }
        if let Some(new) = index {
            self.glass.hover(new, true);
        }
        self.hovered = index;
    }

    fn under_mouse(&self) -> Option<usize> {
        let (mut mouse, mut place) = (POINT::default(), RECT::default());
        unsafe {
            GetCursorPos(&mut mouse).ok()?;
            GetWindowRect(self.window, &mut place).ok()?;
        }
        self.layout.hit(mouse.x - place.left, mouse.y - place.top)
    }

    fn wallpaper_changed(&mut self) {
        let color = apps::glass_color(&self.look.glass_color);
        if color != self.color {
            self.color = color;
            self.place();
        }
    }

    fn mouse_moved(&mut self, x: i32, y: i32) {
        if self.hovered.is_none() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        self.hover(self.layout.hit(x, y));
    }
}

fn primary_monitor() -> (RECT, RECT, f32) {
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut unused) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        (info.rcMonitor, info.rcWork, dpi as f32 / 96.0)
    }
}

/// Shows a menu just above the dock. Must not be called from inside `with`.
fn pick(window: HWND, choices: &[Option<String>]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (index, choice) in choices.iter().enumerate() {
            let _ = match choice {
                // A lone & would turn the next letter into a shortcut.
                Some(text) => {
                    AppendMenuW(menu, MF_STRING, index + 1, &HSTRING::from(text.replace('&', "&&")))
                }
                None => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
            };
        }
        let before = GetForegroundWindow();
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_CENTERALIGN;
        let picked = TrackPopupMenu(menu, flags, cursor.x, cursor.y, None, window, None).0 as usize;
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(before);
        picked.checked_sub(1)
    }
}

fn shorten(title: String) -> String {
    if title.chars().count() <= 60 { title } else { title.chars().take(59).chain(['…']).collect() }
}

fn click(window: HWND, item: Item) {
    match item.click() {
        Click::Launch => apps::launch(&item.launch),
        Click::Activate(target) => apps::activate(target),
        Click::Minimize(target) => apps::minimize(target),
        Click::Choose => {
            let titles: Vec<_> =
                item.windows.iter().map(|window| Some(shorten(apps::title(*window)))).collect();
            if let Some(index) = pick(window, &titles) {
                apps::activate(item.windows[index]);
            }
        }
    }
}

fn menu(window: HWND, item: Item) {
    let open = if item.windows.is_empty() { item.name.clone() } else { "New window".into() };
    let pin = if item.pinned { "Unpin from dock" } else { "Pin to dock" };
    let mut choices = vec![Some(open), Some(pin.into())];
    match item.windows.len() {
        0 => {}
        1 => choices.extend([None, Some("Close window".into())]),
        count => choices.extend([None, Some(format!("Close all {count} windows"))]),
    }
    match pick(window, &choices) {
        Some(0) => apps::launch(&item.launch),
        Some(1) => {
            let pins = with(|dock| {
                let mut pins = dock.settings.pinned.clone();
                if item.pinned {
                    pins.retain(|pin| *pin != item.launch);
                } else {
                    pins.push(item.launch);
                }
                pins
            });
            if let (Some(pins), Some(save)) = (pins, SAVE.get()) {
                save(pins);
            }
        }
        Some(_) => item.windows.into_iter().for_each(apps::close),
        None => {}
    }
}

fn point(lparam: LPARAM) -> (i32, i32) {
    (i32::from(lparam.0 as i16), i32::from((lparam.0 >> 16) as i16))
}

fn item_at(lparam: LPARAM) -> Option<(usize, Item)> {
    let (x, y) = point(lparam);
    with(|dock| dock.layout.hit(x, y).and_then(|index| Some((index, dock.model.items().get(index)?.clone()))))
        .flatten()
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = point(lparam);
            with(|dock| dock.mouse_moved(x, y));
        }
        WM_MOUSELEAVE => {
            with(|dock| {
                dock.hover(None);
                dock.pressed = None;
            });
        }
        WM_LBUTTONDOWN => {
            with(|dock| {
                let (x, y) = point(lparam);
                dock.pressed = dock.layout.hit(x, y);
                if let Some(index) = dock.pressed {
                    dock.glass.press(index);
                }
            });
        }
        WM_LBUTTONUP => {
            let pressed = with(|dock| dock.pressed.take()).flatten();
            if let Some(index) = pressed {
                with(|dock| dock.glass.hover(index, dock.hovered == Some(index)));
            }
            // Sliding off an icon before letting go cancels the click.
            if let Some((index, item)) = item_at(lparam)
                && pressed == Some(index)
            {
                click(window, item);
            }
        }
        WM_MBUTTONUP => {
            if let Some((_, item)) = item_at(lparam) {
                apps::launch(&item.launch);
            }
        }
        WM_RBUTTONUP => {
            if let Some((_, item)) = item_at(lparam) {
                menu(window, item);
            }
        }
        WM_TIMER if wparam.0 == REFRESH_TIMER => {
            let _ = unsafe { KillTimer(Some(window), REFRESH_TIMER) };
            with(|dock| dock.refresh(false));
        }
        APPBAR => match wparam.0 as u32 {
            ABN_POSCHANGED => post(window, PLACE),
            ABN_FULLSCREENAPP => {
                with(|dock| dock.fullscreen = lparam.0 != 0);
                post(window, PLACE);
            }
            _ => {}
        },
        PLACE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            with(|dock| dock.refresh(true));
        }
        WM_SETTINGCHANGE if wparam.0 as u32 == SPI_SETDESKWALLPAPER.0 => {
            with(Dock::wallpaper_changed);
        }
        WM_POWERBROADCAST if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC => post(window, PLACE),
        _ if with(|dock| dock.shell_message) == Some(message) => {
            with(Dock::refresh_soon);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
