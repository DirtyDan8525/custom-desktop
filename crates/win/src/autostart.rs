//! "Start when you sign in", for this Windows account only. No admin rights needed.

use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
use windows::core::{HSTRING, w};

const KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: windows::core::PCWSTR = w!("CustomDesktop");

pub fn set(enabled: bool, exe: &Path) -> windows::core::Result<()> {
    let result: WIN32_ERROR = if enabled {
        let command: Vec<u16> =
            HSTRING::from(format!("\"{}\"", exe.display())).iter().copied().chain([0]).collect();
        let bytes = (command.len() * 2) as u32;
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, KEY, NAME, REG_SZ.0, Some(command.as_ptr().cast()), bytes)
        }
    } else {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) } {
            ERROR_FILE_NOT_FOUND => return Ok(()),
            other => other,
        }
    };
    result.ok()
}
