//! Menus with ticks and menus inside them.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu,
};
use windows::core::{HSTRING, PCWSTR};

pub enum Entry<T> {
    /// A line that can be chosen, and whether it has a tick.
    Item(String, bool, T),
    /// A line that only says something.
    Words(String),
    Menu(String, Vec<Entry<T>>),
    Line,
}

impl<T> Entry<T> {
    pub fn item(text: &str, choice: T) -> Self {
        Self::Item(text.into(), false, choice)
    }
}

/// A single & would underline the next letter.
fn words(text: &str) -> HSTRING {
    HSTRING::from(text.replace('&', "&&"))
}

fn fill<T>(menu: HMENU, entries: Vec<Entry<T>>, choices: &mut Vec<T>) {
    for entry in entries {
        let _ = unsafe {
            match entry {
                Entry::Item(text, ticked, choice) => {
                    choices.push(choice);
                    let flags = if ticked { MF_STRING | MF_CHECKED } else { MF_STRING };
                    AppendMenuW(menu, flags, choices.len(), &words(&text))
                }
                Entry::Words(text) => AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &words(&text)),
                Entry::Menu(text, entries) => {
                    let Ok(inner) = CreatePopupMenu() else { continue };
                    fill(inner, entries, choices);
                    // Goes away together with the outer one.
                    AppendMenuW(menu, MF_POPUP, inner.0 as usize, &words(&text))
                }
                Entry::Line => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
            }
        };
    }
}

/// Waits until something is chosen. `owner` must be one of our windows, but not a widget, because
/// it comes to the front.
pub fn show<T>(owner: HWND, at: POINT, entries: Vec<Entry<T>>) -> Option<T> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut choices = Vec::new();
        fill(menu, entries, &mut choices);
        // Without this the menu stays open when you click somewhere else.
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, owner, None).0;
        let _ = DestroyMenu(menu);
        (picked > 0).then(|| choices.swap_remove(picked as usize - 1))
    }
}
