//! Repeat rules: "every second Tuesday", "the last Friday of the month" and so on.

use super::date::{Date, days_in_month, weekday};
use super::stamp::Stamp;

/// Stops a hostile feed from keeping us busy. Over 130 years of a daily event.
const MAX_PERIODS: i64 = 50_000;

pub const UNREADABLE: &str = "a repeat rule that could not be read";
pub const UNSUPPORTED: &str = "a kind of repeat rule that is not supported";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub every: Every,
    pub interval: i64,
    pub count: Option<u32>,
    pub until: Option<Stamp>,
    /// Which one (0 for all of them, -1 for the last), and the weekday from Monday.
    by_day: Vec<(i32, u8)>,
    by_month_day: Vec<i32>,
    by_month: Vec<u8>,
    by_position: Vec<i32>,
    week_start: u8,
}

fn day_code(text: &str) -> Option<u8> {
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|code| *code == text).map(|at| at as u8)
}

fn list<T>(text: &str, read: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, &'static str> {
    text.split(',').map(|part| read(part.trim()).ok_or(UNREADABLE)).collect()
}

fn signed(text: &str, limit: i32) -> Option<i32> {
    text.parse().ok().filter(|number: &i32| *number != 0 && number.abs() <= limit)
}

impl Rule {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut every = None;
        let mut rule = Self {
            every: Every::Day,
            interval: 1,
            count: None,
            until: None,
            by_day: vec![],
            by_month_day: vec![],
            by_month: vec![],
            by_position: vec![],
            week_start: 0,
        };
        for part in text.split(';').filter(|part| !part.is_empty()) {
            let (name, value) = part.split_once('=').ok_or(UNREADABLE)?;
            let value = value.trim().to_ascii_uppercase();
            match name.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    every = Some(match value.as_str() {
                        "DAILY" => Every::Day,
                        "WEEKLY" => Every::Week,
                        "MONTHLY" => Every::Month,
                        "YEARLY" => Every::Year,
                        _ => return Err(UNSUPPORTED),
                    });
                }
                "INTERVAL" => {
                    rule.interval =
                        value.parse().ok().filter(|n| (1..=10_000).contains(n)).ok_or(UNREADABLE)?;
                }
                "COUNT" => rule.count = Some(value.parse().ok().filter(|n| *n > 0).ok_or(UNREADABLE)?),
                "UNTIL" => rule.until = Some(Stamp::parse(&value, None).ok_or(UNREADABLE)?),
                "BYDAY" => {
                    rule.by_day = list(&value, |text| {
                        let split = text.len().checked_sub(2).filter(|at| text.is_char_boundary(*at))?;
                        let (which, day) = text.split_at(split);
                        let which = if which.is_empty() { 0 } else { signed(which, 53)? };
                        Some((which, day_code(day)?))
                    })?;
                }
                "BYMONTHDAY" => rule.by_month_day = list(&value, |text| signed(text, 31))?,
                "BYMONTH" => {
                    rule.by_month = list(&value, |text| text.parse().ok().filter(|m| (1..=12).contains(m)))?;
                }
                "BYSETPOS" => rule.by_position = list(&value, |text| signed(text, 366))?,
                "WKST" => rule.week_start = day_code(&value).ok_or(UNREADABLE)?,
                _ => return Err(UNSUPPORTED),
            }
        }
        rule.every = every.ok_or(UNREADABLE)?;
        let numbered = rule.by_day.iter().any(|(which, _)| *which != 0);
        let short = matches!(rule.every, Every::Day | Every::Week);
        if short && numbered || rule.every == Every::Week && !rule.by_month_day.is_empty() {
            return Err(UNSUPPORTED);
        }
        Ok(rule)
    }

    /// Days of one month that fit the rule.
    fn month_days(&self, year: i32, month: u8, default: u8) -> Vec<i64> {
        let Some(first) = Date::new(year, month, 1).map(Date::days) else { return vec![] };
        let length = i32::from(days_in_month(year, month));
        let mut days: Vec<i64> = (0..i64::from(length)).map(|day| first + day).collect();
        if self.by_month_day.is_empty() && self.by_day.is_empty() {
            days.retain(|day| *day == first + i64::from(default) - 1);
        }
        if !self.by_month_day.is_empty() {
            days.retain(|day| {
                let number = (day - first) as i32 + 1;
                self.by_month_day.contains(&number) || self.by_month_day.contains(&(number - length - 1))
            });
        }
        self.keep_weekdays(&mut days, first, first + i64::from(length) - 1);
        days
    }

    fn keep_weekdays(&self, days: &mut Vec<i64>, first: i64, last: i64) {
        if self.by_day.is_empty() {
            return;
        }
        days.retain(|day| {
            let from_start = ((day - first) / 7 + 1) as i32;
            let from_end = -((last - day) / 7 + 1) as i32;
            self.by_day.iter().any(|(which, wanted)| {
                *wanted == weekday(*day) && (*which == 0 || *which == from_start || *which == from_end)
            })
        });
    }

    /// Every day that fits in the period `index` steps after the one holding `start`, in order.
    pub fn period(&self, start: i64, index: i64) -> Vec<i64> {
        let step = index * self.interval;
        let date = Date::from_days(start);
        let month_fits =
            |day: &i64| self.by_month.is_empty() || self.by_month.contains(&Date::from_days(*day).month);
        let mut days = match self.every {
            Every::Day => {
                let day = start + step;
                let on = Date::from_days(day);
                let mut days = vec![day];
                if !self.by_month_day.is_empty() {
                    days = self.month_days(on.year, on.month, on.day);
                    days.retain(|fits| *fits == day);
                }
                self.keep_weekdays(&mut days, day, day);
                days
            }
            Every::Week => {
                let into_week = i64::from((weekday(start) + 7 - self.week_start) % 7);
                let week = start - into_week + step * 7;
                (week..week + 7)
                    .filter(|day| match self.by_day.is_empty() {
                        true => weekday(*day) == weekday(start),
                        false => self.by_day.iter().any(|(_, wanted)| *wanted == weekday(*day)),
                    })
                    .collect()
            }
            Every::Month => {
                let month = i64::from(date.year) * 12 + i64::from(date.month) - 1 + step;
                self.month_days(month.div_euclid(12) as i32, month.rem_euclid(12) as u8 + 1, date.day)
            }
            Every::Year => self.year_days(date, (i64::from(date.year) + step) as i32),
        };
        days.retain(month_fits);
        if !self.by_position.is_empty() {
            let length = days.len() as i32;
            let mut at = 0;
            days.retain(|_| {
                at += 1;
                self.by_position.contains(&at) || self.by_position.contains(&(at - length - 1))
            });
        }
        days
    }

    fn year_days(&self, start: Date, year: i32) -> Vec<i64> {
        let only_weekdays =
            !self.by_day.is_empty() && self.by_month.is_empty() && self.by_month_day.is_empty();
        if only_weekdays {
            // "The 20th Monday" counts from the start of the year, not of a month.
            let (Some(first), Some(last)) = (Date::new(year, 1, 1), Date::new(year, 12, 31)) else {
                return vec![];
            };
            let mut days = (first.days()..=last.days()).collect();
            self.keep_weekdays(&mut days, first.days(), last.days());
            return days;
        }
        let all: Vec<u8> = (1..=12).collect();
        let months = if !self.by_month.is_empty() {
            self.by_month.clone()
        } else if self.by_month_day.is_empty() {
            vec![start.month]
        } else {
            all
        };
        let mut days: Vec<i64> =
            months.into_iter().flat_map(|month| self.month_days(year, month, start.day)).collect();
        days.sort_unstable();
        days.dedup();
        days
    }

    /// The days from `from` to `to` on which something starting on `start` happens.
    /// `allowed` says whether a day is still before the end of the rule.
    pub fn days(
        &self,
        start: i64,
        from: i64,
        to: i64,
        allowed: impl Fn(i64) -> bool,
    ) -> Result<Vec<i64>, &'static str> {
        let mut found = vec![];
        if (from..=to).contains(&start) {
            found.push(start);
        }
        // The first one always counts, even if it does not fit the rule.
        let mut left = self.count.map_or(u32::MAX, |count| count - 1);
        let length = match self.every {
            Every::Day => 1,
            Every::Week => 7,
            Every::Month => 31,
            Every::Year => 366,
        } * self.interval;
        // Without a count, old repeats can be skipped instead of walked through.
        let first = if self.count.is_none() { ((from - start) / length - 1).max(0) } else { 0 };
        for index in first..first + MAX_PERIODS {
            if self.beyond(start, index, to) {
                return Ok(found);
            }
            for day in self.period(start, index) {
                if day <= start {
                    continue;
                }
                if left == 0 || day > to || !allowed(day) {
                    return Ok(found);
                }
                left = left.saturating_sub(u32::from(self.count.is_some()));
                if day >= from {
                    found.push(day);
                }
            }
        }
        Err("a repeat rule that is too long")
    }

    /// Whether the whole period lies after `to`. Needed for rules that never match.
    fn beyond(&self, start: i64, index: i64, to: i64) -> bool {
        let shortest = match self.every {
            Every::Day => 1,
            Every::Week => 7,
            Every::Month => 28,
            Every::Year => 365,
        };
        start + (index * self.interval - 1) * shortest > to
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i64 {
        let number = |range: std::ops::Range<usize>| text[range].parse::<u32>().unwrap();
        Date::new(number(0..4) as i32, number(4..6) as u8, number(6..8) as u8).unwrap().days()
    }

    fn on(rule: &str, start: &str, from: &str, to: &str) -> Vec<String> {
        let days = Rule::parse(rule).unwrap().days(day(start), day(from), day(to), |_| true).unwrap();
        days.into_iter()
            .map(|day| {
                let date = Date::from_days(day);
                format!("{:02}{:02}", date.month, date.day)
            })
            .collect()
    }

    #[test]
    fn every_third_day() {
        assert_eq!(on("FREQ=DAILY;INTERVAL=3", "20200101", "20270101", "20270110"), ["0103", "0106", "0109"]);
    }

    #[test]
    fn a_count_includes_the_ones_already_past() {
        assert_eq!(on("FREQ=DAILY;COUNT=5", "20261230", "20270101", "20270201"), ["0101", "0102", "0103"]);
        let weekly = on("FREQ=WEEKLY;BYDAY=MO,WE;COUNT=3", "20270104", "20270101", "20270201");
        assert_eq!(weekly, ["0104", "0106", "0111"]);
    }

    #[test]
    fn every_second_week_depends_on_the_first_day_of_the_week() {
        // The example from the standard: the same rule gives other days with another week start.
        let monday =
            on("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO", "19970805", "19970801", "19971001");
        assert_eq!(monday, ["0805", "0810", "0819", "0824"]);
        let sunday =
            on("FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU", "19970805", "19970801", "19971001");
        assert_eq!(sunday, ["0805", "0817", "0819", "0831"]);
    }

    #[test]
    fn monthly_rules() {
        let (from, to) = ("20270101", "20270430");
        assert_eq!(on("FREQ=MONTHLY;BYDAY=2TU", "20260113", from, to), ["0112", "0209", "0309", "0413"]);
        assert_eq!(on("FREQ=MONTHLY;BYDAY=-1FR", "20260130", from, to), ["0129", "0226", "0326", "0430"]);
        assert_eq!(on("FREQ=MONTHLY", "20261031", from, to), ["0131", "0331"]);
        assert_eq!(on("FREQ=MONTHLY;BYMONTHDAY=-1", "20261031", from, to), ["0131", "0228", "0331", "0430"]);
        let working_day = on("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "20261231", from, to);
        assert_eq!(working_day, ["0129", "0226", "0331", "0430"]);
    }

    #[test]
    fn yearly_rules() {
        assert_eq!(on("FREQ=YEARLY", "20000314", "20270101", "20281231"), ["0314", "0314"]);
        assert_eq!(on("FREQ=YEARLY", "20240229", "20250101", "20291231"), ["0229"]);
        assert_eq!(on("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", "20201126", "20270101", "20271231"), ["1125"]);
        assert_eq!(on("FREQ=YEARLY;BYDAY=20MO", "19970519", "19980101", "19981231"), ["0518"]);
    }

    #[test]
    fn a_rule_that_never_matches_still_ends() {
        assert_eq!(on("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", "20270101", "20270101", "20990101"), ["0101"]);
    }

    #[test]
    fn rules_we_cannot_follow_are_refused() {
        for text in ["FREQ=HOURLY", "FREQ=YEARLY;BYWEEKNO=20", "FREQ=DAILY;BYHOUR=9", "FREQ=WEEKLY;BYDAY=2MO"]
        {
            assert_eq!(Rule::parse(text), Err(UNSUPPORTED), "{text}");
        }
        for text in
            ["", "FREQ", "FREQ=DAILY;INTERVAL=0", "FREQ=WEEKLY;BYDAY=\u{e9}\u{e9}", "FREQ=DAILY;COUNT=x"]
        {
            assert!(Rule::parse(text).is_err(), "{text}");
        }
    }
}
