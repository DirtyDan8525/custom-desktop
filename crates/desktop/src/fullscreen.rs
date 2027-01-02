//! Notices when a game or a film fills a screen, and decides which screen the dock and the notch go
//! to instead. `cd_core::monitors` has the rules.
//!
//! Nothing keeps looking. Windows tells us when another window comes to the front, and when the
//! one in front or one that fills a screen moves or goes. Then we look once, a moment later.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use cd_core::monitors::{Homes, Monitor, Order, Part};
use cd_core::screen::{Busy, Edges, how_busy};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GetForegroundWindow, GetWindowThreadProcessId,
    KillTimer, SetTimer, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use crate::{app, monitor, sample};

/// On the app's main window.
pub const TIMER: usize = 1;
/// A better screen has been free for long enough.
pub const RETURN_TIMER: usize = 5;
/// A window often still has its old size when it comes to the front.
const DELAY: u32 = 150;

struct Hooks {
    /// Minimizing, restoring, the end of a move, and another window in front, in any program.
    always: [HWINEVENTHOOK; 3],
    /// Only the programs that are in front or fill a screen.
    some: Vec<Listener>,
}

struct Listener {
    process: u32,
    thread: u32,
    hooks: [HWINEVENTHOOK; 2],
}

#[derive(Default)]
struct Screens {
    homes: Homes,
    order: Order,
    /// As of the last time that Windows said they changed.
    monitors: Vec<Monitor>,
}

thread_local! {
    static SCREENS: RefCell<Screens> = RefCell::default();
    static WAITING: Cell<bool> = const { Cell::new(false) };
    static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

fn hook(first: u32, last: u32, process: u32, thread: u32) -> HWINEVENTHOOK {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    unsafe { SetWinEventHook(first, last, None, Some(happened), process, thread, flags) }
}

fn unhook(hooks: impl IntoIterator<Item = HWINEVENTHOOK>) {
    for hook in hooks.into_iter().filter(|hook| !hook.is_invalid()) {
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

/// The window in front, and those that fill a screen.
fn interesting() -> Vec<isize> {
    let front = unsafe { GetForegroundWindow() }.0 as isize;
    SCREENS.with_borrow(|screens| screens.homes.filling().chain([front]).collect())
}

fn watch_windows() {
    let mut wanted: Vec<(u32, u32)> = Vec::new();
    for window in interesting() {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(HWND(window as _), Some(&mut process)) };
        // Zero would mean every program there is.
        if process != 0 && thread != 0 && !wanted.contains(&(process, thread)) {
            wanted.push((process, thread));
        }
    }
    HOOKS.with_borrow_mut(|hooks| {
        let Some(hooks) = hooks else { return };
        let (stay, go) = std::mem::take(&mut hooks.some)
            .into_iter()
            .partition(|known| wanted.contains(&(known.process, known.thread)));
        hooks.some = stay;
        unhook(go.into_iter().flat_map(|known: Listener| known.hooks));
        for (process, thread) in wanted {
            if hooks.some.iter().all(|known| (known.process, known.thread) != (process, thread)) {
                let one = |event| hook(event, event, process, thread);
                let hooked = [one(EVENT_OBJECT_LOCATIONCHANGE), one(EVENT_OBJECT_HIDE)];
                hooks.some.push(Listener { process, thread, hooks: hooked });
            }
        }
    });
}

pub fn start() {
    HOOKS.set(Some(Hooks {
        always: [
            hook(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, 0, 0),
            hook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, 0, 0),
            hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0, 0),
        ],
        some: Vec::new(),
    }));
    screens_changed();
}

pub fn stop() {
    if let Some(Hooks { always, some }) = HOOKS.take() {
        unhook(always.into_iter().chain(some.into_iter().flat_map(|known| known.hooks)));
    }
}

unsafe extern "system" fn happened(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // The mouse pointer and the text cursor are "objects" that move as well.
    if object != 0 || child != 0 {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        watch_windows();
        check_soon();
    } else if !matches!(event, EVENT_OBJECT_LOCATIONCHANGE | EVENT_OBJECT_HIDE)
        || interesting().contains(&(window.0 as isize))
    {
        check_soon();
    }
}

/// Many of these in a row are one look.
pub fn check_soon() {
    if !WAITING.replace(true) {
        unsafe { SetTimer(app::main_window(), TIMER, DELAY, None) };
    }
}

fn look(hurry: bool) -> bool {
    let now = Instant::now();
    let windows = monitor::windows();
    let (changed, next) = SCREENS.with_borrow_mut(|Screens { homes, order, monitors }| {
        let changed = homes.look(now, hurry, order, monitors, &windows);
        if changed {
            let name = |part| match homes.at(part) {
                Some(id) => monitors.iter().find(|known| known.id == id).map_or("?", |known| &known.name),
                None => "no monitor",
            };
            log::info!("dock on {}, notch on {}", name(Part::Dock), name(Part::Notch));
        }
        (changed, homes.next_wake())
    });
    unsafe {
        match next {
            Some(at) => {
                let wait = at.saturating_duration_since(now).as_millis() as u32 + 1;
                SetTimer(app::main_window(), RETURN_TIMER, wait, None);
            }
            None => {
                let _ = KillTimer(app::main_window(), RETURN_TIMER);
            }
        }
    }
    watch_windows();
    changed
}

/// Call when a timer is over. Returns whether the dock or the notch has to go somewhere else.
pub fn check() -> bool {
    WAITING.set(false);
    look(false)
}

/// A monitor came or went, or has other numbers now.
pub fn screens_changed() {
    let mut found = cd_win::monitors::list();
    if sample::is_split() {
        found = sample::split(found);
    }
    if !found.is_empty() {
        SCREENS.with_borrow_mut(|screens| screens.monitors = found);
    }
    look(false);
}

pub fn set_order(order: &Order) {
    let new = SCREENS.with_borrow_mut(|screens| {
        let new = screens.order != *order;
        screens.order.clone_from(order);
        new
    });
    if new {
        look(true);
    }
}

/// Every monitor is busy, so there is no place for it.
pub fn is_hidden(part: Part) -> bool {
    SCREENS.with_borrow(|screens| screens.homes.at(part).is_none())
}

/// Where it goes now. `None` if it is hidden, and for a moment while screens are being switched.
pub fn screen(part: Part) -> Option<monitor::Screen> {
    let area = SCREENS.with_borrow(|screens| {
        let id = screens.homes.at(part)?;
        screens.monitors.iter().find(|monitor| monitor.id == id).map(|monitor| monitor.area)
    });
    monitor::screen_at(area?)
}

/// Whether there still is a monitor here, so that something can slide out of it.
pub fn is_there(area: Edges) -> bool {
    SCREENS.with_borrow(|screens| screens.monitors.iter().any(|monitor| monitor.area == area))
}

/// The same, and nothing fills it.
pub fn is_usable(area: Edges) -> bool {
    is_there(area) && how_busy(area, &monitor::windows()).0 == Busy::Free
}
