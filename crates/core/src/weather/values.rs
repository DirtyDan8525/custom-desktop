//! Turns the weather into the named values that weather widgets show. See docs/widgets.md.

use super::time::local_day;
use super::types::{Day, Report, Units};
use crate::calendar::WEEKDAYS;
use crate::widget::Value;

/// Everything under `weather`. `place` is the name that the person picked. Without one, the nearest
/// town is used if it is known. Cheap enough to call every minute.
pub fn values(report: &Report, place: Option<&str>, units: Units, now: i64) -> Value {
    let report = report.at(now);
    let today = local_day(now, report.utc_offset);
    let degrees = |celsius: Option<f64>| number(celsius.map(|celsius| units.temperature(celsius)));

    let all = || report.days.iter().flat_map(|day| [day.low, day.high]).flatten();
    let coldest = all().fold(f64::INFINITY, f64::min);
    let warmest = all().fold(f64::NEG_INFINITY, f64::max);
    let place_at = |celsius: Option<f64>| {
        number(celsius.filter(|_| warmest > coldest).map(|celsius| (celsius - coldest) / (warmest - coldest)))
    };
    let days = report.days.iter().map(|day| {
        Value::map([
            ("name", day_name(day, today).into()),
            ("icon", day.condition.icon(true).into()),
            ("high", degrees(day.high)),
            ("low", degrees(day.low)),
            ("low_at", place_at(day.low)),
            ("high_at", place_at(day.high)),
        ])
    });

    let current = &report.current;
    let first = report.days.first().filter(|day| day.day == today);
    let place = place.or(report.town.as_deref());
    Value::map([
        ("temp", degrees(Some(current.temp))),
        ("high", degrees(first.and_then(|day| day.high))),
        ("low", degrees(first.and_then(|day| day.low))),
        ("condition", current.condition.name().into()),
        ("icon", current.condition.icon(current.is_day).into()),
        ("place", place.map_or(Value::Nothing, Value::from)),
        ("days", Value::List(days.collect())),
    ])
}

fn number(number: Option<f64>) -> Value {
    number.map_or(Value::Nothing, Value::Number)
}

/// "Today", and then "Sat", "Sun" and so on.
fn day_name(day: &Day, today: i64) -> &'static str {
    if day.day == today {
        return "Today";
    }
    // Ours start the week on Sunday, and the calendar's on Monday.
    &WEEKDAYS[(day.date().weekday as usize + 6) % 7][..3]
}

#[cfg(test)]
mod tests {
    use super::super::types::{Condition, Current, Source};
    use super::*;
    use crate::widget::ICONS;

    /// Friday 1 January 2027, 15:00 local time.
    const NOW: i64 = 1_798_837_200;

    fn report() -> Report {
        let day = |day, high, low| Day {
            day,
            high,
            low,
            precipitation_chance: None,
            condition: Condition::Snow,
            sunrise: None,
            sunset: None,
        };
        Report {
            current: Current {
                time: NOW,
                temp: 0.0,
                feels_like: -4.0,
                humidity: None,
                wind: None,
                precipitation: None,
                condition: Condition::PartlyCloudy,
                is_day: false,
                station: None,
            },
            hours: vec![],
            days: vec![
                day(20_818, Some(30.0), Some(-30.0)),
                day(20_819, Some(5.0), Some(-5.0)),
                day(20_820, Some(10.0), None),
                day(20_821, Some(0.0), Some(-10.0)),
            ],
            utc_offset: -21_600,
            fetched_at: NOW,
            sources: vec![Source::OpenMeteo],
            town: Some("Duluth".into()),
        }
    }

    #[test]
    fn has_the_documented_names() {
        let value = values(&report(), Some("Grand Marais"), Units::Fahrenheit, NOW);
        let Value::Map(entries) = &value else { panic!() };
        let names: Vec<_> = entries.keys().map(String::as_str).collect();
        assert_eq!(names, ["condition", "days", "high", "icon", "low", "place", "temp"]);
        let Some(Value::Map(day)) = value.at("days.0").map(|day| day.into_owned()) else { panic!() };
        let names: Vec<_> = day.keys().map(String::as_str).collect();
        assert_eq!(names, ["high", "high_at", "icon", "low", "low_at", "name"]);

        let text = |path: &str| match value.at(path).as_deref() {
            Some(Value::Text(text)) => text.clone(),
            other => panic!("{path}: {other:?}"),
        };
        let number = |path: &str| value.at(path).and_then(|value| value.number());
        assert_eq!((number("temp"), number("high"), number("low")), (Some(32.0), Some(41.0), Some(23.0)));
        assert_eq!((text("condition"), text("icon")), ("Partly cloudy".into(), "partly-cloudy-night".into()));
        assert_eq!(text("place"), "Grand Marais");
        // Yesterday is gone, and does not count for the coldest and warmest.
        assert_eq!([text("days.0.name"), text("days.1.name"), text("days.2.name")], ["Today", "Sat", "Sun"]);
        assert_eq!((number("days.0.low_at"), number("days.0.high_at")), (Some(0.25), Some(0.75)));
        assert_eq!((number("days.1.low"), number("days.1.low_at")), (None, None));
        assert_eq!((number("days.1.high_at"), number("days.2.low_at")), (Some(1.0), Some(0.0)));
    }

    #[test]
    fn without_a_chosen_name_the_nearest_town_is_used() {
        let mut report = report();
        let place =
            |report: &Report| values(report, None, Units::Celsius, NOW).at("place").unwrap().into_owned();
        assert_eq!(place(&report), "Duluth".into());
        report.town = None;
        assert_eq!(place(&report), Value::Nothing);
    }

    #[test]
    fn every_icon_exists() {
        use Condition::*;
        for condition in [
            Clear,
            MostlyClear,
            PartlyCloudy,
            Cloudy,
            Haze,
            Fog,
            Drizzle,
            Rain,
            Snow,
            Sleet,
            FreezingRain,
            HeavyRain,
            HeavySnow,
            Thunderstorm,
        ] {
            assert!(ICONS.contains(&condition.icon(true)) && ICONS.contains(&condition.icon(false)));
        }
    }
}
