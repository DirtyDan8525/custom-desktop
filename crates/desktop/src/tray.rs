//! The icon next to the clock, and its menu.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION, LoadIconW, MF_SEPARATOR,
    MF_STRING, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu, WM_APP,
};
use windows::core::{PCWSTR, w};

/// Sent to our window when the icon is clicked.
pub const CLICKED: u32 = WM_APP + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Settings,
    Logs,
    RefreshGlass,
    Quit,
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

/// Also called when Explorer restarts, because that forgets every icon.
pub fn add(window: HWND) {
    let mut data = data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = CLICKED;
    data.hIcon = unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default();
    for (slot, unit) in data.szTip.iter_mut().zip("Custom Desktop".encode_utf16()) {
        *slot = unit;
    }
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        log::warn!("the tray icon could not be added");
    }
}

pub fn remove(window: HWND) {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(window)) };
}

pub fn menu(window: HWND) -> Option<Choice> {
    let items = [
        (Choice::Settings, w!("Open settings")),
        (Choice::Logs, w!("Open log folder")),
        (Choice::RefreshGlass, w!("Refresh glass")),
    ];
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (index, (_, text)) in items.iter().enumerate() {
            let _ = AppendMenuW(menu, MF_STRING, index + 1, *text);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, items.len() + 1, w!("Quit"));

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        // Without this the menu stays open when you click somewhere else.
        let _ = SetForegroundWindow(window);
        let picked =
            TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, cursor.x, cursor.y, None, window, None).0;
        let _ = DestroyMenu(menu);

        match picked as usize {
            0 => None,
            id if id > items.len() => Some(Choice::Quit),
            id => Some(items[id - 1].0),
        }
    }
}
