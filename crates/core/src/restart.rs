//! Decides whether a crashed app should be started again.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    RestartAfter(Duration),
    GiveUp,
}

/// Restarts a little slower each time, and stops after too many crashes in a short window so a
/// broken version cannot flicker on screen forever.
pub struct RestartPolicy {
    limit: usize,
    window: Duration,
    crashes: VecDeque<Instant>,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self::new(4, Duration::from_secs(120))
    }
}

impl RestartPolicy {
    pub fn new(limit: usize, window: Duration) -> Self {
        Self { limit, window, crashes: VecDeque::new() }
    }

    pub fn crashed(&mut self, now: Instant) -> Decision {
        self.crashes.retain(|at| now.duration_since(*at) < self.window);
        self.crashes.push_back(now);
        if self.crashes.len() >= self.limit {
            return Decision::GiveUp;
        }
        let step = self.crashes.len() as u32 - 1;
        Decision::RestartAfter(Duration::from_millis(250) * 4u32.pow(step.min(4)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backs_off_then_gives_up() {
        let start = Instant::now();
        let mut policy = RestartPolicy::new(4, Duration::from_secs(60));
        assert_eq!(policy.crashed(start), Decision::RestartAfter(Duration::from_millis(250)));
        assert_eq!(policy.crashed(start), Decision::RestartAfter(Duration::from_secs(1)));
        assert_eq!(policy.crashed(start), Decision::RestartAfter(Duration::from_secs(4)));
        assert_eq!(policy.crashed(start), Decision::GiveUp);
    }

    #[test]
    fn old_crashes_are_forgotten() {
        let start = Instant::now();
        let mut policy = RestartPolicy::new(2, Duration::from_secs(60));
        assert!(matches!(policy.crashed(start), Decision::RestartAfter(_)));
        let later = start + Duration::from_secs(61);
        assert_eq!(policy.crashed(later), Decision::RestartAfter(Duration::from_millis(250)));
    }
}
