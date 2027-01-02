//! The US National Weather Service.
//!
//! First a lookup tells which forecast square and stations belong to a place. It hardly ever
//! changes, so it is kept for a day. After that a refresh is two requests: the raw forecast of the
//! square, which has both the hours and the days, unrounded, and the latest station reading.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::json::read;
use super::location::Coords;
use super::sun::{self, Sun};
use super::time::{DAY, HOUR, local_day, parse, parse_span};
use super::types::{Condition, Current, Day, Hour, KEEP_DAYS, READING_LIMIT, Report, Source, Wind};
use crate::fetch::{Fetch, FetchError};

const API: &str = "https://api.weather.gov";
const LOOKUP_LIMIT: i64 = DAY;
/// Rather the forecast for the exact place than a reading from far away or from up a hill.
const STATION_KM: f64 = 25.0;
const STATION_CLIMB: f64 = 150.0;
const STATION_TRIES: usize = 3;
/// The square's forecast is updated several times a day. Much older means something is stuck.
const FORECAST_LIMIT: i64 = DAY;
/// Below this chance an hour shows its clouds instead of rain.
const WET_CHANCE: f64 = 30.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lookup {
    checked_at: i64,
    /// `None` means the service does not cover this place.
    square: Option<Square>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Square {
    url: String,
    utc_offset: i32,
    town: Option<String>,
    /// Nearest first
    stations: Vec<Station>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Station {
    id: String,
    name: String,
    km: f64,
    /// Height above sea level in meters
    height: Option<f64>,
}

/// A rough box around the US states and territories. Places outside are never sent there.
fn may_cover(at: Coords) -> bool {
    let americas = (17.0..=72.0).contains(&at.lat()) && (-180.0..=-64.0).contains(&at.lon());
    let aleutians = (50.0..=55.0).contains(&at.lat()) && at.lon() >= 172.0;
    let pacific = (13.0..=21.0).contains(&at.lat()) && (144.0..=146.5).contains(&at.lon());
    let samoa = (-15.0..=-10.0).contains(&at.lat()) && (-172.0..=-168.0).contains(&at.lon());
    americas || aleutians || pacific || samoa
}

/// `Ok(None)` means the service does not cover this place, which is not a problem.
pub fn fetch(
    fetch: &dyn Fetch,
    at: Coords,
    lookup: &mut Option<Lookup>,
    now: i64,
) -> Result<Option<Report>, FetchError> {
    if !may_cover(at) {
        return Ok(None);
    }
    let fresh = |known: &&Lookup| (0..LOOKUP_LIMIT).contains(&(now - known.checked_at));
    if lookup.as_ref().filter(fresh).is_none() {
        match look_up(fetch, at) {
            Ok(square) => *lookup = Some(Lookup { checked_at: now, square }),
            // An old answer is still better than none.
            Err(error) if lookup.is_none() => return Err(error),
            Err(_) => {}
        }
    }
    let Some(square) = lookup.as_ref().and_then(|known| known.square.as_ref()) else { return Ok(None) };

    let body = match fetch.get(&square.url) {
        Ok(body) => body,
        Err(error) => {
            // Offices sometimes renumber their squares.
            if matches!(error, FetchError::Status { code: 404, .. }) {
                *lookup = None;
            }
            return Err(error);
        }
    };
    let (mut report, height) = forecast(&body, square, at, now)?;
    if let Some(reading) = nearby_reading(fetch, &square.stations, height, now) {
        reading.apply(&mut report.current);
    }
    Ok(Some(report))
}

#[derive(Deserialize)]
struct Feature<T> {
    properties: T,
}

#[derive(Default, Deserialize)]
struct Quantity {
    #[serde(rename = "unitCode")]
    unit: Option<String>,
    value: Option<f64>,
    /// X is failed, Q is doubtful, B is on a list of bad sensors.
    #[serde(rename = "qualityControl")]
    quality: Option<String>,
}

impl Quantity {
    fn get(&self) -> Option<f64> {
        if matches!(self.quality.as_deref(), Some("X" | "Q" | "B")) {
            return None;
        }
        to_metric(self.value?, self.unit.as_deref()?)
    }
}

/// An unknown unit means no value, so a change on their side cannot show a wrong number.
fn to_metric(value: f64, unit: &str) -> Option<f64> {
    Some(match unit.rsplit(':').next()? {
        "degC" | "percent" | "km_h-1" | "mm" | "m" | "degree_(angle)" => value,
        "degF" => (value - 32.0) / 1.8,
        "m_s-1" => value * 3.6,
        _ => return None,
    })
}

fn look_up(fetch: &dyn Fetch, at: Coords) -> Result<Option<Square>, FetchError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Point {
        grid_id: Option<String>,
        grid_x: Option<i32>,
        grid_y: Option<i32>,
        relative_location: Option<Feature<Town>>,
        astronomical_data: Option<Sky>,
    }
    #[derive(Deserialize)]
    struct Town {
        city: Option<String>,
    }
    #[derive(Deserialize)]
    struct Sky {
        transit: Option<String>,
    }

    let body = match fetch.get(&format!("{API}/points/{},{}", at.lat(), at.lon())) {
        Err(FetchError::Status { code: 404, .. }) => return Ok(None),
        other => other?,
    };
    let point: Point = read::<Feature<Point>>(&body)?.properties;
    let (Some(id), Some(x), Some(y)) = (point.grid_id, point.grid_x, point.grid_y) else { return Ok(None) };
    if !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(FetchError::Bad("unexpected forecast square".into()));
    }
    let url = format!("{API}/gridpoints/{id}/{x},{y}");
    // The place's local time is only given as part of the times of its sun.
    let noon = point.astronomical_data.and_then(|sky| sky.transit).and_then(|text| parse(&text));
    let by_longitude = (at.lon() / 15.0).round() as i32 * HOUR as i32;
    Ok(Some(Square {
        // Without stations there is still a forecast.
        stations: fetch
            .get(&format!("{url}/stations?limit=10"))
            .and_then(|b| stations(&b, at))
            .unwrap_or_default(),
        url,
        utc_offset: noon.map_or(by_longitude, |(_, offset)| offset),
        town: point.relative_location.and_then(|town| town.properties.city),
    }))
}

