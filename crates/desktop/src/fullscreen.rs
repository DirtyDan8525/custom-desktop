//! Notices when a game or a film fills the main screen, so that the dock and the notch can hide, and
//! tells the dock about windows that want its place.
//!
//! Nothing keeps looking. Windows tells us when another window comes to the front, and when the
//! one in front moves or changes size. Then we look once, a moment later.

use std::cell::{Cell, RefCell};

use cd_core::screen;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GetForegroundWindow, GetWindowThreadProcessId,
    SetTimer, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use crate::{app, dock, monitor, widgets};

/// On the app's main window.
pub const TIMER: usize = 1;
/// A window often still has its old size when it comes to the front.
const DELAY: u32 = 150;

struct Hooks {
    /// Minimizing, restoring and the end of a move, in any program.
    changed: [HWINEVENTHOOK; 2],
    front: HWINEVENTHOOK,
    /// Only listens to the program that is in front.
    moved: HWINEVENTHOOK,
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static WAITING: Cell<bool> = const { Cell::new(false) };
    static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

fn hook(event: u32, process: u32, thread: u32) -> HWINEVENTHOOK {
    hook_all(event, event, process, thread)
}

fn hook_all(first: u32, last: u32, process: u32, thread: u32) -> HWINEVENTHOOK {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    unsafe { SetWinEventHook(first, last, None, Some(happened), process, thread, flags) }
}

fn watch_front() -> HWINEVENTHOOK {
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
    // Zero would mean every program there is.
    if process == 0 { HWINEVENTHOOK::default() } else { hook(EVENT_OBJECT_LOCATIONCHANGE, process, thread) }
}

pub fn start() {
    HOOKS.set(Some(Hooks {
        changed: [
            hook(EVENT_SYSTEM_MOVESIZEEND, 0, 0),
            hook_all(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, 0, 0),
        ],
        front: hook(EVENT_SYSTEM_FOREGROUND, 0, 0),
        moved: watch_front(),
    }));
    ON.set(is_covered());
}

pub fn stop() {
    if let Some(Hooks { changed: [move_end, minimized], front, moved }) = HOOKS.take() {
        for hook in [move_end, minimized, front, moved].into_iter().filter(|hook| !hook.is_invalid()) {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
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
        HOOKS.with_borrow_mut(|hooks| {
            if let Some(hooks) = hooks {
                if !hooks.moved.is_invalid() {
                    let _ = unsafe { UnhookWinEvent(hooks.moved) };
                }
                hooks.moved = watch_front();
            }
        });
        check_soon();
    } else if event != EVENT_OBJECT_LOCATIONCHANGE || window == unsafe { GetForegroundWindow() } {
        check_soon();
    }
}

/// Many of these in a row are one look.
pub fn check_soon() {
    if !WAITING.replace(true) {
        unsafe { SetTimer(app::main_window(), TIMER, DELAY, None) };
    }
}

fn is_covered() -> bool {
    monitor::primary()
        .is_some_and(|main| screen::is_covered(monitor::edges(&main.whole), &monitor::windows()))
}

/// Call when the timer is over. Returns whether something changed.
pub fn check() -> bool {
    WAITING.set(false);
    let on = is_covered();
    dock::windows_moved();
    widgets::windows_moved();
    ON.replace(on) != on
}

pub fn is_on() -> bool {
    ON.get()
}
