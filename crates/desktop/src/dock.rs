//! The dock window: where it sits, what it listens to, and what the mouse does.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use cd_core::autohide::{self, AutoHide, Place};
use cd_core::dock::{Click, Item, Layout, Model, Pin, Window};
use cd_core::monitors::{self, Part};
use cd_core::start::place::{Around, Rect};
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
use crate::start::{self, Menu};
use crate::{apps, fullscreen, monitor, report, studio};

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
    scale: f32,
    /// The Start menu, which grows out of the dock.
    menu: Menu,
    reserved: bool,
    hovered: Option<usize>,
    pressed: Option<usize>,
    /// The same two for the Start button.
    on_start: bool,
    start_pressed: bool,
    /// Whether the mouse is over the window, which also covers the gap below the dock.
    inside: bool,
    hiding: AutoHide,
    shown: Place,
    edge: Edge,
    /// Sliding out of a screen, to come back on another one.
    leaving: bool,
    /// The screen it is on, and the height that it stands on.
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
pub type SavePins = fn(Vec<String>, Pinned);

/// Where the apps are pinned.
#[derive(Clone, Copy, Debug)]
pub enum Pinned {
    Dock,
    Start,
}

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
    start: &settings::Start,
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
            scale: 1.0,
            menu: Menu::new(window, start),
            reserved: false,
            hovered: None,
            pressed: None,
            on_start: false,
            start_pressed: false,
            inside: false,
            hiding: AutoHide::default(),
            shown: Place::Gone,
            edge,
            leaving: false,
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

pub fn apply(settings: &settings::Dock, start: &settings::Start) {
    with(|dock| {
        if settings.pinned != dock.settings.pinned {
            dock.pins = settings.pinned.iter().map(|pin| apps::read_pin(pin)).collect();
        }
        dock.settings = settings.clone();
        dock.menu.apply(start);
        dock.refresh(true);
    });
}

/// Windows were opened, moved or closed. Gets out of their way, or comes back.
pub fn windows_moved() {
    with(|dock| {
        dock.look_around();
        dock.show_or_hide();
    });
}

