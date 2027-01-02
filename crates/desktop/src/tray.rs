//! The icon next to the clock, and its menu.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW, WM_APP};

use crate::personal;
use crate::widget_menu::{self as menu, Entry};

/// Sent to our window when the icon is clicked.
pub const CLICKED: u32 = WM_APP + 1;

pub enum Choice {
    Settings,
    Logs,
    RefreshGlass,
    Weather(personal::Choice),
    /// The place in the list of widgets.
    AddWidget(usize),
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

pub fn menu(window: HWND, widgets: &[String]) -> Option<Choice> {
    let widgets = widgets.iter().enumerate();
    let widgets = widgets.map(|(index, name)| Entry::item(name, Choice::AddWidget(index))).collect();
    let weather = personal::menu().into_iter().map(|entry| entry.map(&Choice::Weather)).collect();
    menu::show(
        window,
        vec![
            Entry::item("Open settings", Choice::Settings),
            Entry::item("Open log folder", Choice::Logs),
            Entry::item("Refresh glass", Choice::RefreshGlass),
            Entry::Menu("Weather".into(), weather),
            Entry::Menu("Add a widget".into(), widgets),
            Entry::Line,
            Entry::item("Quit", Choice::Quit),
        ],
    )
}
