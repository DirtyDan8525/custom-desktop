//! Dates and times as written in a calendar feed, before the time zone is worked out.

use super::date::{DAY, Date, Wall};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stamp {
    /// A whole day, the same everywhere. Counted from 1970.
    Day(i64),
    /// Exact.
    Utc(i64),
    /// A wall clock time in the named zone.
    Zoned(i64, String),
    /// A wall clock time wherever the reader is.
    Floating(i64),
}

impl Stamp {
    pub fn parse(text: &str, zone: Option<&str>) -> Option<Self> {
        let text = text.trim();
        let number = |from: usize, to: usize| {
            let part = text.get(from..to).filter(|part| part.bytes().all(|b| b.is_ascii_digit()))?;
            part.parse::<u32>().ok()
        };
        let date = Date::new(number(0, 4)? as i32, number(4, 6)? as u8, number(6, 8)? as u8)?;
        if text.len() == 8 {
            return Some(Self::Day(date.days()));
        }
        let (hour, minute, second) = (number(9, 11)?, number(11, 13)?, number(13, 15)?);
        if &text[8..9] != "T" || hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        let seconds = date.days() * DAY + i64::from(hour * 3600 + minute * 60 + second.min(59));
        match (&text[15..], zone) {
            ("Z", _) => Some(Self::Utc(seconds)),
            ("", Some("UTC" | "GMT" | "Etc/UTC" | "Etc/GMT")) => Some(Self::Utc(seconds)),
            ("", Some(zone)) => Some(Self::Zoned(seconds, zone.to_owned())),
            ("", None) => Some(Self::Floating(seconds)),
            _ => None,
        }
    }

    /// The written date and time, ignoring the zone.
    pub fn written(&self) -> i64 {
        match self {
            Self::Day(day) => day * DAY,
            Self::Utc(seconds) | Self::Zoned(seconds, _) | Self::Floating(seconds) => *seconds,
        }
    }

    pub fn day(&self) -> i64 {
        self.written().div_euclid(DAY)
    }

    /// The same time of day and zone, on another day.
    pub fn on_day(&self, day: i64) -> Self {
        let seconds = day * DAY + self.written().rem_euclid(DAY);
        match self {
            Self::Day(_) => Self::Day(day),
            Self::Utc(_) => Self::Utc(seconds),
            Self::Zoned(_, zone) => Self::Zoned(seconds, zone.clone()),
            Self::Floating(_) => Self::Floating(seconds),
        }
    }
}

/// Reads a length such as `PT1H30M` or `P2D`, in seconds.
pub fn duration(text: &str) -> Option<i64> {
    let text = text.trim().trim_start_matches('+');
    // An event cannot end before it starts.
    if text.starts_with('-') {
        return Some(0);
    }
    let (mut total, mut digits, mut any) = (0i64, String::new(), false);
    for letter in text.strip_prefix('P')?.chars() {
        let unit = match letter {
            '0'..='9' if digits.len() < 9 => {
                digits.push(letter);
                continue;
            }
            'T' if digits.is_empty() => continue,
            'W' => 7 * DAY,
            'D' => DAY,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total += digits.parse::<i64>().ok()? * unit;
        digits.clear();
        any = true;
    }
    (any && digits.is_empty()).then_some(total)
}

/// Turns a local time into seconds since 1970, given how far local time is ahead of UTC.
/// A time that happens twice means the first one. A time skipped by the clocks moves forward.
pub fn to_utc(wall: i64, offset_at: impl Fn(i64) -> i32) -> i64 {
    let before = i64::from(offset_at(wall - DAY));
    let after = i64::from(offset_at(wall + DAY));
    let fits = |offset: i64| i64::from(offset_at(wall - offset)) == offset;
    if !fits(before) && fits(after) { wall - after } else { wall - before }
}

/// What the wall clock shows at a moment.
pub fn to_wall(utc: i64, offset_at: impl Fn(i64) -> i32) -> Wall {
    Wall::from_seconds(utc + i64::from(offset_at(utc)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps() {
        assert_eq!(Stamp::parse("19700102", None), Some(Stamp::Day(1)));
        assert_eq!(Stamp::parse("19700101T000010Z", Some("X")), Some(Stamp::Utc(10)));
        assert_eq!(Stamp::parse("19700101T000010", Some("X")), Some(Stamp::Zoned(10, "X".into())));
        assert_eq!(Stamp::parse("19700101T000010", None), Some(Stamp::Floating(10)));
        for bad in
            ["", "2027", "20270230", "20270101T", "20270101T250000", "20270101T000000+", "2027\u{e9}101"]
        {
            assert_eq!(Stamp::parse(bad, None), None, "{bad}");
        }
    }

    #[test]
    fn durations() {
        assert_eq!(duration("PT1H30M"), Some(5400));
        assert_eq!(duration("P1W"), Some(7 * DAY));
        assert_eq!(duration("-PT15M"), Some(0));
        assert_eq!(duration("P"), None);
        assert_eq!(duration("1H"), None);
    }

    #[test]
    fn clock_changes() {
        // One hour behind until 100,000, then level with UTC: the clocks jump forward.
        let forward = |utc: i64| if utc < 100_000 { -3600 } else { 0 };
        assert_eq!(to_utc(50_000, forward), 53_600);
        assert_eq!(to_utc(98_000, forward), 101_600);
        assert_eq!(to_utc(200_000, forward), 200_000);
        let back = |utc: i64| if utc < 100_000 { 0 } else { -3600 };
        assert_eq!(to_utc(98_000, back), 98_000);
        assert_eq!(to_utc(100_500, back), 104_100);
    }
}
