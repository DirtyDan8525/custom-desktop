//! How far along a song is, worked out from the last thing the player said instead of asking again
//! and again.

use std::time::{Duration, Instant};

/// Exactly what the player reported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub position: Duration,
    pub length: Duration,
    /// 1 is normal speed.
    pub rate: f64,
    /// The player's own time stamp. Only used to tell reports apart.
    pub stamp: i64,
    /// How long ago the position was right, if the player gave a believable time.
    pub age: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub length: Duration,
    /// How fast the position moves. 0 while paused.
    pub rate: f64,
    position: Duration,
    at: Instant,
}

impl Progress {
    pub fn position(&self, now: Instant) -> Duration {
        let passed = now.saturating_duration_since(self.at).mul_f64(self.rate);
        (self.position + passed).min(self.length)
    }

    /// From 0 to 1.
    pub fn fraction(&self, now: Instant) -> f32 {
        self.position(now).div_duration_f32(self.length)
    }

    /// When a bar this many pixels wide next grows by a pixel. `None` if it stands still.
    pub fn next_step(&self, now: Instant, pixels: u32) -> Option<Instant> {
        let position = self.position(now);
        if self.rate <= 0.0 || pixels == 0 || position >= self.length {
            return None;
        }
        let pixel = self.length / pixels;
        let left = (self.length - position).min(pixel).div_f64(self.rate);
        // Never so soon that the app would be busy all the time.
        Some(now + left.max(Duration::from_millis(50)))
    }
}

/// Turns reports into progress. Players often say nothing new when pausing, so this remembers
/// where the song was.
#[derive(Default)]
pub struct Tracker(Option<(Report, Progress)>);

impl Tracker {
    /// `None` means the player does not say how long the song is or where it is.
    pub fn update(&mut self, now: Instant, report: Option<Report>, playing: bool) -> Option<Progress> {
        let Some(report) = report.filter(|report| !report.length.is_zero()) else {
            self.0 = None;
            return None;
        };
        // Some players say 0 or nonsense while playing normally.
        let speed = if report.rate.is_finite() && report.rate > 0.0 { report.rate.min(16.0) } else { 1.0 };
        let rate = if playing { speed } else { 0.0 };

        let same_report = |old: &Report| (old.stamp, old.position) == (report.stamp, report.position);
        let position = match &self.0 {
            Some((old, known)) if same_report(old) && known.length == report.length => known.position(now),
            _ => {
                let age = report.age.filter(|age| playing && *age < report.length).unwrap_or_default();
                (report.position + age.mul_f64(speed)).min(report.length)
            }
        };
        let mut next = Progress { length: report.length, rate, position, at: now };
        // Keep the old answer if the new one says the same, so nothing has to be drawn again.
        if let Some((_, known)) = &self.0
            && (known.length, known.rate) == (next.length, next.rate)
            && known.position(now).abs_diff(position) < Duration::from_secs(1)
        {
            next = *known;
        }
        self.0 = Some((report, next));
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn report(position: u64, stamp: i64) -> Option<Report> {
        Some(Report { position: secs(position), length: secs(200), rate: 1.0, stamp, age: Some(secs(0)) })
    }

    #[test]
    fn moves_by_itself_and_stops_at_the_end() {
        let now = Instant::now();
        let progress = Tracker::default().update(now, report(50, 1), true).unwrap();
        assert_eq!(progress.position(now + secs(50)), secs(100));
        assert_eq!(progress.fraction(now + secs(50)), 0.5);
        assert_eq!(progress.position(now + secs(900)), secs(200));
    }

    #[test]
    fn an_old_report_is_brought_up_to_date() {
        let now = Instant::now();
        let old = report(50, 1).map(|report| Report { age: Some(secs(30)), ..report });
        assert_eq!(Tracker::default().update(now, old, true).unwrap().position(now), secs(80));
        assert_eq!(Tracker::default().update(now, old, false).unwrap().position(now), secs(50));
        // A player that never sets the time would otherwise always seem to be at the end.
        let wrong = report(50, 1).map(|report| Report { age: Some(secs(999_999)), ..report });
        assert_eq!(Tracker::default().update(now, wrong, true).unwrap().position(now), secs(50));
    }

    #[test]
    fn pausing_without_a_new_report_keeps_the_place() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        tracker.update(now, report(50, 1), true);
        let paused = tracker.update(now + secs(10), report(50, 1), false).unwrap();
        assert_eq!(paused.position(now + secs(99)), secs(60));
        let again = tracker.update(now + secs(99), report(50, 1), true).unwrap();
        assert_eq!(again.position(now + secs(100)), secs(61));
    }

    #[test]
    fn seeking_jumps_but_routine_reports_change_nothing() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let first = tracker.update(now, report(50, 1), true);
        assert_eq!(tracker.update(now + secs(5), report(55, 2), true), first);
        let seek = tracker.update(now + secs(6), report(150, 3), true).unwrap();
        assert_eq!(seek.position(now + secs(6)), secs(150));
    }

    #[test]
    fn a_player_that_says_nothing_has_no_progress() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.update(Instant::now(), None, true), None);
        let empty = report(0, 1).map(|report| Report { length: secs(0), ..report });
        assert_eq!(tracker.update(Instant::now(), empty, true), None);
    }

    #[test]
    fn odd_speeds_are_survived() {
        let now = Instant::now();
        for (rate, expected) in [(0.0, 60), (f64::NAN, 60), (-3.0, 60), (2.0, 70)] {
            let odd = report(50, 1).map(|report| Report { rate, ..report });
            let progress = Tracker::default().update(now, odd, true).unwrap();
            assert_eq!(progress.position(now + secs(10)), secs(expected));
        }
    }

    #[test]
    fn the_bar_only_wakes_the_app_when_it_moves() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let playing = tracker.update(now, report(50, 1), true).unwrap();
        assert_eq!(playing.next_step(now, 100), Some(now + secs(2)));
        assert_eq!(playing.next_step(now + secs(150), 100), None);
        let paused = tracker.update(now, report(50, 1), false).unwrap();
        assert_eq!(paused.next_step(now, 100), None);
    }
}