fn stations(body: &[u8], at: Coords) -> Result<Vec<Station>, FetchError> {
    #[derive(Deserialize)]
    struct List {
        features: Vec<Item>,
    }
    #[derive(Deserialize)]
    struct Item {
        geometry: Geometry,
        properties: Properties,
    }
    #[derive(Deserialize)]
    struct Geometry {
        coordinates: [f64; 2],
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Properties {
        station_identifier: String,
        name: String,
        #[serde(default)]
        elevation: Quantity,
    }

    let list: List = read(body)?;
    let station = |item: Item| {
        let [lon, lat] = item.geometry.coordinates;
        let id = item.properties.station_identifier;
        let sane = id.bytes().all(|byte| byte.is_ascii_alphanumeric());
        Some(Station {
            km: at.km_to(Coords::new(lat, lon)?),
            name: item.properties.name,
            height: item.properties.elevation.get(),
            id: sane.then_some(id)?,
        })
    };
    let mut found: Vec<_> = list.features.into_iter().filter_map(station).collect();
    found.retain(|station| station.km <= STATION_KM);
    found.sort_by(|a, b| a.km.total_cmp(&b.km));
    Ok(found)
}

/// What a station measured. Anything it left out is filled from the forecast.
struct Reading {
    time: i64,
    station: String,
    temp: f64,
    feels_like: Option<f64>,
    humidity: Option<f64>,
    wind: Option<Wind>,
    precipitation: Option<f64>,
    condition: Option<Condition>,
}

impl Reading {
    fn apply(self, current: &mut Current) {
        current.time = self.time;
        current.station = Some(self.station);
        current.temp = self.temp;
        // The station only gives a wind chill or heat index when it differs.
        current.feels_like = self.feels_like.unwrap_or(self.temp);
        current.humidity = self.humidity.or(current.humidity);
        current.wind = self.wind.or(current.wind);
        current.precipitation = self.precipitation.or(current.precipitation);
        current.condition = self.condition.unwrap_or(current.condition);
    }
}

fn nearby_reading(fetch: &dyn Fetch, stations: &[Station], height: Option<f64>, now: i64) -> Option<Reading> {
    let level = |station: &&Station| match (station.height, height) {
        (Some(station), Some(place)) => (station - place).abs() <= STATION_CLIMB,
        _ => true,
    };
    for station in stations.iter().filter(level).take(STATION_TRIES) {
        let body = match fetch.get(&format!("{API}/stations/{}/observations/latest", station.id)) {
            Ok(body) => body,
            // Nobody else will answer either.
            Err(FetchError::Offline(_)) => return None,
            Err(_) => continue,
        };
        if let Some(reading) = reading(&body, &station.name, now) {
            return Some(reading);
        }
    }
    None
}

#[derive(Deserialize)]
struct Phenomenon {
    intensity: Option<String>,
    weather: Option<String>,
    modifier: Option<String>,
}

fn reading(body: &[u8], station: &str, now: i64) -> Option<Reading> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Observation {
        timestamp: String,
        temperature: Quantity,
        #[serde(default)]
        wind_chill: Quantity,
        #[serde(default)]
        heat_index: Quantity,
        #[serde(default)]
        relative_humidity: Quantity,
        #[serde(default)]
        wind_speed: Quantity,
        #[serde(default)]
        wind_gust: Quantity,
        #[serde(default)]
        wind_direction: Quantity,
        #[serde(default)]
        precipitation_last_hour: Quantity,
        present_weather: Option<Vec<Phenomenon>>,
        cloud_layers: Option<Vec<Layer>>,
    }
    #[derive(Deserialize)]
    struct Layer {
        amount: Option<String>,
    }

    let seen = read::<Feature<Observation>>(body).ok()?.properties;
    let (time, _) = parse(&seen.timestamp)?;
    if !(-600..=READING_LIMIT).contains(&(now - time)) {
        return None;
    }
    let falling = seen.present_weather.iter().flatten().filter_map(|item| {
        let modifier = item.modifier.as_deref().unwrap_or_default();
        named(&format!("{modifier}_{}", item.weather.as_deref()?), item.intensity.as_deref())
    });
    let clouds = seen.cloud_layers.iter().flatten().filter_map(|layer| {
        Some(match layer.amount.as_deref()? {
            "SKC" | "CLR" => Condition::Clear,
            "FEW" => Condition::MostlyClear,
            "SCT" => Condition::PartlyCloudy,
            "BKN" | "OVC" | "VV" => Condition::Cloudy,
            _ => return None,
        })
    });
    Some(Reading {
        time,
        station: station.into(),
        temp: seen.temperature.get()?,
        feels_like: seen.wind_chill.get().or(seen.heat_index.get()),
        humidity: seen.relative_humidity.get(),
        wind: seen.wind_speed.get().map(|speed| Wind {
            speed,
            gust: seen.wind_gust.get(),
            from: seen.wind_direction.get(),
        }),
        precipitation: seen.precipitation_last_hour.get(),
        condition: falling.max().or(clouds.max()),
    })
}

