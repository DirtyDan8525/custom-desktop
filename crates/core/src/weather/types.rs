//! What the widgets get. Everything is stored in metric, and [`Units`] turns it into what people
//! want to read, so changing units never needs a new download.

use serde::{Deserialize, Serialize};

use super::time::{DAY, Date, HOUR, local_day};

/// Roughly from harmless to severe, so the highest one of a day is the one worth showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Clear,
    MostlyClear,
    PartlyCloudy,
    Cloudy,
    /// Smoke or dust too.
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
}

impl Condition {
    pub fn is_wet(self) -> bool {
        self >= Self::Drizzle
    }

    /// One of the icon names in docs/widgets.md.
    pub fn icon(self, is_day: bool) -> &'static str {
        match self {
            Self::Clear | Self::MostlyClear if is_day => "clear-day",
            Self::Clear | Self::MostlyClear => "clear-night",
            Self::PartlyCloudy if is_day => "partly-cloudy-day",
            Self::PartlyCloudy => "partly-cloudy-night",
            Self::Cloudy => "cloudy",
            Self::Haze | Self::Fog => "fog",
            Self::Drizzle => "drizzle",
            Self::Rain | Self::HeavyRain => "rain",
            Self::Snow | Self::HeavySnow => "snow",
            Self::Sleet | Self::FreezingRain => "sleet",
            Self::Thunderstorm => "thunder",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::MostlyClear => "Mostly clear",
            Self::PartlyCloudy => "Partly cloudy",
            Self::Cloudy => "Cloudy",
            Self::Haze => "Haze",
            Self::Fog => "Fog",
            Self::Drizzle => "Drizzle",
            Self::Rain => "Rain",
            Self::Snow => "Snow",
            Self::Sleet => "Sleet",
            Self::FreezingRain => "Freezing rain",
            Self::HeavyRain => "Heavy rain",
            Self::HeavySnow => "Heavy snow",
            Self::Thunderstorm => "Thunderstorm",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wind {
    /// km/h
    pub speed: f64,
    /// km/h
    pub gust: Option<f64>,
    /// Where it comes from, in degrees. 0 is north, 90 is east.
    pub from: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Current {
    /// When this was measured or worked out for.
    pub time: i64,
    /// °C
    pub temp: f64,
    /// °C
    pub feels_like: f64,
    /// Percent
    pub humidity: Option<f64>,
    pub wind: Option<Wind>,
    /// Rain or melted snow, mm per hour
    pub precipitation: Option<f64>,
    pub condition: Condition,
    pub is_day: bool,
    /// The station that measured it. `None` means it was worked out for the exact place.
    pub station: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    /// The start of the hour
    pub time: i64,
    /// °C
    pub temp: f64,
    /// °C
    pub feels_like: f64,
    /// Percent
    pub humidity: Option<f64>,
    pub wind: Option<Wind>,
    /// Percent
    pub precipitation_chance: Option<f64>,
    /// Rain or melted snow in this hour, mm
    pub precipitation: Option<f64>,
    pub condition: Condition,
    pub is_day: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Local calendar day, counted from 1970. See [`Day::date`].
    pub day: i64,
    /// °C. Late in the day the forecast may no longer have a high for today.
    pub high: Option<f64>,
    /// °C. The Weather Service gives the low of the night that follows, as its own site does.
    pub low: Option<f64>,
    /// Percent
    pub precipitation_chance: Option<f64>,
    pub condition: Condition,
    /// `None` when the sun does not rise or set that day.
    pub sunrise: Option<i64>,
    pub sunset: Option<i64>,
}

impl Day {
    pub fn date(&self) -> Date {
        Date::from_days(self.day)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    WeatherService,
    OpenMeteo,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub current: Current,
    /// From the running hour on, 48 hours.
    pub hours: Vec<Hour>,
    /// From today on, 7 to 10 days.
    pub days: Vec<Day>,
    /// Seconds to add to a time to get local time at the place. Hours after a clock change in the
    /// next two days are off by one until that change has happened.
    pub utc_offset: i32,
    /// When the download finished.
    pub fetched_at: i64,
    pub sources: Vec<Source>,
    /// The nearest town, if the Weather Service knows it. Useful when following the PC.
    pub town: Option<String>,
}

/// A reading older than this is not "now" any more. Stations report once an hour, and it can take
/// 20 minutes to come through.
pub const READING_LIMIT: i64 = 90 * 60;
pub const KEEP_HOURS: usize = 48;
pub const KEEP_DAYS: usize = 10;

impl Report {
    /// The report as it should be shown at `now`: past hours and days are gone, and if the last
    /// reading is too old, the forecast for this hour takes its place.
    pub fn at(&self, now: i64) -> Self {
        let mut report = self.moved_to(now);
        report.hours.truncate(KEEP_HOURS);
        report.days.truncate(KEEP_DAYS);
        report
    }

    /// The same, but keeps the spare hours that are there for when the network is gone.
    pub(super) fn moved_to(&self, now: i64) -> Self {
        let mut report = self.clone();
        let today = local_day(now, self.utc_offset);
        report.hours.retain(|hour| hour.time + HOUR > now);
        report.days.retain(|day| day.day >= today);
        if now - report.current.time > READING_LIMIT
            && let Some(hour) = report.hours.first().filter(|hour| hour.time <= now)
        {
            report.current = hour.as_current();
        }
        report
    }

    pub fn age_seconds(&self, now: i64) -> i64 {
        (now - self.fetched_at).max(0)
    }

    /// Worth a small hint in the widget. Normal refreshes never get this old.
    pub fn is_old(&self, now: i64) -> bool {
        self.age_seconds(now) > HOUR
    }

    /// For example "5 min ago".
    pub fn age_text(&self, now: i64) -> String {
        match self.age_seconds(now) {
            0..60 => "just now".into(),
            age @ 60..HOUR => format!("{} min ago", age / 60),
            age @ HOUR..DAY => format!("{} h ago", age / HOUR),
            age if age < 2 * DAY => "1 day ago".into(),
            age => format!("{} days ago", age / DAY),
        }
    }

    /// Local hour of the day at the place, 0 to 23.
    pub fn local_hour(&self, time: i64) -> u32 {
        ((time + i64::from(self.utc_offset)).rem_euclid(DAY) / HOUR) as u32
    }

    /// Text and link that must be shown with the weather. Open-Meteo's license requires it.
    pub fn credits(&self) -> Vec<(&'static str, &'static str)> {
        let credit = |source: &Source| match source {
            Source::WeatherService => ("National Weather Service", "https://www.weather.gov/"),
            Source::OpenMeteo => ("Weather data by Open-Meteo.com", "https://open-meteo.com/"),
        };
        self.sources.iter().map(credit).collect()
    }
}

impl Hour {
    pub fn as_current(&self) -> Current {
        Current {
            time: self.time,
            temp: self.temp,
            feels_like: self.feels_like,
            humidity: self.humidity,
            wind: self.wind,
            precipitation: self.precipitation,
            condition: self.condition,
            is_day: self.is_day,
            station: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    /// °F, mph, inches
    Fahrenheit,
    /// °C, km/h, mm
    #[default]
    Celsius,
}

impl Units {
    /// The usual choice for a country, given its two letters.
    pub fn for_country(code: &str) -> Self {
        let fahrenheit = ["US", "PR", "GU", "VI", "AS", "MP", "BS", "BZ", "KY", "PW", "FM", "MH", "LR"];
        if fahrenheit.iter().any(|known| known.eq_ignore_ascii_case(code)) {
            Self::Fahrenheit
        } else {
            Self::Celsius
        }
    }

    /// Not rounded yet: widgets choose how to show it.
    pub fn temperature(self, celsius: f64) -> f64 {
        if self == Self::Fahrenheit { celsius * 1.8 + 32.0 } else { celsius }
    }

    /// Whole degrees, which is how temperatures are usually shown.
    pub fn degrees(self, celsius: f64) -> i32 {
        self.temperature(celsius).round() as i32
    }

    pub fn speed(self, kmh: f64) -> f64 {
        if self == Self::Fahrenheit { kmh / 1.609_344 } else { kmh }
    }

    pub fn speed_name(self) -> &'static str {
        if self == Self::Fahrenheit { "mph" } else { "km/h" }
    }

    pub fn amount(self, mm: f64) -> f64 {
        if self == Self::Fahrenheit { mm / 25.4 } else { mm }
    }

    pub fn amount_name(self) -> &'static str {
        if self == Self::Fahrenheit { "in" } else { "mm" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn report() -> Report {
        let day = |day| Day {
            day,
            high: None,
            low: None,
            precipitation_chance: None,
            condition: Condition::Clear,
            sunrise: None,
            sunset: None,
        };
        Report {
            current: Current { station: Some("KDLH".into()), ..hour(0, 1.0).as_current() },
            hours: (0..30).map(|i| hour(i * HOUR, i as f64)).collect(),
            days: (0..3).map(day).collect(),
            utc_offset: 0,
            fetched_at: 100,
            sources: vec![Source::OpenMeteo],
            town: None,
        }
    }

    #[test]
    fn an_old_report_moves_along_with_the_clock() {
        let fresh = report().at(HOUR);
        assert_eq!((fresh.current.temp, fresh.hours[0].time), (1.0, HOUR));
        assert!(fresh.current.station.is_some());
        let later = report().at(25 * HOUR + 60);
        assert_eq!((later.current.temp, later.hours.len(), later.days[0].day), (25.0, 5, 1));
        assert!(later.current.station.is_none());
        // With nothing newer to show, the last reading stays.
        assert_eq!(report().at(9 * DAY).current.temp, 1.0);
    }

    #[test]
    fn says_how_old_it_is() {
        let report = report();
        let text = |age| report.age_text(100 + age);
        assert_eq!([text(-5), text(5), text(300)], ["just now", "just now", "5 min ago"]);
        assert_eq!([text(2 * HOUR), text(DAY), text(3 * DAY)], ["2 h ago", "1 day ago", "3 days ago"]);
        assert!(!report.is_old(100 + HOUR));
        assert!(report.is_old(101 + HOUR));
    }

    #[test]
    fn units() {
        assert_eq!(Units::Fahrenheit.degrees(-40.0), -40);
        assert_eq!(Units::Fahrenheit.degrees(1.1), 34);
        assert_eq!(Units::Celsius.degrees(-0.4), 0);
        assert!((Units::Fahrenheit.speed(100.0) - 62.137).abs() < 0.001);
        assert_eq!(Units::for_country("us"), Units::Fahrenheit);
        assert_eq!(Units::for_country("CA"), Units::Celsius);
    }
}
