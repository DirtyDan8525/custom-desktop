//! Exit codes the desktop app uses to tell the guard why it stopped.

/// The user chose Quit.
pub const QUIT: i32 = 0;
/// An update is about to replace the files, so the guard must get out of the way.
pub const UPDATING: i32 = 10;
/// Another copy was already running.
pub const ALREADY_RUNNING: i32 = 11;

/// Anything that is not a planned stop counts as a crash, including being killed.
pub fn is_crash(code: Option<i32>) -> bool {
    !matches!(code, Some(QUIT | UPDATING | ALREADY_RUNNING))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planned_stops_are_not_crashes() {
        for code in [QUIT, UPDATING, ALREADY_RUNNING] {
            assert!(!is_crash(Some(code)));
        }
    }

    #[test]
    fn panics_kills_and_missing_codes_are_crashes() {
        assert!(is_crash(Some(101)));
        assert!(is_crash(Some(1)));
        assert!(is_crash(None));
    }
}
