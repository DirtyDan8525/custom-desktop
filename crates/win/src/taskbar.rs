//! Hiding and restoring the Windows taskbar.
//!
//! Windows has no supported way to do this, so every change is recorded in a marker file first
//! and `restore` can always undo it, even from another process after a crash.

use std::path::Path;

use cd_core::marker;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, SW_HIDE, SW_SHOWNA, ShowWindow};
use windows::core::{PCWSTR, w};

/// The main taskbar first, then one for every other monitor.
fn taskbars() -> Vec<HWND> {
    let mut found = Vec::new();
    if let Ok(main) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) } {
        found.push(main);
    }
    let mut previous = None;
    while let Ok(next) =
        unsafe { FindWindowExW(None, previous, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) }
    {
        found.push(next);
        previous = Some(next);
    }
    found
}

fn data() -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() }
}

fn state() -> u32 {
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data()) as u32 }
}

fn set_state(state: u32) {
    let mut data = APPBARDATA { lParam: LPARAM(state as isize), ..data() };
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
}

fn show(visible: bool) {
    for taskbar in taskbars() {
        let _ = unsafe { ShowWindow(taskbar, if visible { SW_SHOWNA } else { SW_HIDE }) };
    }
}

/// Hides every Windows taskbar. Does nothing if the marker cannot be written, because then a
/// crash could not be undone.
pub fn hide(marker_path: &Path) -> std::io::Result<()> {
    marker::write(marker_path, state())?;
    // Auto-hide gives its strip of the screen back to other windows.
    set_state(ABS_AUTOHIDE);
    show(false);
    Ok(())
}

/// Brings the Windows taskbars back if we were the one hiding them. Returns whether it did.
pub fn restore(marker_path: &Path) -> bool {
    let Some(original) = marker::read(marker_path) else { return false };
    set_state(original.unwrap_or(ABS_ALWAYSONTOP));
    show(true);
    if let Err(error) = marker::clear(marker_path) {
        log::error!("could not remove the taskbar marker: {error}");
    }
    true
}
