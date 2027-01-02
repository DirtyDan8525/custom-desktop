//! Text with values in it, such as `{time:h:mm}` or `Feels like {weather.feels:0}`.
//!
//! The full form is `{name:format|fallback}`. This is not a language: there are no sums, no
//! conditions and no way to do anything except show a value.

use std::borrow::Cow;

use super::value::{TIME_PARTS, Value};
use crate::calendar::{MONTHS, WEEKDAYS, Wall};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Binding {
    pub path: String,
    pub format: Format,
    pub fallback: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Format {
    #[default]
    Plain,
    /// The time the way this person likes it: 12 or 24 hours.
    Clock,
    /// The same without AM and PM.
    Short,
    /// How many digits after the point.
    Decimals(u8),
    Percent,
    Upper,
    Lower,
    /// Letters such as `h:mm`, and text that is shown as it is.
    Time(Vec<Piece>),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Piece {
    Letters(char, usize),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Text(String),
    Binding(Binding),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template {
    parts: Vec<Part>,
}

impl Format {
    fn parse(text: &str) -> Result<Self, String> {
        Ok(match text {
            "" => Self::Plain,
            "clock" => Self::Clock,
            "short" => Self::Short,
            "upper" => Self::Upper,
            "lower" => Self::Lower,
            "0" => Self::Decimals(0),
            "0.0" => Self::Decimals(1),
            "0.00" => Self::Decimals(2),
            "0%" => Self::Percent,
            _ => Self::Time(time_pieces(text)?),
        })
    }

    pub fn show(&self, value: &Value, hour24: bool) -> String {
        match (value, self) {
            (Value::Time(time), Self::Time(pieces)) => show_time(time, pieces),
            (Value::Time(time), _) => {
                let clock = match self {
                    _ if hour24 => "H:mm",
                    Self::Short => "h:mm",
                    _ => "h:mm tt",
                };
                show_time(time, &time_pieces(clock).unwrap_or_default())
            }
            (Value::Number(number), _) if !number.is_finite() => String::new(),
            (Value::Number(number), Self::Percent) => format!("{:.0}%", tidy(number * 100.0, 0)),
            (Value::Number(number), Self::Decimals(digits)) => {
                format!("{:.*}", usize::from(*digits), tidy(*number, *digits))
            }
            (Value::Number(number), _) => tidy(*number, 2).to_string(),
            (Value::Text(text), Self::Upper) => text.to_uppercase(),
            (Value::Text(text), Self::Lower) => text.to_lowercase(),
            (Value::Text(text), _) => text.clone(),
            (Value::Bool(yes), _) => if *yes { "Yes" } else { "No" }.into(),
            (Value::Nothing | Value::Image(_) | Value::List(_) | Value::Map(_), _) => String::new(),
        }
    }
}

/// Rounds, and turns -0 into 0.
fn tidy(number: f64, digits: u8) -> f64 {
    let scale = 10f64.powi(i32::from(digits));
    (number * scale).round() / scale + 0.0
}

fn time_pieces(text: &str) -> Result<Vec<Piece>, String> {
    let mut pieces: Vec<Piece> = vec![];
    let mut quoted = false;
    let add_text = |pieces: &mut Vec<Piece>, letter: char| match pieces.last_mut() {
        Some(Piece::Text(text)) => text.push(letter),
        _ => pieces.push(Piece::Text(letter.into())),
    };
    for letter in text.chars() {
        match letter {
            '\'' => quoted = !quoted,
            _ if quoted || !letter.is_alphabetic() => add_text(&mut pieces, letter),
            _ => match pieces.last_mut() {
                Some(Piece::Letters(last, count)) if *last == letter => *count += 1,
                _ => pieces.push(Piece::Letters(letter, 1)),
            },
        }
    }
    for piece in &pieces {
        let Piece::Letters(letter, count) = piece else { continue };
        let fine = match letter {
            'h' | 'H' | 'm' | 's' => *count <= 2,
            'd' | 'M' => *count <= 4,
            'y' => matches!(count, 2 | 4),
            't' => *count == 2,
            _ => false,
        };
        if !fine {
            return Err(format!("\"{text}\" is not a known format"));
        }
    }
    Ok(pieces)
}

fn show_time(time: &Wall, pieces: &[Piece]) -> String {
    let date = time.date;
    let twelve = if time.hour.is_multiple_of(12) { 12 } else { time.hour % 12 };
    let weekday = WEEKDAYS[usize::from(date.weekday())];
    let month = MONTHS[usize::from(date.month) - 1];
    let mut out = String::new();
    for piece in pieces {
        let (letter, count) = match piece {
            Piece::Text(text) => {
                out.push_str(text);
                continue;
            }
            Piece::Letters(letter, count) => (*letter, *count),
        };
        let number = match (letter, count) {
            ('h', _) => twelve,
            ('H', _) => time.hour,
            ('m', _) => time.minute,
            ('s', _) => time.second,
            ('d', 1 | 2) => date.day,
            ('M', 1 | 2) => date.month,
            (other, _) => {
                match (other, count) {
                    ('t', _) => out.push_str(if time.hour < 12 { "AM" } else { "PM" }),
                    ('d', 3) => out.push_str(&weekday[..3]),
                    ('d', _) => out.push_str(weekday),
                    ('M', 3) => out.push_str(&month[..3]),
                    ('M', _) => out.push_str(month),
                    ('y', 2) => out.push_str(&format!("{:02}", date.year % 100)),
                    _ => out.push_str(&date.year.to_string()),
                }
                continue;
            }
        };
        out.push_str(&format!("{number:0count$}"));
    }
    out
}

impl Binding {
    fn parse(text: &str) -> Result<Self, String> {
        let (text, fallback) = text.split_once('|').unwrap_or((text, ""));
        let (path, format) = text.split_once(':').unwrap_or((text, ""));
        let name = |part: &str| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        if !path.split('.').all(name) {
            return Err(format!("\"{path}\" is not a value name"));
        }
        let parsed = Format::parse(format)?;
        if let Some(part) = path.strip_prefix("time.")
            && !TIME_PARTS.contains(&part)
        {
            return Err(format!("time has no \"{part}\". It has: {}", TIME_PARTS.join(", ")));
        }
        Ok(Self { path: path.into(), format: parsed, fallback: fallback.into() })
    }

    /// The first part of the name, such as `weather`.
    pub fn source(&self) -> &str {
        self.path.split('.').next().unwrap_or_default()
    }

    pub fn show(&self, value: Option<Cow<Value>>, hour24: bool) -> String {
        let text = value.map(|value| self.format.show(&value, hour24)).unwrap_or_default();
        if text.is_empty() { self.fallback.clone() } else { text }
    }
}

impl Template {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut parts = vec![];
        let mut plain = String::new();
        let mut rest = text;
        while let Some(at) = rest.find(['{', '}']) {
            plain.push_str(&rest[..at]);
            let brace = &rest[at..=at];
            rest = &rest[at + 1..];
            // A doubled brace means the brace itself.
            if let Some(after) = rest.strip_prefix(brace) {
                plain.push_str(brace);
                rest = after;
                continue;
            }
            let end = rest.find('}').filter(|_| brace == "{");
            let end = end.ok_or_else(|| format!("\"{text}\" has a brace without its other half"))?;
            if !plain.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut plain)));
            }
            parts.push(Part::Binding(Binding::parse(&rest[..end])?));
            rest = &rest[end + 1..];
        }
        plain.push_str(rest);
        if !plain.is_empty() {
            parts.push(Part::Text(plain));
        }
        Ok(Self { parts })
    }

    pub fn bindings(&self) -> impl Iterator<Item = &Binding> {
        self.parts.iter().filter_map(|part| match part {
            Part::Binding(binding) => Some(binding),
            Part::Text(_) => None,
        })
    }

    /// The binding, when the whole text is just one. Needed where a value is not text.
    pub fn only_binding(&self) -> Option<&Binding> {
        match self.parts.as_slice() {
            [Part::Binding(binding)] => Some(binding),
            _ => None,
        }
    }

    pub fn show(&self, mut look_up: impl FnMut(&Binding) -> String) -> String {
        self.parts
            .iter()
            .map(|part| match part {
                Part::Text(text) => text.clone(),
                Part::Binding(binding) => look_up(binding),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(template: &str) -> String {
        let data = Value::map([
            ("time", Value::Time(Wall::from_seconds(1_798_838_977))),
            ("midnight", Value::Time(Wall::from_seconds(0))),
            ("temp", (-0.4).into()),
            ("part", 0.257.into()),
            ("name", "Blue".into()),
        ]);
        Template::parse(template).unwrap().show(|binding| binding.show(data.at(&binding.path), false))
    }

    #[test]
    fn times() {
        assert_eq!(show("{time:h:mm}"), "9:29");
        assert_eq!(show("{time:HH:mm:ss}"), "21:29:37");
        assert_eq!(show("{time:dddd, d MMMM yyyy}"), "Friday, 1 January 2027");
        assert_eq!(show("{time:ddd MMM dd yy}"), "Fri Jan 01 27");
        assert_eq!(show("{time:h 'o''clock' tt}"), "9 oclock PM");
        assert_eq!(show("{midnight:h:mm tt}"), "12:00 AM");
        assert_eq!(show("{time}"), "9:29 PM");
        assert_eq!(Format::Clock.show(&Value::Time(Wall::from_seconds(1_798_838_977)), true), "21:29");
    }

    #[test]
    fn numbers_and_text() {
        assert_eq!(show("{temp:0}\u{b0}"), "0\u{b0}");
        assert_eq!(show("{part:0%} {part:0.0} {part}"), "26% 0.3 0.26");
        assert_eq!(show("{name:upper}-{name:lower}"), "BLUE-blue");
        assert_eq!(show("{{{name}}}"), "{Blue}");
        assert_eq!(show("{missing|--} {missing}"), "-- ");
    }

    #[test]
    fn mistakes_are_explained() {
        for bad in ["{", "}", "{name", "{}", "{a b}", "{time:qq}", "{time:hhh}", "{time.nope}", "{../x}"] {
            assert!(Template::parse(bad).is_err(), "{bad}");
        }
    }
}
