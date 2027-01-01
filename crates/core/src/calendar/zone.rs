//! Time zones. A feed describes the zones it uses, so no zone list is needed here.

use super::date::{DAY, Date};
use super::rule::{Every, Rule};
use super::stamp::Stamp;

/// How far local time is ahead of UTC, in seconds. The app answers this for the zone the
/// computer is in.
pub trait LocalZone {
    fn offset_at(&self, utc: i64) -> i32;
}

impl<F: Fn(i64) -> i32> LocalZone for F {
    fn offset_at(&self, utc: i64) -> i32 {
        self(utc)
    }
}

/// One change of the clocks, which may happen again every year.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The wall clock time, before the change, of the first time it happens.
    pub first: i64,
    pub from: i32,
    pub to: i32,
    pub rule: Option<Rule>,
    pub also: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    pub changes: Vec<Change>,
}

/// Reads `-0500` or `+053000`.
pub fn offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let sign = match text.as_bytes().first()? {
        b'-' => -1,
        b'+' => 1,
        _ => return None,
    };
    let digits = &text[1..];
    if !(digits.len() == 4 || digits.len() == 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: i32 = digits.get(..4)?.parse().ok()?;
    let seconds: i32 = digits.get(4..).filter(|s| !s.is_empty()).map_or(Some(0), |s| s.parse().ok())?;
    let total = number / 100 * 3600 + number % 100 * 60 + seconds;
    (total < DAY as i32).then_some(sign * total)
}

impl Change {
    pub fn usable(&self) -> bool {
        self.rule
            .as_ref()
            .is_none_or(|rule| rule.every == Every::Year && rule.interval == 1 && rule.count.is_none())
    }

    /// The last time this change happened, up to `utc`.
    fn last(&self, utc: i64) -> Option<i64> {
        let from = i64::from(self.from);
        let mut times: Vec<i64> = self.also.iter().chain([&self.first]).map(|wall| wall - from).collect();
        if let Some(rule) = &self.rule {
            let (start, clock) = (self.first.div_euclid(DAY), self.first.rem_euclid(DAY));
            let years =
                i64::from(Date::from_days((utc + from).div_euclid(DAY)).year - Date::from_days(start).year);
            for index in (years - 1).max(0)..=years {
                times.extend(rule.period(start, index).iter().map(|day| day * DAY + clock - from).filter(
                    |time| {
                        let ended = match &rule.until {
                            Some(Stamp::Utc(until)) => time > until,
                            Some(until) => time + from > until.written(),
                            None => false,
                        };
                        *time >= self.first - from && !ended
                    },
                ));
            }
        }
        times.into_iter().filter(|time| *time <= utc).max()
    }
}

impl LocalZone for Zone {
    fn offset_at(&self, utc: i64) -> i32 {
        let latest = self.changes.iter().filter_map(|change| Some((change.last(utc)?, change.to))).max();
        let before_any =
            || self.changes.iter().min_by_key(|change| change.first).map_or(0, |change| change.from);
        latest.map_or_else(before_any, |(_, to)| to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(first: &str, from: &str, to: &str, rule: &str) -> Change {
        Change {
            first: Stamp::parse(first, None).unwrap().written(),
            from: offset(from).unwrap(),
            to: offset(to).unwrap(),
            rule: Some(Rule::parse(rule).unwrap()),
            also: vec![],
        }
    }

    fn eastern() -> Zone {
        Zone {
            changes: vec![
                change("19700308T020000", "-0500", "-0400", "FREQ=YEARLY;BYMONTH=3;BYDAY=2SU"),
                change("19701101T020000", "-0400", "-0500", "FREQ=YEARLY;BYMONTH=11;BYDAY=1SU"),
            ],
        }
    }

    fn at(text: &str) -> i32 {
        eastern().offset_at(Stamp::parse(text, None).unwrap().written()) / 3600
    }

    #[test]
    fn clocks_change_at_the_right_second() {
        assert_eq!(at("20270314T065959Z"), -5);
        assert_eq!(at("20270314T070000Z"), -4);
        assert_eq!(at("20271107T055959Z"), -4);
        assert_eq!(at("20271107T060000Z"), -5);
        assert_eq!(at("20270101T000000Z"), -5);
        assert_eq!(at("19600101T000000Z"), -5);
    }

    #[test]
    fn offsets() {
        assert_eq!(offset("-0500"), Some(-18_000));
        assert_eq!(offset("+053015"), Some(19_815));
        for bad in ["", "0500", "+5", "+05:00", "+\u{e9}\u{e9}", "+9900"] {
            assert_eq!(offset(bad), None, "{bad}");
        }
    }
}
