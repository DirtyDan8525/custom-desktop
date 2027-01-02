//! Just enough date handling for the weather services. Times are seconds since 1970, UTC.

pub const HOUR: i64 = 3600;
pub const DAY: i64 = 24 * HOUR;

/// A calendar date. Days are counted from 1 January 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    /// 0 is Sunday.
    pub weekday: u32,
}

impl Date {
    /// The usual "civil from days" arithmetic, with years starting in March.
    pub fn from_days(days: i64) -> Self {
        let shifted = days + 719_468;
        let era = shifted.div_euclid(146_097);
        let of_era = shifted.rem_euclid(146_097);
        let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month = (5 * of_year + 2) / 153;
        let day = (of_year - (153 * month + 2) / 5 + 1) as u32;
        let month = if month < 10 { month + 3 } else { month - 9 } as u32;
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Self { year, month, day, weekday: (days + 4).rem_euclid(7) as u32 }
    }
}

fn days_from(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + of_year - 719_468
}

/// The local calendar day a moment falls on.
pub fn local_day(time: i64, utc_offset: i32) -> i64 {
    (time + i64::from(utc_offset)).div_euclid(DAY)
}

/// Reads `2027-01-01T15:00:00-06:00`. Returns the moment and its UTC offset in seconds.
pub fn parse(text: &str) -> Option<(i64, i32)> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<u32>().ok().map(i64::from);
    let (month, day) = (number(5..7)?, number(8..10)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || text.get(10..11)? != "T" {
        return None;
    }
    let days = days_from(number(0..4)?, month, day);
    let local = days * DAY + number(11..13)? * HOUR + number(14..16)? * 60 + number(17..19)?;
    let zone = text.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = if zone == "Z" {
        0
    } else {
        let sign = match zone.get(0..1)? {
            "+" => 1,
            "-" => -1,
            _ => return None,
        };
        let part = |range: std::ops::Range<usize>| zone.get(range)?.parse::<u32>().ok().map(i64::from);
        sign * (part(1..3)? * HOUR + part(4..6)? * 60)
    };
    Some((local - offset, offset as i32))
}

/// Reads a span like `2027-01-01T15:00:00+00:00/P1DT6H`. Returns its start and end.
pub fn parse_span(text: &str) -> Option<(i64, i64)> {
    let (start, length) = text.split_once('/')?;
    let (start, _) = parse(start)?;
    let mut total = 0;
    let mut number = 0;
    for c in length.strip_prefix('P')?.chars() {
        let unit = match c {
            'T' => continue,
            '0'..='9' => {
                number = (number * 10 + i64::from(c.to_digit(10)?)).min(10_000);
                continue;
            }
            'D' => DAY,
            'H' => HOUR,
            'M' => 60,
            _ => return None,
        };
        total += number * unit;
        number = 0;
    }
    (total > 0).then_some((start, start + total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        for days in -800_000..800_000 {
            let date = Date::from_days(days);
            assert_eq!(days_from(date.year, date.month.into(), date.day.into()), days);
        }
        let new_year = Date::from_days(20_819);
        assert_eq!(new_year, Date { year: 2027, month: 1, day: 1, weekday: 5 });
    }

    #[test]
    fn reads_times() {
        assert_eq!(parse("2027-01-01T15:00:00-06:00"), Some((1_798_837_200, -21_600)));
        assert_eq!(parse("2027-01-01T21:00:00Z"), Some((1_798_837_200, 0)));
        assert_eq!(parse("2027-01-01T21:00:00.123+00:00"), Some((1_798_837_200, 0)));
        for bad in ["", "soon", "2027-13-01T00:00:00Z", "2027-01-01", "2027-01-01T21:00:00", "éééééééééééé"]
        {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_spans() {
        let (start, end) = parse_span("2027-01-01T15:00:00+00:00/P7DT10H").unwrap();
        assert_eq!(end - start, 7 * DAY + 10 * HOUR);
        assert_eq!(parse_span("2027-01-01T15:00:00+00:00/PT0H"), None);
        assert_eq!(parse_span("2027-01-01T15:00:00+00:00"), None);
    }
}
