//! When to ask for new weather. Plain arithmetic on the clock, so tests can use any time.

const MINUTE: i64 = 60;
/// After this, waking the PC gets new weather right away.
const WAKE_AGE: i64 = 5 * MINUTE;
/// Waking and the network coming back often happen together, and then again a second later.
const WAKE_GAP: i64 = 10;
const LONGEST_BAN: i64 = 60 * MINUTE;

/// `luck` is a random number from 0 to 1. It spreads requests out, so that not every copy of the
/// app asks at the same second.
#[derive(Debug, Default)]
pub struct Schedule {
    next: i64,
    last_try: i64,
    last_success: i64,
    failures: u32,
    /// A server asked us to stay away until then.
    banned_until: i64,
}

impl Schedule {
    /// For a start with saved weather from `last_success`.
    pub fn since(last_success: i64) -> Self {
        Self { next: last_success + 15 * MINUTE, last_success, last_try: last_success, ..Self::default() }
    }

    pub fn due(&self, now: i64) -> bool {
        // If someone set the clock back, the plan makes no sense any more.
        now >= self.next || now < self.last_try
    }

    pub fn wait(&self, now: i64) -> i64 {
        if self.due(now) { 0 } else { self.next - now }
    }

    pub fn is_first_failure(&self) -> bool {
        self.failures == 1
    }

    /// Next time in 14 to 16 minutes.
    pub fn succeeded(&mut self, now: i64, luck: f64) {
        self.failures = 0;
        self.last_success = now;
        self.banned_until = 0;
        self.plan(now, 14 * MINUTE + (2.0 * MINUTE as f64 * luck) as i64);
    }

    /// Tries again after about 15 s, 30 s, 1 min and so on, up to about 15 minutes.
    pub fn failed(&mut self, now: i64, retry_after: Option<u32>, luck: f64) {
        let pause = (15 << self.failures.min(6)).min(15 * MINUTE);
        self.failures += 1;
        if let Some(seconds) = retry_after {
            self.banned_until = now + i64::from(seconds).min(LONGEST_BAN);
        }
        self.plan(now, (pause as f64 * (0.75 + 0.5 * luck)) as i64);
    }

    fn plan(&mut self, now: i64, pause: i64) {
        self.last_try = now;
        self.next = (now + pause).max(self.banned_until);
    }

    /// The PC woke up or the network is back.
    pub fn wake(&mut self, now: i64) {
        if self.failures > 0 || now - self.last_success > WAKE_AGE {
            self.failures = 0;
            self.next = self.next.min(now.max(self.last_try + WAKE_GAP)).max(self.banned_until);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_000_000;

    #[test]
    fn refreshes_about_every_15_minutes() {
        let mut schedule = Schedule::default();
        assert!(schedule.due(START));
        schedule.succeeded(START, 0.0);
        assert_eq!(schedule.wait(START), 840);
        schedule.succeeded(START, 1.0);
        assert_eq!(schedule.wait(START), 960);
        assert!(!schedule.due(START + 959));
        assert!(schedule.due(START + 960));
    }

    #[test]
    fn backs_off_up_to_15_minutes() {
        let mut schedule = Schedule::default();
        let mut waits = Vec::new();
        for _ in 0..40 {
            schedule.failed(START, None, 0.5);
            waits.push(schedule.wait(START));
        }
        assert_eq!(waits[..8], [15, 30, 60, 120, 240, 480, 900, 900]);
        assert_eq!(waits[39], 900);
        schedule.succeeded(START, 0.5);
        schedule.failed(START, None, 0.5);
        assert_eq!(schedule.wait(START), 15);
    }

    #[test]
    fn respects_a_server_that_wants_a_break() {
        let mut schedule = Schedule::default();
        schedule.failed(START, Some(600), 0.5);
        assert_eq!(schedule.wait(START), 600);
        schedule.wake(START + 60);
        assert_eq!(schedule.wait(START + 60), 540);
        schedule.failed(START, Some(u32::MAX), 0.5);
        assert_eq!(schedule.wait(START), 3600);
    }

    #[test]
    fn waking_up_refreshes_old_weather_once() {
        let mut schedule = Schedule::default();
        schedule.succeeded(START, 0.5);
        schedule.wake(START + 60);
        assert!(!schedule.due(START + 60));
        schedule.wake(START + 600);
        assert!(schedule.due(START + 600));
        // The network is not up yet, and then it is.
        schedule.failed(START + 600, None, 0.5);
        schedule.wake(START + 601);
        assert_eq!(schedule.wait(START + 601), 9);
    }

    #[test]
    fn a_clock_set_back_does_not_stop_it() {
        let mut schedule = Schedule::default();
        schedule.succeeded(START, 0.5);
        assert!(schedule.due(START - 86_400));
    }

    #[test]
    fn a_restart_keeps_the_rhythm() {
        assert!(!Schedule::since(START).due(START + 60));
        assert!(Schedule::since(START).due(START + 900));
    }
}