/// A game started or ended somewhere, so the dock may have to go to another screen or hide.
pub fn change_screen() {
    with(|dock| {
        if fullscreen::is_hidden(Part::Dock) {
            dock.show_or_hide();
        } else {
            dock.place();
        }
    });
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
        dock.close_menu();
        dock.menu.drop_view();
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

pub fn with_menu<R>(act: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    with(|dock| act(&mut dock.menu))
}

/// Returns whether it is open now and was not before.
pub fn open_menu() -> Option<bool> {
    with(Dock::open_menu)
}

/// Returns the window that had the keyboard before, or `None` if the menu was not open.
pub fn close_menu() -> Option<HWND> {
    with(|dock| dock.menu.is_open().then(|| dock.close_menu())).flatten()
}

/// The open menu may need another size.
pub fn menu_changed() {
    with(|dock| {
        if dock.menu.is_open() {
            dock.show_menu();
            dock.fit();
            dock.settle_soon();
        }
    });
}

pub fn save_menu_pins(pins: Vec<String>) {
    if let Some(save) = SAVE.get() {
        save(pins, Pinned::Start);
    }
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
    let Some((taskbar, _)) = monitor::taskbars().first().copied() else { return HWINEVENTHOOK::default() };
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
    if object == 0 && child == 0 && monitor::taskbars().iter().any(|(taskbar, _)| *taskbar == window) {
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
    fn free_floor(screen: &monitor::Screen) -> i32 {
        let (whole, free) = (monitor::edges(&screen.whole), monitor::edges(&screen.free));
        let taskbars = monitor::taskbars();
        let floors = taskbars.iter().map(|(_, place)| autohide::floor(whole, free, Some(*place)));
        floors.min().unwrap_or(free[3])
    }

    /// Where the dock should be. An open Start menu stays where it is for now.
    fn target(&self) -> Option<monitor::Screen> {
        let here = monitor::edges(&self.screen);
        let stay = self.menu.is_open() && fullscreen::is_usable(here);
        if stay { monitor::screen_at(here) } else { fullscreen::screen(Part::Dock) }
    }

    /// Notices what lies over the dock.
    fn look_around(&mut self) {
        // Only real apps. There are all kinds of invisible helpers that lie over everything.
        let seen: Vec<_> =
            self.known.iter().filter_map(|window| monitor::describe(HWND(window.handle as _))).collect();
        let (width, height) = (self.layout.width(), self.layout.height());
        let left = screen::middle(monitor::edges(&self.screen), width);
        let top = self.floor - self.layout.gap - height;
        self.hiding.set_crowded(autohide::is_crowded([left, top, left + width, top + height], &seen));
    }

    fn floor_moved(&self) -> bool {
        !self.settings.reserve_space
            && !self.leaving
            && self.target().is_some_and(|screen| Self::free_floor(&screen) != self.floor)
    }

    /// Works out the size, reserves the space, moves the window and draws.
    fn place(&mut self) {
        // Windows tells us again once the screen is back.
        let Some(main) = self.target() else { return };
        // The new screen gets it once it has left the old one.
        if self.leaving || self.leave(&main) {
            return;
        }
        let (items, button) = (self.model.items(), self.menu.has_button());
        self.layout = monitors::dock_layout(monitor::edges(&main.whole), main.scale, |scale| {
            let layout = Layout::new(&self.settings, scale, items);
            if button { layout.with_start() } else { layout }
        });
        self.scale = main.scale;
        let floor = if self.settings.reserve_space {
            self.reserve_space(main.whole)
        } else {
            self.release_space();
            Self::free_floor(&main)
        };
        let risen = self.floor - floor;
        let moved = self.screen != main.whole;
        let first = self.screen == RECT::default();
        (self.screen, self.floor) = (main.whole, floor);
        // Another app may be under the mouse after this.
        self.hover(None);
        self.hover_start(false);
        (self.pressed, self.start_pressed) = (None, false);
        if let Some(view) = &mut self.view
            && let Err(error) = view.draw(self.model.items(), &self.layout)
        {
            log::error!("could not draw the dock: {error}");
        }
        // Room for the old and the new width until nothing moves any more.
        let width = self.layout.width();
        self.width = if moved { width } else { width.max(self.width + (self.width - width) % 2) };
        if self.menu.is_open() {
            self.show_menu();
        } else {
            self.menu.place(self.around());
        }
        self.fit();
        if let Some(view) = &self.view
            && self.shown == Place::Out
            && !moved
            && risen != 0
        {
            // The window is already there, so the dock catches up.
            view.slide(Some(risen as f32), 0.0);
        } else if let Some(view) = &self.view
            && self.shown == Place::Out
            && moved
        {
            // Its screen is gone.
            view.slide(Some((self.layout.height() + self.layout.gap) as f32), 0.0);
        }
        self.settle_soon();
        if let Some((x, y)) = self.mouse() {
            self.hover_at(x, y);
        }
        if moved {
            self.edge.hide();
            // A dock that was just turned on shows itself for a moment, whatever is in its way.
            if !first {
                self.look_around();
            }
            if self.shown == Place::Tucked {
                self.shown = Place::Gone;
            }
        }
        self.show_or_hide();
    }

    /// Starts to slide out if the dock has to go to another screen. Returns false if it can go there
    /// right now.
    fn leave(&mut self, to: &monitor::Screen) -> bool {
        let other = self.screen != to.whole && fullscreen::is_there(monitor::edges(&self.screen));
        if !other || self.shown != Place::Out || !studio::moves() {
            return false;
        }
        if self.menu.is_open() {
            self.close_menu();
        }
        let Some(view) = &self.view else { return false };
        view.slide(None, (self.layout.height() + self.layout.gap) as f32);
        self.leaving = true;
        self.settle_soon();
        true
    }

    /// The dock is below the edge of the old screen.
    fn arrive(&mut self) {
        self.leaving = false;
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        self.shown = Place::Gone;
        self.forget_mouse(Instant::now());
        self.place();
    }

    /// What the Start menu has to fit to.
    fn around(&self) -> Around {
        let (width, height) = (self.layout.width(), self.layout.height());
        let left = screen::middle(monitor::edges(&self.screen), width);
        let RECT { left: x, top: y, right, bottom } = self.screen;
        Around {
            dock: Rect::new(left, self.floor - self.layout.gap - height, width, height),
            screen: Rect::new(x, y, right - x, bottom - y),
            icon: self.settings.icon_size,
            scale: self.scale,
        }
    }

    /// Opens the menu, or fits it to what changed around it.
    fn show_menu(&mut self) {
        let around = self.around();
        let Some(view) = &mut self.view else { return };
        match self.menu.show(around, view.inside()) {
            Ok(()) => view.grow(self.menu.size()),
            Err(error) => {
                log::error!("could not draw the Start menu: {error}");
                self.close_menu();
            }
        }
    }

    fn open_menu(&mut self) -> bool {
        // Nothing covers a game.
        if self.menu.is_open() || self.leaving || fullscreen::is_hidden(Part::Dock) {
            return false;
        }
        self.hiding.set_menu(Instant::now(), true);
        self.show_menu();
        if !self.menu.is_open() {
            self.hiding.set_menu(Instant::now(), false);
            return false;
        }
        self.fit();
        self.show_or_hide();
        self.settle_soon();
        true
    }

    fn close_menu(&mut self) -> HWND {
        let before = self.menu.close();
        if let Some(view) = &mut self.view {
            view.grow(None);
        }
        self.hiding.set_menu(Instant::now(), false);
        self.show_or_hide();
        self.settle_soon();
        // It may have to go to another screen, which waited for this.
        if fullscreen::screen(Part::Dock).is_some_and(|screen| screen.whole != self.screen) {
            post(self.window, PLACE);
        }
        before
    }

    /// The window without the gap below the glass. The open menu needs more than the dock.
    fn size(&self) -> (i32, i32) {
        let (width, height) = self.menu.size().unwrap_or_default();
        (self.width.max(width), self.layout.height().max(height))
    }

    /// The window reaches down to the floor, so that the dock can slide behind it and the mouse
    /// does not leave on the way there.
    fn fit(&self) {
        let (width, height) = self.size();
        self.menu.shift.set((width - self.menu.size().map_or(width, |size| size.0)) / 2);
        let height = height + self.layout.gap;
        let x = screen::middle(monitor::edges(&self.screen), width);
        let (top, y) = (Some(HWND_TOPMOST), self.floor - height);
        let _ = unsafe { SetWindowPos(self.window, top, x, y, width, height, SWP_NOACTIVATE) };
    }

    fn settle_soon(&self) {
        unsafe { SetTimer(Some(self.window), SETTLE_TIMER, FLOW.as_millis() as u32 + 40, None) };
    }

    /// Nothing moves any more.
    fn settled(&mut self) {
        if self.leaving {
            return self.arrive();
        }
        if let Some(view) = &mut self.view {
            view.settled();
        }
        if self.menu.settled() || self.width != self.layout.width() {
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
        let hidden = fullscreen::is_hidden(Part::Dock);
        if self.leaving && !hidden {
            return;
        }
        self.leaving = false;
        self.hiding.enabled = self.settings.auto_hide;
        self.hiding.fullscreen = hidden;
        let empty = self.model.items().is_empty() && !self.layout.has_start() && !self.menu.is_open();
        let place = if empty { Place::Gone } else { self.hiding.place(now) };
        if place == Place::Gone && self.menu.is_open() {
            // Comes back here once it is closed.
            self.close_menu();
            return;
        }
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
        self.hover_start(false);
        (self.pressed, self.start_pressed) = (None, false);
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

    fn hover_start(&mut self, on: bool) {
        if std::mem::replace(&mut self.on_start, on) != on
            && let Some(view) = &self.view
        {
            view.hover_start(on);
        }
    }

    fn hover_at(&mut self, x: i32, y: i32) {
        self.hover(self.hit(x, y));
        self.hover_start(self.hits_start(x, y));
    }

    /// From a place in the window to one in the dock, which is at the bottom in the middle.
    fn in_dock(&self, x: i32, y: i32) -> (i32, i32) {
        let (width, height) = self.size();
        (x - (width - self.layout.width()) / 2, y - (height - self.layout.height()))
    }

    /// The app at this place in the window.
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = self.in_dock(x, y);
        self.layout.hit(x, y)
    }

    fn hits_start(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.in_dock(x, y);
        self.layout.hits_start(x, y)
    }

    /// Where the mouse is in the window, or outside it.
    fn mouse(&self) -> Option<(i32, i32)> {
        if self.shown != Place::Out {
            return None;
        }
        let (mut mouse, mut place) = (POINT::default(), RECT::default());
        unsafe {
            GetCursorPos(&mut mouse).ok()?;
            GetWindowRect(self.window, &mut place).ok()?;
        }
        Some((mouse.x - place.left, mouse.y - place.top))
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
        self.hover_at(x, y);
    }
}

/// Shows a menu just above the mouse or another place. Must not be called from inside `with`.
pub fn pick(window: HWND, choices: &[Option<String>], at: Option<POINT>) -> Option<usize> {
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
        let cursor = at.unwrap_or(cursor);
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_CENTERALIGN;
        let picked = TrackPopupMenu(menu, flags, cursor.x, cursor.y, None, window, None).0 as usize;
        let _ = DestroyMenu(menu);
        // The Start menu keeps the keyboard, unless somebody clicked elsewhere.
        if before != window {
            let _ = SetForegroundWindow(before);
        }
        with(|dock| {
            dock.hiding.set_menu(Instant::now(), dock.menu.is_open());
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
            if let Some(index) = pick(window, &titles, None) {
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
    match pick(window, &choices, None) {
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
                save(pins, Pinned::Dock);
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
    if let Some(result) = start::message(window, message, wparam, lparam) {
        return result;
    }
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
                (dock.pressed, dock.start_pressed) = (dock.hit(x, y), dock.hits_start(x, y));
                if dock.start_pressed
                    && let Some(view) = &dock.view
                {
                    view.press_start();
                }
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
            let (x, y) = point(lparam);
            let start = with(|dock| {
                let pressed = std::mem::take(&mut dock.start_pressed);
                if pressed && let Some(view) = &dock.view {
                    view.hover_start(dock.on_start);
                }
                pressed && dock.hits_start(x, y)
            });
            if start == Some(true) {
                start::toggle(window);
            }
            // Sliding off an icon before letting go cancels the click.
            if let Some((index, item)) = item_at(lparam)
                && pressed == Some(index)
            {
                start::close(window, true);
                click(window, index, item);
            }
        }
        WM_MBUTTONUP => {
            if let Some((index, item)) = item_at(lparam) {
                start::close(window, true);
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
