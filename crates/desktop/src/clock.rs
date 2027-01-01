//! The time and date as text, the way they are set in Windows.

use std::time::Duration;

use windows::Win32::Globalization::{
    DATE_LONGDATE, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, LOCALE_SSHORTTIME, TIME_FORMAT_FLAGS,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::PCWSTR;

fn text(buffer: &[u16], length: i32) -> String {
    // The length includes the zero at the end.
    String::from_utf16_lossy(&buffer[..(length.max(1) - 1) as usize])
}

/// The same short time as in the taskbar.
pub fn time() -> String {
    let (mut pattern, mut buffer) = ([0u16; 80], [0u16; 80]);
    unsafe {
        let own = GetLocaleInfoEx(PCWSTR::null(), LOCALE_SSHORTTIME, Some(&mut pattern)) > 0;
        let pattern = if own { PCWSTR(pattern.as_ptr()) } else { PCWSTR::null() };
        let length =
            GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), None, pattern, Some(&mut buffer));
        text(&buffer, length)
    }
}

pub fn date() -> String {
    let mut buffer = [0u16; 120];
    let length = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            DATE_LONGDATE,
            None,
            PCWSTR::null(),
            Some(&mut buffer),
            PCWSTR::null(),
        )
    };
    text(&buffer, length)
}

/// How long the time on screen stays right.
pub fn until_next_minute() -> Duration {
    let now = unsafe { GetLocalTime() };
    let passed = u64::from(now.wSecond) * 1000 + u64::from(now.wMilliseconds);
    Duration::from_millis(60_000u64.saturating_sub(passed).max(1))
}
