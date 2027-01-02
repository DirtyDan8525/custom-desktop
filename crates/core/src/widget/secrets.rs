//! What widgets know about somebody that must not be readable on the disk: the place for the
//! weather and the private addresses of calendars. The app encrypts the text before saving it.

use serde::{Deserialize, Serialize};

use crate::private::Private;
use crate::weather::{Location, Units};

/// A calendar that somebody added.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub address: Private,
    /// The colour of its events, such as `#5cc8a0`.
    pub color: String,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Secrets {
    pub place: Location,
    /// Left out to follow the country that Windows is set to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<Units>,
    pub calendars: Vec<Link>,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(private)")
    }
}

/// One for each calendar, in this order.
pub const COLORS: [&str; 6] = ["#5cc8a0", "#7ab8ff", "#ffb25c", "#d59bff", "#ff8c8c", "#ffe07a"];

impl Secrets {
    /// Nothing if it cannot be understood. The reason is not given, because it would quote the text.
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn add_calendar(&mut self, address: &str) {
        if self.calendars.iter().all(|link| link.address.0 != address) {
            let color = COLORS[self.calendars.len() % COLORS.len()].to_owned();
            self.calendars.push(Link { address: address.into(), color });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::Coords;

    #[test]
    fn saved_and_read_again_without_showing_up_in_a_log() {
        let place = Location::Coordinates(Coords::new(47.75, -90.33).unwrap());
        let mut secrets = Secrets { place, ..Secrets::default() };
        secrets.add_calendar("https://example.com/a.ics");
        secrets.add_calendar("https://example.com/a.ics");
        assert_eq!(secrets.calendars.len(), 1);
        assert_eq!(Secrets::parse(&secrets.to_text()), Some(secrets.clone()));
        assert_eq!(format!("{secrets:?}"), "(private)");
        assert!(!format!("{:?}", secrets.calendars).contains("example"));
        assert_eq!(Secrets::parse("{}"), Some(Secrets::default()));
        assert_eq!(Secrets::parse("oops"), None);
    }
}
