//! The page for timers, reminders and the stopwatch: what a typed line means, and how everything
//! reads. `clocks` keeps the times.

use std::time::Duration;

use crate::clocks::{Clocks, Kind, Moment, Ring};
use crate::lists::{Action, Icon, List, Row};
use crate::private::Private;

/// One click starts a timer of this many minutes.
pub const PRESETS: [(u64, &str); 6] =
    [(1, "1 min"), (5, "5 min"), (10, "10 min"), (15, "15 min"), (30, "30 min"), (60, "1 h")];
pub const SNOOZE: Duration = Duration::from_secs(5 * 60);
const LONGEST: u64 = 99 * 3600;
const DAY: u32 = 24 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Timer {
        name: Private,
        length: Duration,
    },
    /// At this minute of the day. The second one is for "5:30", which can be in the afternoon too.
    Reminder {
        text: Private,
        at: u32,
        or: Option<u32>,
    },
}

/// Understands "10", "10 tea", "1h 20m pizza", "17:30 call back" and "call back at 5pm". `None`
/// when there is no time in it.
pub fn read(line: &str) -> Option<Wish> {
    let words: Vec<&str> = line.split_whitespace().collect();
    // The time comes first or last. The longest one wins, so that "1 h 20 min" stays together.
    let first = (1..=words.len()).rev().map(|end| (&words[..end], &words[end..]));
    let last = (1..words.len()).map(|start| (&words[start..], &words[..start]));
    first.chain(last).find_map(|(time, rest)| wish(time, rest.join(" ")))
}

fn wish(time: &[&str], text: String) -> Option<Wish> {
    let text = Private(text);
    let (first, rest) = time.split_first()?;
    if first.eq_ignore_ascii_case("at") && !rest.is_empty() {
        let (at, or) = time_of_day(&rest.concat(), true)?;
        return Some(Wish::Reminder { text, at, or });
    }
    let joined = if first.eq_ignore_ascii_case("in") { rest.concat() } else { time.concat() };
    if let Some((at, or)) = time_of_day(&joined, false) {
        return Some(Wish::Reminder { text, at, or });
    }
    length(&joined).map(|length| Wish::Timer { name: text, length })
}

/// "17:30", "5:30pm" or "5pm". A plain number only counts when it is clear that it is a time.
fn time_of_day(text: &str, clear: bool) -> Option<(u32, Option<u32>)> {
    let text = text.to_lowercase();
    let (digits, half) = match (text.strip_suffix("am"), text.strip_suffix("pm")) {
        (Some(digits), _) => (digits, Some(0)),
        (_, Some(digits)) => (digits, Some(12)),
        _ => (text.as_str(), None),
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        None if clear || half.is_some() => (digits, "0"),
        _ => return None,
    };
    let (hours, minute) = (number(hour)?, number(minute)?);
    if minute > 59 || hour.len() > 2 {
        return None;
    }
    let at = |hour: u32| hour * 60 + minute;
    match half {
        Some(half) => (1..=12).contains(&hours).then(|| (at(hours % 12 + half), None)),
        // Somebody who writes 05:30 means the morning.
        None if (1..=12).contains(&hours) && !hour.starts_with('0') => {
            Some((at(hours % 12), Some(at(hours % 12 + 12))))
        }
        None => (hours < 24).then(|| (at(hours), None)),
    }
}

fn number(text: &str) -> Option<u32> {
    // `parse` alone would also take "+5".
    text.bytes().all(|letter| letter.is_ascii_digit()).then(|| text.parse().ok())?
}

/// "10", "1h20", "1.5h" or "90sec", without spaces. A number alone is minutes.
fn length(text: &str) -> Option<Duration> {
    let text = text.to_lowercase();
    let mut rest = text.as_str();
    let (mut seconds, mut unit_before) = (0.0, 86_400.0);
    while !rest.is_empty() {
        let end = rest.find(|letter: char| !letter.is_ascii_digit() && letter != '.').unwrap_or(rest.len());
        let amount: f64 = rest[..end].parse().ok()?;
        rest = &rest[end..];
        let end = rest.find(|letter: char| letter.is_ascii_digit()).unwrap_or(rest.len());
        let unit = match &rest[..end] {
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            "" if unit_before == 86_400.0 || unit_before == 3600.0 => 60.0,
            _ => return None,
        };
        // "5 min 2 h" is more likely a mistake.
        if unit >= unit_before {
            return None;
        }
        unit_before = unit;
        seconds += amount * unit;
        rest = &rest[end..];
    }
    let seconds = seconds.round();
    (seconds >= 1.0 && seconds <= LONGEST as f64).then(|| Duration::from_secs(seconds as u64))
}

