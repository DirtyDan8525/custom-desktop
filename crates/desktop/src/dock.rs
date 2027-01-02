//! The dock window: where it sits, what it listens to, and what the mouse does.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use cd_core::autohide::{self, AutoHide, Place};
use cd_core::dock::{Click, Item, Layout, Model, Pin, Window};
use cd_core::{screen, settings};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA,
    SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyMenu,
    DestroyWindow, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_UNCLOAKED, GetCursorPos,
    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST, IDC_ARROW, KillTimer,
    LoadCursorW, MA_NOACTIVATE, MF_SEPARATOR, MF_STRING, PBT_APMRESUMEAUTOMATIC, PostMessageW,
    RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TPM_BOTTOMALIGN,
    TPM_CENTERALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DPICHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_POWERBROADCAST, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::dock_view::{DockView, FLOW};
use crate::edge::Edge;
use crate::{apps, fullscreen, monitor, report};

const CLASS: PCWSTR = w!("CustomDesktop.Dock");
const APPBAR: u32 = WM_APP + 10;
const PLACE: u32 = WM_APP + 11;
const REFRESH_TIMER: usize = 1;
/// Opening one app can cause dozens of events. Waiting a moment turns them into one redraw.
const REFRESH_DELAY: u32 = 30;
/// Everything has stopped moving.
const SETTLE_TIMER: usize = 2;
/// Time to slide away, unless the mouse comes back.
const HIDE_TIMER: usize = 3;

