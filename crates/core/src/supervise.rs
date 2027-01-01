//! Runs the desktop app and starts it again if it crashes.

use std::io;
use std::process::Command;
use std::time::Instant;

use crate::exit;
use crate::restart::{Decision, RestartPolicy};

#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// It stopped on purpose.
    Stopped(i32),
    /// It kept crashing, so it was left off.
    GaveUp,
}

/// `after_crash` runs before every restart and before giving up. That is where the Windows
/// taskbar is brought back, so the user is never left without one while we wait.
pub fn supervise(
    mut command: impl FnMut() -> Command,
    mut policy: RestartPolicy,
    mut after_crash: impl FnMut(Option<i32>),
) -> io::Result<Ended> {
    loop {
        let code = match command().status() {
            Ok(status) => status.code(),
            Err(error) => {
                after_crash(None);
                return Err(error);
            }
        };
        if !exit::is_crash(code) {
            return Ok(Ended::Stopped(code.unwrap_or_default()));
        }
        log::error!("the desktop app crashed (exit code {code:?})");
        after_crash(code);
        match policy.crashed(Instant::now()) {
            Decision::RestartAfter(delay) => std::thread::sleep(delay),
            Decision::GiveUp => return Ok(Ended::GaveUp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn exits_with(code: i32) -> Command {
        let (shell, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
        let mut command = Command::new(shell);
        command.args([flag, &format!("exit {code}")]);
        command
    }

    fn policy(limit: usize) -> RestartPolicy {
        RestartPolicy::new(limit, Duration::from_secs(60))
    }

    #[test]
    fn quitting_is_left_alone() {
        let mut crashes = 0;
        let ended = supervise(|| exits_with(exit::QUIT), policy(3), |_| crashes += 1).unwrap();
        assert_eq!((ended, crashes), (Ended::Stopped(exit::QUIT), 0));
    }

    #[test]
    fn a_crash_is_cleaned_up_and_restarted() {
        let mut runs = 0;
        let mut crashes = Vec::new();
        let ended = supervise(
            || {
                runs += 1;
                exits_with(if runs == 1 { 101 } else { exit::QUIT })
            },
            policy(3),
            |code| crashes.push(code),
        )
        .unwrap();
        assert_eq!(ended, Ended::Stopped(exit::QUIT));
        assert_eq!(crashes, [Some(101)]);
    }

    #[test]
    fn gives_up_after_cleaning_up_every_time() {
        let mut crashes = 0;
        let ended = supervise(|| exits_with(7), policy(2), |_| crashes += 1).unwrap();
        assert_eq!((ended, crashes), (Ended::GaveUp, 2));
    }

    #[test]
    fn a_missing_app_still_cleans_up() {
        let mut crashes = 0;
        let result = supervise(|| Command::new("no-such-program-cd"), policy(2), |_| crashes += 1);
        assert!(result.is_err());
        assert_eq!(crashes, 1);
    }
}