/// How long until the clock shows this, which can be tomorrow. `passed` is how much of the day is
/// over. On the day the clocks change, this can be an hour off.
pub fn until(at: u32, or: Option<u32>, passed: Duration) -> Duration {
    let day = Duration::from_secs(u64::from(DAY) * 60);
    let wait = |minute: u32| {
        let time = Duration::from_secs(u64::from(minute) * 60);
        if time > passed { time - passed } else { time + day - passed }
    };
    or.map_or(wait(at), |or| wait(at).min(wait(or)))
}

/// Rounded up, so a timer shows 0:01 until it is over.
fn seconds_up(time: Duration) -> u64 {
    time.as_millis().div_ceil(1000) as u64
}

fn digits(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// "10 min", "1 h 20 min" or "45 s".
pub fn spoken(length: Duration) -> String {
    let all = length.as_secs();
    let parts = [(all / 3600, "h"), (all / 60 % 60, "min"), (all % 60, "s")];
    let words: Vec<_> = parts
        .iter()
        .filter(|(amount, _)| *amount > 0)
        .map(|(amount, unit)| format!("{amount} {unit}"))
        .collect();
    words.join(" ")
}

/// What the notch shows next to the clock: the timer that is over first, or the stopwatch.
/// Minutes are enough until the last one, and keep it calm.
pub fn at_rest(clocks: &Clocks, now: Moment) -> Option<(Kind, String)> {
    let running = clocks.timers().iter().filter(|timer| !timer.is_paused());
    let brief = |seconds: u64, minutes: u64| match seconds {
        ..=60 => digits(seconds),
        _ if minutes >= 60 => format!("{}:{:02} h", minutes / 60, minutes % 60),
        _ => format!("{minutes} min"),
    };
    if let Some(left) = running.map(|timer| timer.left(now)).min() {
        let seconds = seconds_up(left);
        return Some((Kind::Timer, brief(seconds, seconds.div_ceil(60))));
    }
    let watch = &clocks.stopwatch;
    let seconds = watch.time(now).as_secs();
    watch.is_running().then(|| (Kind::Stopwatch, brief(seconds, seconds / 60)))
}

/// When something on screen reads differently. `exact` is for the page, which shows every second.
pub fn next_change(clocks: &Clocks, now: Moment, exact: bool) -> Option<Duration> {
    let down = |left: Duration| {
        let left = left.as_millis() as u64;
        let step = if exact || left <= 60_000 { 1000 } else { 60_000 };
        left - (left.div_ceil(step).max(1) - 1).saturating_mul(step).min(left)
    };
    let up = |time: Duration| {
        let time = time.as_millis() as u64;
        // The last text with seconds is 1:00, and it stays until 1:01.
        let step = if exact || time < 61_000 { 1000 } else { 60_000 };
        step - time % step
    };
    let running = clocks.timers().iter().filter(|timer| !timer.is_paused());
    let timers = running.map(|timer| down(timer.left(now)));
    let watch = clocks.stopwatch.is_running().then(|| up(clocks.stopwatch.time(now)));
    timers.chain(watch).min().map(|wait| Duration::from_millis(wait.max(1)))
}

/// `time` writes a moment the way people in this country do.
pub fn list(clocks: &Clocks, now: Moment, time: impl Fn(Moment) -> String) -> List {
    let row = |kind, title: Private, note: String, on, action| Row {
        icon: Icon::Kind(kind),
        title,
        note: Private(note),
        on,
        locked: false,
        percent: None,
        action,
    };
    let timers = clocks.timers().iter().map(|timer| {
        let (length, on) = (spoken(Duration::from_millis(timer.length)), !timer.is_paused());
        let name = Some(timer.name.clone()).filter(|name| !name.0.is_empty());
        let note = match (&name, on) {
            (None, true) => String::new(),
            (None, false) => "Paused".into(),
            (Some(_), true) => length.clone(),
            (Some(_), false) => format!("{length}, paused"),
        };
        let name = name.unwrap_or_else(|| Private(length));
        let title = Private(format!("{}  {}", digits(seconds_up(timer.left(now))), name.0));
        row("timer", title, note, on, Action::Timer(timer.id))
    });
    let reminders = clocks.reminders().iter().map(|reminder| {
        let text = if reminder.text.0.is_empty() { "Reminder".into() } else { reminder.text.clone() };
        row("reminder", text, time(reminder.due), true, Action::Nothing)
    });
    let watch = &clocks.stopwatch;
    let passed = watch.time(now);
    let note = match (watch.is_running(), passed.is_zero()) {
        (true, _) => "Click to stop",
        (_, true) => "Click to start",
        _ => "Click to go on",
    };
    let title = Private(format!("{}  Stopwatch", digits(passed.as_secs())));
    let watch = row("stopwatch", title, note.into(), watch.is_running(), Action::Stopwatch);
    let others = clocks.timers().len() + clocks.reminders().len();
    List {
        title: "Timer",
        switch: None,
        rows: timers.chain(reminders).chain([watch]).collect(),
        removable: others + usize::from(!passed.is_zero()),
        hint: None,
        more: "",
        more_at: "",
    }
}

/// Takes away the row with this number, in the order of `list`. The stopwatch goes back to zero.
pub fn remove(clocks: &mut Clocks, index: usize) {
    let ids = clocks.timers().iter().map(|timer| timer.id);
    match ids.chain(clocks.reminders().iter().map(|reminder| reminder.id)).nth(index) {
        Some(id) => clocks.remove(id),
        None => clocks.stopwatch.reset(),
    }
}

/// The two lines of the alert when something is due.
pub fn words(ring: &Ring) -> (String, String) {
    let minutes = ring.late.as_secs() / 60;
    let late = match minutes {
        0 => None,
        1..60 => Some(format!("{minutes} min ago")),
        60..1440 => Some(format!("{} h ago", minutes / 60)),
        _ => Some("More than a day ago".into()),
    };
    let what = if ring.kind == Kind::Reminder { "Reminder" } else { "Time is up" };
    match (ring.text.0.is_empty(), late) {
        (true, late) => (what.into(), late.unwrap_or_default()),
        (false, late) => (ring.text.0.clone(), late.unwrap_or_else(|| what.into())),
    }
}

/// Rings again a little later.
pub fn snooze(clocks: &mut Clocks, ring: &Ring, now: Moment) {
    if ring.kind == Kind::Reminder {
        clocks.remind(ring.text.clone(), now + SNOOZE.as_millis() as u64);
    } else {
        clocks.add_timer(ring.text.clone(), SNOOZE, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer(name: &str, seconds: u64) -> Option<Wish> {
        Some(Wish::Timer { name: name.into(), length: Duration::from_secs(seconds) })
    }

    fn reminder(text: &str, at: u32, or: Option<u32>) -> Option<Wish> {
        Some(Wish::Reminder { text: text.into(), at, or })
    }

    #[test]
    fn reads_how_long() {
        for (line, name, seconds) in [
            ("10", "", 600),
            ("10 tea", "tea", 600),
            ("tea 10", "tea", 600),
            ("in 20 min call Bob", "call Bob", 1200),
            ("call Bob in 20 min", "call Bob", 1200),
            ("1h 20m pizza", "pizza", 4800),
            ("1 h 20 min pizza", "pizza", 4800),
            ("1h30", "", 5400),
            ("1.5h", "", 5400),
            ("90 sec eggs", "eggs", 90),
        ] {
            assert_eq!(read(line), timer(name, seconds), "{line}");
        }
    }

    #[test]
    fn reads_when() {
        assert_eq!(read("17:30 call back"), reminder("call back", 1050, None));
        assert_eq!(read("call back at 5pm"), reminder("call back", 1020, None));
        assert_eq!(read("5:30 pm"), reminder("", 1050, None));
        assert_eq!(read("12am"), reminder("", 0, None));
        assert_eq!(read("05:30 run"), reminder("run", 330, None));
        assert_eq!(read("5:30 run"), reminder("run", 330, Some(1050)));
        assert_eq!(read("lunch at 12"), reminder("lunch", 0, Some(720)));
    }

    #[test]
    fn says_when_it_does_not_understand() {
        for line in ["", "tea", "0", "-5", "25:00", "5:7", "13pm", "500h", "5min2h", "at", "in", "."] {
            assert_eq!(read(line), None, "{line}");
        }
    }

    #[test]
    fn a_time_that_is_over_means_tomorrow() {
        let passed = Duration::from_secs(14 * 3600);
        assert_eq!(until(15 * 60, None, passed), Duration::from_secs(3600));
        assert_eq!(until(14 * 60, None, passed), Duration::from_secs(24 * 3600));
        assert_eq!(until(330, Some(1050), passed), Duration::from_secs(3 * 3600 + 1800));
    }

    #[test]
    fn at_rest_it_counts_minutes_until_the_last_one() {
        let mut clocks = Clocks::default();
        assert_eq!((at_rest(&clocks, 0), next_change(&clocks, 0, false)), (None, None));
        clocks.stopwatch.start(0);
        clocks.add_timer("".into(), Duration::from_secs(150), 0);
        let mut now = 0;
        let mut seen = vec![];
        while let Some((_, text)) = at_rest(&clocks, now).filter(|_| clocks.ring(now).is_empty()) {
            if seen.last() != Some(&text) {
                seen.push(text);
            }
            now += next_change(&clocks, now, false).unwrap().as_millis() as u64;
        }
        assert_eq!(seen[..4], ["3 min", "2 min", "1:00", "0:59"]);
        assert_eq!((seen.last().unwrap().as_str(), seen.len(), now), ("0:01", 62, 150_000));
        assert_eq!(at_rest(&clocks, now), Some((Kind::Stopwatch, "2 min".into())));
        assert_eq!(at_rest(&clocks, 4_000_000).unwrap().1, "1:06 h");
    }

    #[test]
    fn every_text_changes_exactly_when_it_says() {
        let mut clocks = Clocks::default();
        clocks.stopwatch.start(0);
        for exact in [true, false] {
            let text = |clocks: &Clocks, now| match exact {
                true => list(clocks, now, |_| String::new()).rows[0].title.0.clone(),
                false => at_rest(clocks, now).unwrap().1,
            };
            let mut now = 300;
            while now < 400_000 {
                let wait = next_change(&clocks, now, exact).unwrap().as_millis() as u64;
                assert_eq!(text(&clocks, now), text(&clocks, now + wait - 1));
                assert_ne!(text(&clocks, now), text(&clocks, now + wait), "{now}");
                now += wait;
            }
        }
    }

    #[test]
    fn the_page_lists_everything_and_can_take_it_away() {
        let mut clocks = Clocks::default();
        clocks.add_timer("tea".into(), Duration::from_secs(600), 0);
        let paused = clocks.add_timer("".into(), Duration::from_secs(4800), 0);
        clocks.pause(paused, 1_000);
        clocks.remind("call".into(), 5_000);
        let list = |clocks: &Clocks| list(clocks, 1_500, |due| format!("at {due}"));
        let rows = |clocks: &Clocks| -> Vec<String> {
            list(clocks).rows.iter().map(|row| format!("{}|{}", row.title.0, row.note.0)).collect()
        };
        assert_eq!(
            rows(&clocks),
            [
                "9:59  tea|10 min",
                "1:19:59  1 h 20 min|Paused",
                "call|at 5000",
                "0:00  Stopwatch|Click to start"
            ]
        );
        assert_eq!(list(&clocks).removable, 3);
        clocks.stopwatch.start(0);
        assert_eq!(list(&clocks).removable, 4);
        for index in [3, 2, 0] {
            remove(&mut clocks, index);
        }
        assert_eq!(rows(&clocks), ["1:19:59  1 h 20 min|Paused", "0:00  Stopwatch|Click to start"]);
    }

    #[test]
    fn snoozing_rings_again_with_the_same_words() {
        let mut clocks = Clocks::default();
        clocks.add_timer("tea".into(), Duration::from_secs(1), 0);
        clocks.remind("call".into(), 2_000);
        let rings = clocks.ring(122_000);
        assert_eq!(words(&rings[0]), ("tea".into(), "2 min ago".into()));
        assert_eq!(words(&rings[1]), ("call".into(), "2 min ago".into()));
        rings.iter().for_each(|ring| snooze(&mut clocks, ring, 122_000));
        assert!(clocks.ring(421_999).is_empty());
        let again = clocks.ring(422_000);
        assert_eq!(again.iter().map(|ring| ring.kind).collect::<Vec<_>>(), [Kind::Timer, Kind::Reminder]);
        assert_eq!(words(&again[0]), ("tea".into(), "Time is up".into()));
        let unnamed = Ring { kind: Kind::Timer, text: "".into(), late: Duration::ZERO };
        assert_eq!(words(&unnamed), ("Time is up".into(), String::new()));
    }
}
