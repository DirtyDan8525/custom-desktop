//! Open-Meteo, which covers the whole world. One request brings everything.

use serde::Deserialize;

use super::json::read;
use super::location::Coords;
use super::time::{DAY, local_day};
use super::types::{Condition, Current, Day, Hour, Report, Source, Wind};
use crate::fetch::{Fetch, FetchError};

const CURRENT: &str = "temperature_2m,apparent_temperature,relative_humidity_2m,precipitation,weather_code,\
    is_day,wind_speed_10m,wind_gusts_10m,wind_direction_10m";
const HOURLY: &str = "temperature_2m,apparent_temperature,relative_humidity_2m,precipitation,weather_code,\
    is_day,wind_speed_10m,wind_gusts_10m,wind_direction_10m,precipitation_probability";
const DAILY: &str =
    "temperature_2m_max,temperature_2m_min,precipitation_probability_max,weather_code,sunrise,sunset";

fn url(at: Coords) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current={CURRENT}\
         &hourly={HOURLY}&daily={DAILY}&timezone=auto&timeformat=unixtime&forecast_days=10&forecast_hours=73",
        at.lat(),
        at.lon()
    )
}

pub fn fetch(fetch: &dyn Fetch, at: Coords, now: i64) -> Result<Report, FetchError> {
    parse(&fetch.get(&url(at))?, now)
}

#[derive(Deserialize)]
struct Answer {
    utc_offset_seconds: i32,
    current: Now,
    hourly: Hourly,
    daily: Daily,
}

#[derive(Deserialize)]
struct Now {
    time: i64,
    /// How many seconds `precipitation` is the sum of.
    interval: Option<f64>,
    temperature_2m: f64,
    apparent_temperature: Option<f64>,
    relative_humidity_2m: Option<f64>,
    precipitation: Option<f64>,
    weather_code: u32,
    is_day: u8,
    wind_speed_10m: Option<f64>,
    wind_gusts_10m: Option<f64>,
    wind_direction_10m: Option<f64>,
}

type Column = Vec<Option<f64>>;

#[derive(Deserialize)]
struct Hourly {
    time: Vec<i64>,
    temperature_2m: Column,
    apparent_temperature: Column,
    relative_humidity_2m: Column,
    precipitation: Column,
    precipitation_probability: Column,
    weather_code: Column,
    is_day: Column,
    wind_speed_10m: Column,
    wind_gusts_10m: Column,
    wind_direction_10m: Column,
}

#[derive(Deserialize)]
struct Daily {
    time: Vec<i64>,
    temperature_2m_max: Column,
    temperature_2m_min: Column,
    precipitation_probability_max: Column,
    weather_code: Column,
    sunrise: Vec<Option<i64>>,
    sunset: Vec<Option<i64>>,
}

/// The codes are from the World Meteorological Organization, as listed in Open-Meteo's docs.
fn condition(code: u32) -> Condition {
    match code {
        0 => Condition::Clear,
        1 => Condition::MostlyClear,
        2 => Condition::PartlyCloudy,
        45 | 48 => Condition::Fog,
        51..=55 => Condition::Drizzle,
        56 | 57 | 66 | 67 => Condition::FreezingRain,
        61..=64 | 80 | 81 => Condition::Rain,
        65 | 82 => Condition::HeavyRain,
        71..=74 | 77 | 85 => Condition::Snow,
        75 | 86 => Condition::HeavySnow,
        95..=99 => Condition::Thunderstorm,
        _ => Condition::Cloudy,
    }
}

fn wind(speed: Option<f64>, gust: Option<f64>, from: Option<f64>) -> Option<Wind> {
    speed.map(|speed| Wind { speed, gust, from })
}

