//! The values a widget can show. Time, weather, music and so on all arrive in this one shape, so
//! a new kind of data needs no change here.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::calendar::{DAY, Wall};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Nothing,
    Bool(bool),
    Number(f64),
    Text(String),
    /// A local date and time.
    Time(Wall),
    /// A picture the app already has. The name means something to the app only: a widget cannot
    /// make one up, so it cannot read files.
    Image(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

impl Value {
    pub fn map<K: Into<String>>(entries: impl IntoIterator<Item = (K, Self)>) -> Self {
        Self::Map(entries.into_iter().map(|(name, value)| (name.into(), value)).collect())
    }

    /// Looks up a value such as `weather.days.0.high`.
    pub fn at(&self, path: &str) -> Option<Cow<'_, Self>> {
        let mut here = self;
        let mut names = path.split('.');
        while let Some(name) = names.next() {
            here = match here {
                Self::Map(entries) => entries.get(name)?,
                Self::List(items) => items.get(name.parse::<usize>().ok()?)?,
                Self::Time(time) => {
                    let part = time_part(time, name)?;
                    return names.next().is_none().then_some(Cow::Owned(Self::Number(part)));
                }
                _ => return None,
            };
        }
        Some(Cow::Borrowed(here))
    }

    /// Whether `when` counts this as yes.
    pub fn is_yes(&self) -> bool {
        match self {
            Self::Nothing => false,
            Self::Bool(yes) => *yes,
            Self::Number(number) => *number != 0.0,
            Self::Text(text) => !text.is_empty(),
            Self::List(items) => !items.is_empty(),
            Self::Time(_) | Self::Image(_) | Self::Map(_) => true,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number).filter(|number| number.is_finite()),
            _ => None,
        }
    }
}

/// Parts of a time. The angles are for clock hands: degrees from twelve o'clock.
fn time_part(time: &Wall, name: &str) -> Option<f64> {
    let (hour, minute, second) = (f64::from(time.hour), f64::from(time.minute), f64::from(time.second));
    Some(match name {
        "hour" => hour,
        "minute" => minute,
        "second" => second,
        "hour_angle" => hour % 12.0 * 30.0 + minute / 2.0,
        "minute_angle" => minute * 6.0,
        "second_angle" => second * 6.0,
        "day" => f64::from(time.date.day),
        "month" => f64::from(time.date.month),
        "year" => f64::from(time.date.year),
        // How much of the day has passed, from 0 to 1, to the minute.
        "day_progress" => (hour * 60.0 + minute) * 60.0 / DAY as f64,
        _ => return None,
    })
}

pub const TIME_PARTS: [&str; 10] = [
    "hour",
    "minute",
    "second",
    "hour_angle",
    "minute_angle",
    "second_angle",
    "day",
    "month",
    "year",
    "day_progress",
];

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<f64> for Value {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}

impl From<bool> for Value {
    fn from(yes: bool) -> Self {
        Self::Bool(yes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_things_up() {
        let days = Value::List(vec![Value::map([("high", 21.0.into())])]);
        let value = Value::map([("weather", Value::map([("days", days)]))]);
        assert_eq!(value.at("weather.days.0.high").unwrap().number(), Some(21.0));
        for missing in ["weather.days.1.high", "weather.days.0.high.more", "weather.days.x", "", "a"] {
            assert!(value.at(missing).is_none(), "{missing}");
        }
    }

    #[test]
    fn clock_hands() {
        let value = Value::Time(Wall::from_seconds(15 * 3600 + 30 * 60));
        assert_eq!(value.at("hour_angle").unwrap().number(), Some(105.0));
        assert_eq!(value.at("minute_angle").unwrap().number(), Some(180.0));
        assert!(TIME_PARTS.iter().all(|part| value.at(part).is_some()));
        assert!(value.at("hour.more").is_none());
    }
}
