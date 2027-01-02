//! The local time of this PC, also for days on which the clocks were set differently.

use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx,
};

/// Seconds from 1601, where Windows starts to count, to 1970.
const FROM_1601: i64 = 11_644_473_600;

/// Seconds since 1970, with the part after the point.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64())
}

fn convert(utc: i64) -> windows::core::Result<i64> {
    let steps = ((utc + FROM_1601).max(0) as u64).saturating_mul(10_000_000);
    let file = FILETIME { dwLowDateTime: steps as u32, dwHighDateTime: (steps >> 32) as u32 };
    let (mut there, mut here, mut local) =
        (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    unsafe {
        FileTimeToSystemTime(&file, &mut there)?;
        SystemTimeToTzSpecificLocalTimeEx(None, &there, &mut here)?;
        SystemTimeToFileTime(&here, &mut local)?;
    }
    let steps = u64::from(local.dwHighDateTime) << 32 | u64::from(local.dwLowDateTime);
    Ok((steps / 10_000_000) as i64 - FROM_1601)
}

/// How far local time is ahead of UTC at this moment, in seconds.
pub fn offset_at(utc: i64) -> i32 {
    convert(utc).map_or(0, |local| (local - utc) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_are_possible_ones() {
        for utc in [0, 1_798_839_900, 1_814_400_000, now() as i64] {
            let offset = offset_at(utc);
            assert!(offset.abs() <= 14 * 3600 && offset % 900 == 0, "{offset}");
        }
    }
}