/// Their forecast and stations use slightly different words, like `rain_showers` and `rain`.
fn named(weather: &str, intensity: Option<&str>) -> Option<Condition> {
    let has = |word| weather.contains(word);
    let heavy = intensity == Some("heavy");
    Some(if has("thunderstorm") {
        Condition::Thunderstorm
    } else if has("freezing") && (has("rain") || has("drizzle")) {
        Condition::FreezingRain
    } else if has("sleet") || has("ice_pellets") || has("hail") {
        Condition::Sleet
    } else if has("snow") {
        if heavy { Condition::HeavySnow } else { Condition::Snow }
    } else if has("rain") {
        if heavy { Condition::HeavyRain } else { Condition::Rain }
    } else if has("drizzle") {
        Condition::Drizzle
    } else if has("fog_mist") {
        // Reported for any light mist, when the sky says more.
        return None;
    } else if has("fog") {
        Condition::Fog
    } else if has("smoke") || has("haze") || has("dust") || has("sand") || has("ash") {
        Condition::Haze
    } else {
        return None;
    })
}

/// The service's own steps, from "clear" under 1/8 to "cloudy" over 7/8.
fn clouds(cover: f64) -> Condition {
    match cover {
        ..12.5 => Condition::Clear,
        ..37.5 => Condition::MostlyClear,
        ..62.5 => Condition::PartlyCloudy,
        _ => Condition::Cloudy,
    }
}

#[derive(Default, Deserialize)]
struct Series {
    uom: Option<String>,
    #[serde(default)]
    values: Vec<Step<Option<f64>>>,
}

#[derive(Deserialize)]
struct Step<T> {
    #[serde(rename = "validTime")]
    span: String,
    value: T,
}

