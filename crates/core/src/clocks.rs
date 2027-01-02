//! Timers, a stopwatch and reminders.
//!
//! Everything is kept as moments in real time and not as "seconds left", so it stays right while
//! the app is closed or the PC sleeps, and an open timer writes nothing to disk. Nothing runs by
//! itself: set an alarm for `next_wake`, then call `ring`. Save after every change.
//!
//! The price: when somebody sets the clock of the PC by hand, running timers move with it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::private::Private;

/// Milliseconds since 1970, UTC. Time zones and daylight saving do not change it.
pub type Moment = u64;

/// For the `now` that everything here asks for.
pub fn now() -> Moment {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, millis)
}

fn millis(time: Duration) -> u64 {
    time.as_millis().try_into().unwrap_or(u64::MAX)
}

/// Timers and reminders share one list of numbers.
pub type Id = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Run {
    /// Rings at this moment.
    Until(Moment),
    /// Milliseconds left.
    Paused(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub id: Id,
    pub name: Private,
    /// The whole length in milliseconds, for a ring that empties.
    pub length: u64,
    run: Run,
}

impl Timer {
    pub fn left(&self, now: Moment) -> Duration {
        Duration::from_millis(match self.run {
            Run::Until(end) => end.saturating_sub(now),
            Run::Paused(left) => left,
        })
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.run, Run::Paused(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: Id,
    pub text: Private,
    pub due: Moment,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stopwatch {
    /// Collected before the last start, in milliseconds.
    before: u64,
    started: Option<Moment>,
    /// The time on the stopwatch at each lap, oldest first.
    laps: Vec<u64>,
}

impl Stopwatch {
    pub fn is_running(&self) -> bool {
        self.started.is_some()
    }

    pub fn time(&self, now: Moment) -> Duration {
        Duration::from_millis(self.total(now))
    }

    fn total(&self, now: Moment) -> u64 {
        self.before.saturating_add(self.started.map_or(0, |start| now.saturating_sub(start)))
    }

    pub fn start(&mut self, now: Moment) {
        self.started.get_or_insert(now);
    }

    pub fn stop(&mut self, now: Moment) {
        self.before = self.total(now);
        self.started = None;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Only counts while running. The oldest laps go first when there are far too many.
    pub fn lap(&mut self, now: Moment) {
        if self.is_running() {
            self.laps.push(self.total(now));
            if self.laps.len() > 999 {
                self.laps.remove(0);
            }
        }
    }

    pub fn laps(&self) -> impl DoubleEndedIterator<Item = Duration> {
        self.laps.iter().copied().map(Duration::from_millis)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Timer,
    Reminder,
    /// Never rings.
    Stopwatch,
}

/// Something that is due. Show it until it is clicked away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ring {
    pub kind: Kind,
    pub text: Private,
    /// How long ago it was due. Long after a night of sleep, or when the app was closed.
    pub late: Duration,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clocks {
    last_id: Id,
    timers: Vec<Timer>,
    reminders: Vec<Reminder>,
    pub stopwatch: Stopwatch,
}

impl Clocks {
    /// In the order they were made.
    pub fn timers(&self) -> &[Timer] {
        &self.timers
    }

    /// The next one first.
    pub fn reminders(&self) -> &[Reminder] {
        &self.reminders
    }

    pub fn add_timer(&mut self, name: Private, length: Duration, now: Moment) -> Id {
        let (id, length) = (self.new_id(), millis(length));
        self.timers.push(Timer { id, name, length, run: Run::Until(now.saturating_add(length)) });
        id
    }

    /// One that is already in the past rings right away.
    pub fn remind(&mut self, text: Private, due: Moment) -> Id {
        let id = self.new_id();
        let index = self.reminders.partition_point(|other| other.due <= due);
        self.reminders.insert(index, Reminder { id, text, due });
        id
    }

    fn new_id(&mut self) -> Id {
        self.last_id += 1;
        self.last_id
    }

    pub fn pause(&mut self, id: Id, now: Moment) {
        if let Some(timer) = self.timers.iter_mut().find(|timer| timer.id == id) {
            timer.run = Run::Paused(millis(timer.left(now)));
        }
    }

    pub fn resume(&mut self, id: Id, now: Moment) {
        if let Some(timer) = self.timers.iter_mut().find(|timer| timer.id == id)
            && let Run::Paused(left) = timer.run
        {
            timer.run = Run::Until(now.saturating_add(left));
        }
    }

    /// A timer or a reminder.
    pub fn remove(&mut self, id: Id) {
        self.timers.retain(|timer| timer.id != id);
        self.reminders.retain(|reminder| reminder.id != id);
    }

    /// When `ring` has something to say. `None` means no alarm is needed.
    pub fn next_wake(&self) -> Option<Moment> {
        let timers = self.timers.iter().filter_map(|timer| match timer.run {
            Run::Until(end) => Some(end),
            Run::Paused(_) => None,
        });
        timers.chain(self.reminders.first().map(|reminder| reminder.due)).min()
    }

    /// Takes out everything that is due, the oldest first.
    pub fn ring(&mut self, now: Moment) -> Vec<Ring> {
        let mut rings = vec![];
        let mut add = |kind, text: &Private, due| {
            rings.push(Ring { kind, text: text.clone(), late: Duration::from_millis(now - due) });
        };
        self.timers.retain(|timer| match timer.run {
            Run::Until(end) if end <= now => {
                add(Kind::Timer, &timer.name, end);
                false
            }
            _ => true,
        });
        self.reminders.retain(|reminder| {
            let due = reminder.due <= now;
            if due {
                add(Kind::Reminder, &reminder.text, reminder.due);
            }
            !due
        });
        rings.sort_by_key(|ring| std::cmp::Reverse(ring.late));
        rings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);
    const M: u64 = 60_000;

    fn restart(clocks: &Clocks) -> Clocks {
        serde_json::from_str(&serde_json::to_string(clocks).unwrap()).unwrap()
    }

    #[test]
    fn a_timer_rings_once() {
        let mut clocks = Clocks::default();
        assert_eq!(clocks.next_wake(), None);
        clocks.add_timer("Tea".into(), 3 * MINUTE, M);
        assert_eq!(clocks.next_wake(), Some(4 * M));
        assert_eq!(clocks.ring(4 * M - 1), []);
        let ring = Ring { kind: Kind::Timer, text: "Tea".into(), late: Duration::ZERO };
        assert_eq!(clocks.ring(4 * M), [ring]);
        assert_eq!((clocks.ring(9 * M), clocks.next_wake()), (vec![], None));
    }

    #[test]
    fn sleeping_or_restarting_loses_nothing() {
        let mut clocks = Clocks::default();
        clocks.remind("Trash".into(), 20 * M);
        clocks.add_timer("Pizza".into(), 12 * MINUTE, 0);
        clocks.remind("Tomorrow".into(), 1000 * M);
        clocks.stopwatch.start(5 * M);
        let mut clocks = restart(&clocks);
        let rings = clocks.ring(30 * M);
        let short: Vec<_> = rings.iter().map(|ring| (ring.text.0.as_str(), ring.late)).collect();
        assert_eq!(short, [("Pizza", 18 * MINUTE), ("Trash", 10 * MINUTE)]);
        assert_eq!(clocks.next_wake(), Some(1000 * M));
        assert_eq!(clocks.stopwatch.time(30 * M), 25 * MINUTE);
    }

    #[test]
    fn a_paused_timer_waits() {
        let mut clocks = Clocks::default();
        let id = clocks.add_timer("".into(), 10 * MINUTE, 0);
        clocks.pause(id, 4 * M);
        clocks.pause(id, 5 * M);
        let mut clocks = restart(&clocks);
        assert_eq!((clocks.next_wake(), clocks.ring(100 * M).len()), (None, 0));
        assert!(clocks.timers()[0].is_paused());
        clocks.resume(id, 100 * M);
        clocks.resume(id, 101 * M);
        assert_eq!(clocks.next_wake(), Some(106 * M));
        assert_eq!(clocks.timers()[0].left(103 * M), 3 * MINUTE);
        clocks.remove(id);
        assert_eq!(clocks.next_wake(), None);
    }

    #[test]
    fn numbers_are_never_used_twice() {
        let mut clocks = Clocks::default();
        let first = clocks.remind("".into(), 1);
        clocks.remove(first);
        assert_ne!(restart(&clocks).add_timer("".into(), MINUTE, 0), first);
    }

    #[test]
    fn the_stopwatch() {
        let mut watch = Stopwatch::default();
        watch.lap(5);
        watch.start(100);
        watch.start(150);
        watch.lap(300);
        watch.stop(400);
        assert_eq!(watch.time(9000).as_millis(), 300);
        watch.start(1000);
        // The clock of the PC was set back.
        assert_eq!(watch.time(10).as_millis(), 300);
        watch.lap(1100);
        assert_eq!(watch.laps().map(|lap| lap.as_millis()).collect::<Vec<_>>(), [200, 400]);
        watch.reset();
        assert_eq!(watch, Stopwatch::default());
    }

    #[test]
    fn nothing_personal_in_a_log() {
        let mut clocks = Clocks::default();
        clocks.remind("Call the doctor".into(), 1);
        assert!(!format!("{clocks:?} {:?}", clocks.clone().ring(2)).contains("doctor"));
    }
}