fn parse(body: &[u8], now: i64) -> Result<Report, FetchError> {
    let answer: Answer = read(body)?;
    let offset = answer.utc_offset_seconds;
    let at = |column: &Column, i: usize| column.get(i).copied().flatten();

    let table = &answer.hourly;
    let hour = |(i, &time): (usize, &i64)| {
        let temp = at(&table.temperature_2m, i)?;
        Some(Hour {
            time,
            temp,
            feels_like: at(&table.apparent_temperature, i).unwrap_or(temp),
            humidity: at(&table.relative_humidity_2m, i),
            wind: wind(
                at(&table.wind_speed_10m, i),
                at(&table.wind_gusts_10m, i),
                at(&table.wind_direction_10m, i),
            ),
            // These two are about the hour before the one they are listed under.
            precipitation_chance: at(&table.precipitation_probability, i + 1),
            precipitation: at(&table.precipitation, i + 1),
            condition: condition(at(&table.weather_code, i)? as u32),
            is_day: at(&table.is_day, i) == Some(1.0),
        })
    };
    let hours = table.time.iter().enumerate().filter_map(hour).collect();

    let table = &answer.daily;
    let day = |(i, &midnight): (usize, &i64)| {
        // Without a sunrise, as in winter in the far north, both are given as midnight.
        let sun = |column: &[Option<i64>]| column.get(i).copied().flatten();
        let light = sun(&table.sunrise).zip(sun(&table.sunset));
        let light = light.filter(|(rise, set)| (1..DAY).contains(&(set - rise)));
        Some(Day {
            // Aim for noon, so a clock change cannot push midnight into the day before.
            day: local_day(midnight + 12 * 3600, offset),
            high: at(&table.temperature_2m_max, i),
            low: at(&table.temperature_2m_min, i),
            precipitation_chance: at(&table.precipitation_probability_max, i),
            condition: condition(at(&table.weather_code, i)? as u32),
            sunrise: light.map(|(rise, _)| rise),
            sunset: light.map(|(_, set)| set),
        })
    };
    let days = table.time.iter().enumerate().filter_map(day).collect();

    let current = answer.current;
    let per_hour = 3600.0 / current.interval.filter(|seconds| *seconds > 0.0).unwrap_or(3600.0);
    Ok(Report {
        current: Current {
            time: current.time,
            temp: current.temperature_2m,
            feels_like: current.apparent_temperature.unwrap_or(current.temperature_2m),
            humidity: current.relative_humidity_2m,
            wind: wind(current.wind_speed_10m, current.wind_gusts_10m, current.wind_direction_10m),
            precipitation: current.precipitation.map(|amount| amount * per_hour),
            condition: condition(current.weather_code),
            is_day: current.is_day == 1,
            station: None,
        },
        hours,
        days,
        utc_offset: offset,
        fetched_at: now,
        sources: vec![Source::OpenMeteo],
        town: None,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const FIXTURE: &str = include_str!("fixtures/open_meteo.json");

    #[test]
    fn reads_an_answer() {
        let report = parse(FIXTURE.as_bytes(), 1_798_840_000).unwrap();
        let now = &report.current;
        assert_eq!((now.temp, now.feels_like, now.condition), (-1.1, -5.9, Condition::Cloudy));
        assert_eq!(now.precipitation, Some(0.4));
        assert!(now.is_day && now.station.is_none());
        assert_eq!(report.utc_offset, -21_600);

        // The chance listed under 22:00 belongs to the hour that starts at 21:00.
        assert_eq!(report.hours[0].precipitation_chance, Some(10.0));
        assert_eq!(report.hours[1].precipitation_chance, Some(20.0));
        assert_eq!(report.hours[5].precipitation_chance, None);

        let first = &report.days[0];
        assert_eq!((first.high, first.low), (Some(-0.5), Some(-3.0)));
        assert_eq!((first.date().month, first.date().day, first.date().weekday), (1, 1, 5));
        assert_eq!(first.sunrise, Some(1_798_811_596));
        assert_eq!(report.days[2].sunrise, None);
    }

    #[test]
    fn a_missing_value_only_drops_its_own_hour() {
        let text = FIXTURE.replace("[-1.0,-1.2,", "[-1.0,null,");
        assert_eq!(parse(text.as_bytes(), 0).unwrap().hours.len(), 5);
    }

    #[test]
    fn nonsense_is_an_error() {
        let refused = br#"{"error":true,"reason":"Latitude must be in range"}"#;
        assert!(matches!(parse(refused, 0), Err(FetchError::Bad(_))));
        assert!(matches!(parse(b"<html>", 0), Err(FetchError::Bad(_))));
    }

    #[test]
    fn asks_for_the_rounded_spot() {
        let url = url(Coords::new(46.786_72, -92.100_49).unwrap());
        assert!(url.contains("latitude=46.79&longitude=-92.1&"), "{url}");
        assert!(!url.contains(' '));
    }
}