struct Dock {
    window: HWND,
    settings: settings::Dock,
    /// `None` only while it is being made again.
    view: Option<DockView>,
    model: Model,
    pins: Vec<Pin>,
    known: Vec<Window>,
    layout: Layout,
    reserved: bool,
    hovered: Option<usize>,
    pressed: Option<usize>,
    /// Whether the mouse is over the window, which also covers the gap below the dock.
    inside: bool,
    hiding: AutoHide,
    shown: Place,
    edge: Edge,
    /// The main screen, and the height that the dock stands on.
    screen: RECT,
    floor: i32,
    /// The window is wider than the dock while that shrinks.
    width: i32,
    shell_message: u32,
    cloak_events: HWINEVENTHOOK,
    /// Tells when a taskbar that hides itself comes and goes.
    taskbar_events: HWINEVENTHOOK,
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

pub fn open(module: HINSTANCE, settings: &settings::Dock, save: SavePins) -> Result<()> {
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
        let view = DockView::new(window).inspect_err(|_| {
            let _ = DestroyWindow(window);
        })?;
        let edge = Edge::new(module).inspect_err(|_| {
            let _ = DestroyWindow(window);
        })?;
        let mut dock = Dock {
            window,
            settings: settings.clone(),
            view: Some(view),
            model: Model::default(),
            pins: settings.pinned.iter().map(|pin| apps::read_pin(pin)).collect(),
            known: Vec::new(),
            layout: Layout::new(settings, 1.0, &[]),
            reserved: false,
            hovered: None,
            pressed: None,
            inside: false,
            hiding: AutoHide::default(),
            shown: Place::Gone,
            edge,
            screen: RECT::default(),
            floor: 0,
            width: 0,
            taskbar_events: watch_taskbar(),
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
    fullscreen::check_soon();
    Ok(())
}

pub fn close() {
    let Some(mut dock) = DOCK.take() else { return };
    dock.release_space();
    unsafe {
        let _ = UnhookWinEvent(dock.cloak_events);
        let _ = UnhookWinEvent(dock.taskbar_events);
        let _ = DeregisterShellHookWindow(dock.window);
        let window = dock.window;
        drop(dock);
        let _ = DestroyWindow(window);
    }
}

pub fn is_open() -> bool {
    DOCK.with(|dock| dock.try_borrow().is_ok_and(|dock| dock.is_some()))
}

pub fn apply(settings: &settings::Dock) {
    with(|dock| {
        if settings.pinned != dock.settings.pinned {
            dock.pins = settings.pinned.iter().map(|pin| apps::read_pin(pin)).collect();
        }
        dock.settings = settings.clone();
        dock.refresh(true);
    });
}

/// Windows were opened, moved or closed. Gets out of their way, or comes back.
pub fn windows_moved() {
    with(|dock| {
        // Only real apps. There are all kinds of invisible helpers that lie over everything.
        let seen: Vec<_> =
            dock.known.iter().filter_map(|window| monitor::describe(HWND(window.handle as _))).collect();
        let (width, height) = (dock.layout.width(), dock.layout.height());
        let left = screen::middle(monitor::edges(&dock.screen), width);
        let top = dock.floor - dock.layout.gap - height;
        dock.hiding.set_crowded(autohide::is_crowded([left, top, left + width, top + height], &seen));
        dock.show_or_hide();
    });
}

pub fn fullscreen_changed() {
    with(Dock::show_or_hide);
}

/// The mouse touched the line at the bottom of the screen.
pub fn edge_touched() {
    with(|dock| {
        dock.hiding.edge_touched(Instant::now());
        dock.show_or_hide();
    });
}

/// Something outside the dock changed what it looks like or where it goes.
pub fn redraw() {
    with(|dock| dock.refresh(true));
}

pub fn set_up_glass_again() {
    with(|dock| dock.view.as_ref().map(DockView::set_up_glass_again));
}

/// Starts from nothing, for when the glass looks wrong.
pub fn rebuild() {
    with(|dock| {
        dock.view = None;
        dock.shown = Place::Gone;
        match DockView::new(dock.window) {
            Ok(view) => dock.view = Some(view),
            Err(error) => log::error!("could not start drawing the dock again: {error}"),
        }
        dock.refresh(true);
    });
}

/// Other screens are there now, or the main one changed. Lets go of the strip at the old place
/// first, so that nothing stays reserved there.
pub fn screens_changed() {
    with(|dock| {
        dock.release_space();
        dock.refresh(true);
    });
}

/// Explorer restarted and has forgotten that we reserved space.
pub fn explorer_restarted() {
    with(|dock| {
        dock.reserved = false;
        let _ = unsafe { UnhookWinEvent(dock.taskbar_events) };
        dock.taskbar_events = watch_taskbar();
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

fn watch_taskbar() -> HWINEVENTHOOK {
    let Some((taskbar, _)) = monitor::taskbar() else { return HWINEVENTHOOK::default() };
    let (mut process, event) = (0, EVENT_OBJECT_LOCATIONCHANGE);
    unsafe {
        let thread = GetWindowThreadProcessId(taskbar, Some(&mut process));
        SetWinEventHook(event, event, None, Some(taskbar_moved), process, thread, WINEVENT_OUTOFCONTEXT)
    }
}

unsafe extern "system" fn taskbar_moved(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == 0 && child == 0 && monitor::taskbar().is_some_and(|(taskbar, _)| taskbar == window) {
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
        if self.model.update(&self.pins, &self.known, Some(active)) || force || self.floor_moved() {
            self.place();
        }
        // A window may have come or gone without being in front.
        fullscreen::check_soon();
    }

    /// Where the dock stands, without reserving anything.
    fn free_floor(main: &monitor::Screen) -> i32 {
        let taskbar = monitor::taskbar().map(|(_, place)| place);
        autohide::floor(monitor::edges(&main.whole), monitor::edges(&main.free), taskbar)
    }

    fn floor_moved(&self) -> bool {
        !self.settings.reserve_space
            && monitor::primary().is_some_and(|main| Self::free_floor(&main) != self.floor)
    }

    /// Works out the size, reserves the space, moves the window and draws.
    fn place(&mut self) {
        // Windows tells us again once the screen is back.
        let Some(main) = monitor::primary() else { return };
        self.layout = Layout::new(&self.settings, main.scale, self.model.items());
        let floor = if self.settings.reserve_space {
            self.reserve_space(main.whole)
        } else {
            self.release_space();
            Self::free_floor(&main)
        };
        let risen = self.floor - floor;
        let moved = self.screen != main.whole;
        (self.screen, self.floor) = (main.whole, floor);
        // Another app may be under the mouse after this.
        self.hover(None);
        self.pressed = None;
        if let Some(view) = &mut self.view
            && let Err(error) = view.draw(self.model.items(), &self.layout)
        {
            log::error!("could not draw the dock: {error}");
        }
        // Room for the old and the new width until nothing moves any more.
        let width = self.layout.width();
        self.width = if moved { width } else { width.max(self.width + (self.width - width) % 2) };
        self.fit();
        if let Some(view) = &self.view
            && self.shown == Place::Out
            && !moved
            && risen != 0
        {
            // The window is already there, so the dock catches up.
            view.slide(Some(risen as f32), 0.0);
        }
        self.settle_soon();
        self.hover(self.under_mouse());
        self.show_or_hide();
    }

    /// The window reaches down to the floor, so that the dock can slide behind it and the mouse
    /// does not leave on the way there.
    fn fit(&self) {
        let height = self.layout.height() + self.layout.gap;
        let x = screen::middle(monitor::edges(&self.screen), self.width);
        let (top, y) = (Some(HWND_TOPMOST), self.floor - height);
        let _ = unsafe { SetWindowPos(self.window, top, x, y, self.width, height, SWP_NOACTIVATE) };
    }

    fn settle_soon(&self) {
        unsafe { SetTimer(Some(self.window), SETTLE_TIMER, FLOW.as_millis() as u32 + 40, None) };
    }

    /// Nothing moves any more.
    fn settled(&mut self) {
        if let Some(view) = &mut self.view {
            view.settled();
        }
        if self.width != self.layout.width() {
            self.width = self.layout.width();
            self.fit();
        }
        if self.shown == Place::Tucked {
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
            self.inside = false;
            self.edge.show(monitor::edges(&self.screen));
        }
    }

    fn show_or_hide(&mut self) {
        let now = Instant::now();
        self.hiding.enabled = self.settings.auto_hide;
        self.hiding.fullscreen = fullscreen::is_on();
        let empty = self.model.items().is_empty();
        let place = if empty { Place::Gone } else { self.hiding.place(now) };
        if place != self.shown
            && let Some(view) = &self.view
        {
            let away = (self.layout.height() + self.layout.gap) as f32;
            match place {
                Place::Out => {
                    self.edge.hide();
                    // After a game it was never below the edge.
                    view.slide((self.shown == Place::Gone).then_some(away), 0.0);
                    self.fit();
                    let _ = unsafe { ShowWindow(self.window, SW_SHOWNOACTIVATE) };
                    report::visible("dock");
                }
                Place::Tucked => {
                    view.slide(None, away);
                    self.settle_soon();
                }
                Place::Gone => {
                    self.edge.hide();
                    let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
                    self.forget_mouse(now);
                }
            }
            if place == Place::Tucked && self.shown == Place::Gone {
                self.settled();
            }
            self.shown = place;
        }
        unsafe {
            match self.hiding.next_wake(now) {
                Some(at) => {
                    let wait = at.saturating_duration_since(now).as_millis() as u32 + 1;
                    SetTimer(Some(self.window), HIDE_TIMER, wait, None);
                }
                None => {
                    let _ = KillTimer(Some(self.window), HIDE_TIMER);
                }
            }
        }
    }

    fn forget_mouse(&mut self, now: Instant) {
        self.inside = false;
        self.hiding.mouse_left(now);
        self.hover(None);
        self.pressed = None;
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
            let [left, top, right, bottom] = screen::bottom_strip(monitor::edges(&screen), strip);
            bar.rc = RECT { left, top, right, bottom };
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
        if let Some(view) = &self.view {
            if let Some(old) = self.hovered {
                view.hover(old, false);
            }
            if let Some(new) = index {
                view.hover(new, true);
            }
        }
        self.hovered = index;
    }

    /// The app at this place in the window.
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.layout.hit(x - (self.width - self.layout.width()) / 2, y)
    }

    fn under_mouse(&self) -> Option<usize> {
        if self.shown != Place::Out {
            return None;
        }
        let (mut mouse, mut place) = (POINT::default(), RECT::default());
        unsafe {
            GetCursorPos(&mut mouse).ok()?;
            GetWindowRect(self.window, &mut place).ok()?;
        }
        self.hit(mouse.x - place.left, mouse.y - place.top)
    }

    fn mouse_moved(&mut self, x: i32, y: i32) {
        if !self.inside {
            self.inside = true;
            self.hiding.mouse_entered();
            self.show_or_hide();
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        self.hover(self.hit(x, y));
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
        with(|dock| dock.hiding.set_menu(Instant::now(), true));
        let before = GetForegroundWindow();
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_CENTERALIGN;
        let picked = TrackPopupMenu(menu, flags, cursor.x, cursor.y, None, window, None).0 as usize;
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(before);
        with(|dock| {
            dock.hiding.set_menu(Instant::now(), false);
            dock.show_or_hide();
        });
        picked.checked_sub(1)
    }
}

fn shorten(title: String) -> String {
    if title.chars().count() <= 60 { title } else { title.chars().take(59).chain(['…']).collect() }
}

fn launch(index: usize, item: &Item) {
    with(|dock| dock.view.as_ref().map(|view| view.bounce(index)));
    apps::launch(&item.launch);
}

fn click(window: HWND, index: usize, item: Item) {
    match item.click() {
        Click::Launch => launch(index, &item),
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

fn menu(window: HWND, index: usize, item: Item) {
    let open = if item.windows.is_empty() { item.name.clone() } else { "New window".into() };
    let pin = if item.pinned { "Unpin from dock" } else { "Pin to dock" };
    let mut choices = vec![Some(open), Some(pin.into())];
    match item.windows.len() {
        0 => {}
        1 => choices.extend([None, Some("Close window".into())]),
        count => choices.extend([None, Some(format!("Close all {count} windows"))]),
    }
    match pick(window, &choices) {
        Some(0) => launch(index, &item),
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
    with(|dock| dock.hit(x, y).and_then(|index| Some((index, dock.model.items().get(index)?.clone()))))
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
                dock.forget_mouse(Instant::now());
                dock.show_or_hide();
            });
        }
        WM_LBUTTONDOWN => {
            with(|dock| {
                let (x, y) = point(lparam);
                dock.pressed = dock.hit(x, y);
                if let (Some(index), Some(view)) = (dock.pressed, &dock.view) {
                    view.press(index);
                }
            });
        }
        WM_LBUTTONUP => {
            let pressed = with(|dock| dock.pressed.take()).flatten();
            if let Some(index) = pressed {
                with(|dock| dock.view.as_ref().map(|view| view.hover(index, dock.hovered == Some(index))));
            }
            // Sliding off an icon before letting go cancels the click.
            if let Some((index, item)) = item_at(lparam)
                && pressed == Some(index)
            {
                click(window, index, item);
            }
        }
        WM_MBUTTONUP => {
            if let Some((index, item)) = item_at(lparam) {
                launch(index, &item);
            }
        }
        WM_RBUTTONUP => {
            if let Some((index, item)) = item_at(lparam) {
                menu(window, index, item);
            } else {
                crate::app::show_menu();
            }
        }
        WM_TIMER if wparam.0 == REFRESH_TIMER => {
            let _ = unsafe { KillTimer(Some(window), REFRESH_TIMER) };
            with(|dock| dock.refresh(false));
        }
        WM_TIMER if wparam.0 == SETTLE_TIMER => {
            let _ = unsafe { KillTimer(Some(window), SETTLE_TIMER) };
            with(Dock::settled);
        }
        WM_TIMER if wparam.0 == HIDE_TIMER => {
            let _ = unsafe { KillTimer(Some(window), HIDE_TIMER) };
            with(Dock::show_or_hide);
        }
        APPBAR => match wparam.0 as u32 {
            ABN_POSCHANGED => post(window, PLACE),
            // Does not say on which screen, so look for ourselves.
            ABN_FULLSCREENAPP => fullscreen::check_soon(),
            _ => {}
        },
        PLACE | WM_DPICHANGED => {
            with(|dock| dock.refresh(true));
        }
        WM_POWERBROADCAST if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC => post(window, PLACE),
        _ if with(|dock| dock.shell_message) == Some(message) => {
            with(Dock::refresh_soon);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
