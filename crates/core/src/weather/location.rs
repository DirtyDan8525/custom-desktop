//! Where the weather is for, and finding a town by name.

use serde::{Deserialize, Serialize};

use super::json::read;
use crate::fetch::{Fetch, FetchError, encode};

/// A spot on the map, always rounded to 2 decimals (about 1 km). That is finer than any forecast
/// needs, and it means an exact address never leaves the PC or ends up in a file.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Raw")]
pub struct Coords {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct Raw {
    lat: f64,
    lon: f64,
}

impl TryFrom<Raw> for Coords {
    type Error = &'static str;

    fn try_from(raw: Raw) -> Result<Self, Self::Error> {
        Self::new(raw.lat, raw.lon).ok_or("these coordinates are not on Earth")
    }
}

impl Coords {
    pub fn new(lat: f64, lon: f64) -> Option<Self> {
        // Adding 0 turns -0 into 0, so it is never written as "-0".
        let round = |value: f64| (value * 100.0).round() / 100.0 + 0.0;
        ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon))
            .then(|| Self { lat: round(lat), lon: round(lon) })
    }

    pub fn lat(self) -> f64 {
        self.lat
    }

    pub fn lon(self) -> f64 {
        self.lon
    }

    pub fn km_to(self, other: Self) -> f64 {
        let half = |from: f64, to: f64| ((to - from).to_radians() / 2.0).sin().powi(2);
        let scale = self.lat.to_radians().cos() * other.lat.to_radians().cos();
        let chord = half(self.lat, other.lat) + scale * half(self.lon, other.lon);
        2.0 * 6371.0 * chord.sqrt().min(1.0).asin()
    }
}

/// One search result. Many towns share a name, so show the whole `label` and let people pick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    /// County or similar. Tells two towns with the same name in one state apart.
    #[serde(default)]
    pub district: String,
    /// State or province.
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub country: String,
    /// Two letters, like `US`.
    #[serde(default)]
    pub country_code: String,
    #[serde(flatten)]
    pub at: Coords,
}

impl Place {
    /// For example "Grand Marais, Cook, Minnesota, United States".
    pub fn label(&self) -> String {
        let parts = [&self.name, &self.district, &self.region, &self.country];
        parts.into_iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join(", ")
    }
}

/// What the user chose. It can be stored in the settings file as it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Location {
    /// Nothing is sent anywhere until the user picks something.
    #[default]
    NotSet,
    Place(Place),
    Coordinates(Coords),
    /// Ask the PC where it is. Only ever used if the user turned it on.
    FollowDevice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocateError {
    /// Location is turned off for this PC or this app.
    Denied,
    /// Allowed, but the PC does not know where it is right now.
    Unavailable,
}

/// Asks the PC where it is. The real one is `cd_win::location`. May block for a while.
pub trait Locate: Send {
    fn locate(&self) -> Result<Coords, LocateError>;
}

/// Moving less than this keeps the old spot, so a laptop carried around town does not refetch.
const MOVED_KM: f64 = 5.0;

/// The spot to use after asking the PC. Without a new one, the last one still counts.
pub fn follow(last: Option<Coords>, found: Result<Coords, LocateError>) -> Result<Coords, LocateError> {
    match (last, found) {
        (Some(last), Ok(found)) if last.km_to(found) < MOVED_KM => Ok(last),
        (_, Ok(found)) => Ok(found),
        (Some(last), Err(_)) => Ok(last),
        (None, Err(error)) => Err(error),
    }
}

#[derive(Deserialize)]
struct Answer {
    /// Left out when nothing matches.
    #[serde(default)]
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct Found {
    name: String,
    latitude: f64,
    longitude: f64,
    #[serde(default)]
    country_code: String,
    #[serde(default)]
    country: String,
    #[serde(default)]
    admin1: String,
    #[serde(default)]
    admin2: String,
}

/// Looks up a town or postal code. "Springfield, IL" narrows it to one state or country.
/// The names come from GeoNames, which has villages too. Blocks, see [`super::Weather::search`].
pub fn find_places(fetch: &dyn Fetch, text: &str) -> Result<Vec<Place>, FetchError> {
    let text = text.trim();
    if text.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=20&language=en&format=json",
        encode(text)
    );
    let answer: Answer = read(&fetch.get(&url)?)?;
    let places = answer.results.into_iter().filter_map(|found| {
        Some(Place {
            at: Coords::new(found.latitude, found.longitude)?,
            name: found.name,
            district: found.admin2,
            region: found.admin1,
            country: found.country,
            country_code: found.country_code,
        })
    });
    Ok(places.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Canned(&'static str);

    impl Fetch for Canned {
        fn get(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            assert!(url.contains("name=Grand%20Marais&"), "{url}");
            Ok(self.0.into())
        }
    }

    fn spot(lat: f64, lon: f64) -> Coords {
        Coords::new(lat, lon).unwrap()
    }

    #[test]
    fn rounds_and_refuses_nonsense() {
        assert_eq!(spot(46.786_72, -92.100_49), spot(46.79, -92.1));
        assert_eq!(format!("{}", spot(-0.001, 0.0).lat()), "0");
        assert_eq!(Coords::new(91.0, 0.0), None);
        assert_eq!(Coords::new(f64::NAN, 0.0), None);
    }

    #[test]
    fn finds_small_towns_with_the_same_name() {
        let found = find_places(&Canned(include_str!("fixtures/geocode.json")), " Grand Marais ").unwrap();
        let labels: Vec<_> = found.iter().map(Place::label).collect();
        assert_eq!(labels[0], "Grand Marais, Cook, Minnesota, United States");
        assert_eq!(labels[1], "Grand Marais, Alger, Michigan, United States");
        assert_eq!(found[0].at, spot(47.75, -90.33));
    }

    #[test]
    fn no_match_is_not_an_error() {
        assert_eq!(find_places(&Canned("{\"generationtime_ms\":0.3}"), "Grand Marais"), Ok(vec![]));
        assert_eq!(find_places(&Canned(""), "G"), Ok(vec![]));
    }

    #[test]
    fn every_choice_fits_in_a_settings_file() {
        let place = Place {
            name: "Duluth".into(),
            district: String::new(),
            region: "Minnesota".into(),
            country: "United States".into(),
            country_code: "US".into(),
            at: spot(46.79, -92.1),
        };
        let choices = [
            Location::NotSet,
            Location::Place(place),
            Location::Coordinates(spot(46.79, -92.1)),
            Location::FollowDevice,
        ];
        for choice in choices {
            let text = toml::to_string(&choice).unwrap();
            assert_eq!(toml::from_str::<Location>(&text).unwrap(), choice, "{text}");
        }
        assert!(toml::from_str::<Location>("kind = 'coordinates'\nlat = 200.0\nlon = 0.0").is_err());
    }

    #[test]
    fn following_ignores_short_trips_and_missing_answers() {
        let home = spot(46.79, -92.1);
        let nearby = spot(46.81, -92.1);
        let away = spot(47.75, -90.33);
        assert_eq!(follow(Some(home), Ok(nearby)), Ok(home));
        assert_eq!(follow(Some(home), Ok(away)), Ok(away));
        assert_eq!(follow(Some(home), Err(LocateError::Denied)), Ok(home));
        assert_eq!(follow(None, Err(LocateError::Denied)), Err(LocateError::Denied));
    }
}
