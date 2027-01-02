//! Makes one report out of what the two services said.

use super::time::{HOUR, local_day};
use super::types::{Day, Hour, Report};

/// A source that has been silent this much longer than the other one is left out.
const LAG_LIMIT: i64 = 3 * HOUR;

/// The Weather Service leads, and Open-Meteo fills the gaps.
///
/// Each source's last answer is kept, so a hiccup in one does not make the numbers jump.
pub fn merge(service: Option<&Report>, open_meteo: Option<&Report>, now: i64) -> Option<Report> {
    let (lead, other) = match (service, open_meteo) {
        (Some(a), Some(b)) if a.fetched_at + LAG_LIMIT < b.fetched_at => (b, None),
        (Some(a), Some(b)) if b.fetched_at + LAG_LIMIT < a.fetched_at => (a, None),
        (Some(a), b) => (a, b),
        (None, b) => (b?, None),
    };
    let mut report = lead.moved_to(now);
    if let Some(other) = other.map(|other| other.moved_to(now)) {
        // A real reading is best. Otherwise Open-Meteo is newer: it is updated every 15 minutes.
        if report.current.station.is_none() {
            report.current = other.current;
        }
        // Unlike the other one's, this is always the offset of today.
        report.utc_offset = other.utc_offset;
        report.fetched_at = report.fetched_at.max(other.fetched_at);
        report.sources.extend(other.sources);
        merge_hours(&mut report.hours, other.hours);
        merge_days(&mut report.days, other.days);
    }
    // It looks wrong when it is already warmer than today's high.
    let today = local_day(now, report.utc_offset);
    if let Some(day) = report.days.first_mut().filter(|day| day.day == today)
        && let Some(high) = &mut day.high
    {
        *high = high.max(report.current.temp);
    }
    Some(report)
}

fn merge_hours(into: &mut Vec<Hour>, from: Vec<Hour>) {
    for hour in from {
        match into.iter_mut().find(|known| known.time == hour.time) {
            Some(known) => {
                known.humidity = known.humidity.or(hour.humidity);
                known.wind = known.wind.or(hour.wind);
                known.precipitation_chance = known.precipitation_chance.or(hour.precipitation_chance);
                known.precipitation = known.precipitation.or(hour.precipitation);
            }
            None => into.push(hour),
        }
    }
    into.sort_by_key(|hour| hour.time);
}

fn merge_days(into: &mut Vec<Day>, from: Vec<Day>) {
    for day in from {
        match into.iter_mut().find(|known| known.day == day.day) {
            Some(known) => {
                known.high = known.high.or(day.high);
                known.low = known.low.or(day.low);
                known.precipitation_chance = known.precipitation_chance.or(day.precipitation_chance);
                known.sunrise = known.sunrise.or(day.sunrise);
                known.sunset = known.sunset.or(day.sunset);
            }
            None => into.push(day),
        }
    }
    into.sort_by_key(|day| day.day);
}

#[cfg(test)]
mod tests {
    use super::super::types::{Condition, Current, Source};
    use super::*;

    const NOW: i64 = 10 * HOUR;

    fn hour(time: i64, temp: f64) -> Hour {
        Hour {
            time,
            temp,
            feels_like: temp,
            humidity: None,
            wind: None,
            precipitation_chance: None,
            precipitation: None,
            condition: Condition::Clear,
            is_day: true,
        }
    }

    fn report(source: Source, temp: f64, days: i64) -> Report {
        let day = |day| Day {
            day,
            high: Some(temp),
            low: Some(temp),
            precipitation_chance: None,
            condition: Condition::Clear,
            sunrise: None,
            sunset: None,
        };
        Report {
            current: hour(NOW, temp).as_current(),
            hours: (10..14).map(|i| hour(i * HOUR, temp)).collect(),
            days: (0..days).map(day).collect(),
            utc_offset: 0,
            fetched_at: NOW,
            sources: vec![source],
            town: None,
        }
    }

    fn both() -> (Report, Report) {
        (report(Source::WeatherService, 1.0, 7), report(Source::OpenMeteo, 2.0, 10))
    }

    #[test]
    fn the_service_leads_and_gaps_are_filled() {
        let (mut service, mut open) = both();
        service.current.station = Some("KDLH".into());
        service.days[0].high = None;
        open.hours[0].precipitation_chance = Some(40.0);
        let merged = merge(Some(&service), Some(&open), NOW).unwrap();
        assert_eq!(merged.current.temp, 1.0);
        assert_eq!((merged.hours[0].temp, merged.hours[0].precipitation_chance), (1.0, Some(40.0)));
        assert_eq!((merged.days.len(), merged.days[6].high, merged.days[9].high), (10, Some(1.0), Some(2.0)));
        assert_eq!(merged.days[0].high, Some(2.0));
        assert_eq!(merged.credits().len(), 2);
    }

    #[test]
    fn without_a_reading_the_newest_estimate_counts() {
        let (service, open) = both();
        let merged = merge(Some(&service), Some(&open), NOW).unwrap();
        assert_eq!(merged.current.temp, 2.0);
        assert_eq!(merged.days[0].high, Some(2.0));
    }

    #[test]
    fn one_source_is_enough() {
        let (service, open) = both();
        assert_eq!(merge(Some(&service), None, NOW).unwrap().sources, [Source::WeatherService]);
        assert_eq!(merge(None, Some(&open), NOW).unwrap().sources, [Source::OpenMeteo]);
        assert_eq!(merge(None, None, NOW), None);
    }

    #[test]
    fn a_source_that_went_quiet_is_dropped_later() {
        let (mut service, mut open) = both();
        service.current = Current { station: Some("KDLH".into()), ..service.current };
        service.fetched_at = NOW - 2 * HOUR;
        assert_eq!(merge(Some(&service), Some(&open), NOW).unwrap().sources.len(), 2);
        service.fetched_at = NOW - 4 * HOUR;
        assert_eq!(merge(Some(&service), Some(&open), NOW).unwrap().sources, [Source::OpenMeteo]);
        open.fetched_at = NOW - 8 * HOUR;
        assert_eq!(merge(Some(&service), Some(&open), NOW).unwrap().sources, [Source::WeatherService]);
    }
}