impl Series {
    fn spans(&self) -> impl Iterator<Item = (i64, i64, f64)> {
        self.values.iter().filter_map(|step| {
            let (start, end) = parse_span(&step.span)?;
            Some((start, end, to_metric(step.value?, self.uom.as_deref()?)?))
        })
    }

    /// Equal values in a row come as one long span. This spreads them out again.
    fn by_hour(&self) -> HashMap<i64, f64> {
        spread(self.spans())
    }

    /// The same for amounts, which are a total for their whole span.
    fn shared_by_hour(&self) -> HashMap<i64, f64> {
        let share = |(start, end, total)| (start, end, total * HOUR as f64 / (end - start) as f64);
        spread(self.spans().map(share))
    }
}

fn spread<T: Clone>(spans: impl Iterator<Item = (i64, i64, T)>) -> HashMap<i64, T> {
    let mut hours = HashMap::new();
    for (start, end, value) in spans {
        let mut time = start.div_euclid(HOUR) * HOUR;
        // A forecast is about a week. This only stops a broken answer from filling the memory.
        let end = end.min(start + 20 * DAY);
        while time < end {
            hours.insert(time, value.clone());
            time += HOUR;
        }
    }
    hours
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct Grid {
    update_time: String,
    elevation: Quantity,
    temperature: Series,
    apparent_temperature: Series,
    max_temperature: Series,
    min_temperature: Series,
    relative_humidity: Series,
    sky_cover: Series,
    wind_speed: Series,
    wind_gust: Series,
    wind_direction: Series,
    probability_of_precipitation: Series,
    quantitative_precipitation: Series,
    weather: WeatherSeries,
}

#[derive(Default, Deserialize)]
struct WeatherSeries {
    #[serde(default)]
    values: Vec<Step<Vec<Phenomenon>>>,
}

/// Returns the forecast and how high up the place is.
fn forecast(body: &[u8], square: &Square, at: Coords, now: i64) -> Result<(Report, Option<f64>), FetchError> {
    let grid = read::<Feature<Grid>>(body)?.properties;
    let offset = square.utc_offset;
    if parse(&grid.update_time).is_none_or(|(updated, _)| now - updated > FORECAST_LIMIT) {
        return Err(FetchError::Bad("the forecast is out of date".into()));
    }

    let feels_like = grid.apparent_temperature.by_hour();
    let humidity = grid.relative_humidity.by_hour();
    let sky = grid.sky_cover.by_hour();
    let wind_speed = grid.wind_speed.by_hour();
    let wind_gust = grid.wind_gust.by_hour();
    let wind_direction = grid.wind_direction.by_hour();
    let chance = grid.probability_of_precipitation.by_hour();
    let amount = grid.quantitative_precipitation.shared_by_hour();
    let weather = spread(grid.weather.values.iter().filter_map(|step| {
        let (start, end) = parse_span(&step.span)?;
        let named = |item: &Phenomenon| named(item.weather.as_deref()?, item.intensity.as_deref());
        Some((start, end, step.value.iter().filter_map(named).max()?))
    }));

    let this_hour = now.div_euclid(HOUR) * HOUR;
    let hour = |(time, temp): (i64, f64)| {
        let chance = chance.get(&time).copied();
        let weather = weather
            .get(&time)
            .copied()
            .filter(|found| !found.is_wet() || chance.is_none_or(|chance| chance >= WET_CHANCE));
        Hour {
            time,
            temp,
            feels_like: feels_like.get(&time).copied().unwrap_or(temp),
            humidity: humidity.get(&time).copied(),
            wind: wind_speed.get(&time).map(|&speed| Wind {
                speed,
                gust: wind_gust.get(&time).copied(),
                from: wind_direction.get(&time).copied(),
            }),
            precipitation_chance: chance,
            precipitation: amount.get(&time).copied(),
            condition: weather
                .or(sky.get(&time).map(|&cover| clouds(cover)))
                .unwrap_or(Condition::PartlyCloudy),
            is_day: sun::is_up(time + HOUR / 2, offset, at),
        }
    };
    let mut hours: Vec<Hour> =
        grid.temperature.by_hour().into_iter().filter(|(time, _)| *time >= this_hour).map(hour).collect();
    hours.sort_by_key(|hour| hour.time);
    let Some(current) = hours.first().filter(|hour| hour.time == this_hour).map(Hour::as_current) else {
        return Err(FetchError::Bad("the forecast does not cover this hour".into()));
    };

    // A high is for the day it ends on. A low ends the next morning and belongs to the evening
    // before. The ends are used because the start of a running span is cut off.
    let highs: HashMap<_, _> = grid
        .max_temperature
        .spans()
        .map(|(_, end, high)| (local_day(end - 4 * HOUR, offset), high))
        .collect();
    let lows: HashMap<_, _> =
        grid.min_temperature.spans().map(|(_, end, low)| (local_day(end - HOUR, offset) - 1, low)).collect();
    let today = local_day(now, offset);
    let days = (today..today + KEEP_DAYS as i64).filter_map(|day| {
        let high = highs.get(&day).copied();
        // The last day is usually cut short. Leave that one to the other source.
        if high.is_none() && day != today {
            return None;
        }
        let hours: Vec<_> = hours.iter().filter(|hour| local_day(hour.time, offset) == day).collect();
        let (sunrise, sunset) = match sun::on(day, at) {
            Sun::Times { rise, set } => (Some(rise), Some(set)),
            _ => (None, None),
        };
        Some(Day {
            day,
            high,
            low: lows.get(&day).copied(),
            precipitation_chance: hours.iter().filter_map(|hour| hour.precipitation_chance).reduce(f64::max),
            condition: summary(&hours)?,
            sunrise,
            sunset,
        })
    });

    let report = Report {
        current,
        days: days.collect(),
        hours,
        utc_offset: offset,
        fetched_at: now,
        sources: vec![Source::WeatherService],
        town: square.town.clone(),
    };
    Ok((report, grid.elevation.get()))
}

/// One condition for a whole day: the worst wet one, or else the typical sky. Nights only count
/// when there is no daylight left.
fn summary(hours: &[&Hour]) -> Option<Condition> {
    let pick = |only_day: bool| {
        let mut found: Vec<_> =
            hours.iter().filter(|hour| hour.is_day || !only_day).map(|hour| hour.condition).collect();
        found.sort();
        found.last().copied().filter(|worst| worst.is_wet()).or(found.get(found.len() / 2).copied())
    };
    pick(true).or(pick(false))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const POINT: &str = include_str!("fixtures/nws_point.json");
    pub const STATIONS: &str = include_str!("fixtures/nws_stations.json");
    pub const GRID: &str = include_str!("fixtures/nws_grid.json");
    pub const READING: &str = include_str!("fixtures/nws_reading.json");
    /// 15:35 local time on 1 January 2027.
    pub const NOW: i64 = 1_798_839_300;

    struct Service {
        grid: Result<&'static str, FetchError>,
        reading: String,
        asked: std::sync::Mutex<Vec<String>>,
    }

    impl Service {
        fn new() -> Self {
            Self { grid: Ok(GRID), reading: READING.into(), asked: Default::default() }
        }

        fn asked(&self, part: &str) -> usize {
            self.asked.lock().unwrap().iter().filter(|url| url.contains(part)).count()
        }
    }

    impl Fetch for Service {
        fn get(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            self.asked.lock().unwrap().push(url.into());
            match url.strip_prefix(API).unwrap() {
                "/points/46.79,-92.1" => Ok(POINT.into()),
                "/gridpoints/DLH/91,69/stations?limit=10" => Ok(STATIONS.into()),
                "/gridpoints/DLH/91,69" => self.grid.clone().map(Into::into),
                "/stations/KDYT/observations/latest" => Ok(self.reading.clone().into()),
                _ => Err(FetchError::Status { code: 404, retry_after: None }),
            }
        }
    }

    fn duluth() -> Coords {
        Coords::new(46.79, -92.1).unwrap()
    }

    #[test]
    fn a_reading_from_close_by_wins() {
        let service = Service::new();
        let report = fetch(&service, duluth(), &mut None, NOW).unwrap().unwrap();
        let now = &report.current;
        assert_eq!(now.station.as_deref(), Some("Duluth - Sky Harbor Airport"));
        assert_eq!((now.temp, now.condition), (-2.0, Condition::Snow));
        assert!((now.feels_like - -7.8).abs() < 0.1);
        assert!((now.wind.unwrap().speed - 20.376).abs() < 0.001);
        // Not measured, so it comes from the forecast.
        assert_eq!(now.precipitation, Some(0.1));
        assert_eq!(report.town.as_deref(), Some("Duluth"));
        // The airport on the hill is 185 m higher, so it is not even asked.
        assert_eq!(service.asked("KDLH"), 0);
    }

    #[test]
    fn an_old_or_doubtful_reading_is_ignored() {
        for (from, to) in [("21:05:00", "19:05:00"), ("\"V\"", "\"X\""), ("-2,", "null,")] {
            let mut service = Service::new();
            service.reading = READING.replace(from, to);
            let report = fetch(&service, duluth(), &mut None, NOW).unwrap().unwrap();
            assert_eq!(report.current.station, None, "{to}");
            assert!((report.current.temp - 1.11).abs() < 0.01);
        }
    }

    #[test]
    fn reads_hours_and_days() {
        let report = fetch(&Service::new(), duluth(), &mut None, NOW).unwrap().unwrap();
        let hours = &report.hours;
        assert_eq!(hours[0].time, 1_798_837_200);
        assert!(hours.windows(2).all(|pair| pair[1].time - pair[0].time == HOUR));
        // 12% is not worth a snow icon, 60% is.
        assert_eq!((hours[0].precipitation_chance, hours[0].condition), (Some(12.0), Condition::Cloudy));
        assert_eq!(report.days[1].condition, Condition::Snow);
        assert_eq!(report.days[1].precipitation_chance, Some(60.0));
        assert!(hours[0].is_day && !hours[3].is_day);

        let days: Vec<_> = report
            .days
            .iter()
            .map(|day| (day.date().day, day.high.map(f64::round), day.low.map(f64::round)))
            .collect();
        assert_eq!(days, [(1, Some(1.0), Some(-4.0)), (2, Some(2.0), Some(-2.0))]);
    }

    #[test]
    fn after_midnight_the_running_low_belongs_to_yesterday() {
        // 01:30 on 2 January
        let report = fetch(&Service::new(), duluth(), &mut None, NOW + 10 * HOUR).unwrap().unwrap();
        assert_eq!(report.days[0].date().day, 2);
        assert_eq!(report.days[0].low.map(f64::round), Some(-2.0));
    }

    #[test]
    fn the_lookup_is_kept_for_a_day() {
        let service = Service::new();
        let mut lookup = None;
        for now in [NOW, NOW + 900, NOW + 1800] {
            fetch(&service, duluth(), &mut lookup, now).unwrap();
        }
        assert_eq!((service.asked("/points/"), service.asked("/stations?")), (1, 1));
        let _ = fetch(&service, duluth(), &mut lookup, NOW + DAY);
        assert_eq!(service.asked("/points/"), 2);
    }

    #[test]
    fn a_square_that_is_gone_is_looked_up_again() {
        let mut service = Service::new();
        service.grid = Err(FetchError::Status { code: 404, retry_after: None });
        let mut lookup = None;
        assert!(fetch(&service, duluth(), &mut lookup, NOW).is_err());
        assert_eq!(lookup, None);
    }

    #[test]
    fn other_countries_are_left_alone() {
        let service = Service::new();
        let oslo = Coords::new(59.91, 10.75).unwrap();
        assert_eq!(fetch(&service, oslo, &mut None, NOW), Ok(None));
        assert_eq!(service.asked(""), 0);
        // Inside the box, but not covered. Asked once, then remembered.
        let toronto = Coords::new(43.7, -79.42).unwrap();
        let mut lookup = None;
        assert_eq!(fetch(&service, toronto, &mut lookup, NOW), Ok(None));
        assert_eq!(fetch(&service, toronto, &mut lookup, NOW + 900), Ok(None));
        assert_eq!(service.asked(""), 1);
    }

    #[test]
    fn a_stuck_forecast_is_an_error() {
        let result = fetch(&Service::new(), duluth(), &mut None, NOW + 2 * DAY);
        assert!(matches!(result, Err(FetchError::Bad(_))));
    }

    #[test]
    fn names_from_both_lists() {
        assert_eq!(named("rain_showers", Some("heavy")), Some(Condition::HeavyRain));
        assert_eq!(named("freezing_fog", None), Some(Condition::Fog));
        assert_eq!(named("freezing_drizzle", Some("light")), Some(Condition::FreezingRain));
        assert_eq!(named("_fog_mist", None), None);
        assert_eq!(to_metric(10.0, "wmoUnit:m_s-1"), Some(36.0));
        assert_eq!(to_metric(1.0, "wmoUnit:furlong"), None);
    }
}
