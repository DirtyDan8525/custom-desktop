//! Weather for one exact place. This is only the data: drawing it is up to the widgets.
//!
//! Two free services are used, and neither needs a key or an account.
//!
//! * The US National Weather Service (api.weather.gov) is preferred where it covers the place.
//!   Its forecast is for a 2.5 km square, is checked by the local forecast office, and it has real
//!   station readings. The data is free for any use.
//! * Open-Meteo covers the world. It fills in what the Weather Service leaves out (days 8 to 10)
//!   and takes over when that is down. It is free for non-commercial use only, under 10,000 calls
//!   a day, and its license (CC BY 4.0) requires the link from [`Report::credits`] next to
//!   the weather wherever it is shown. This app makes about 100 calls a day.
//!
//! "Right now" is a real reading if a station is close, at about the same height and recent.
//! Otherwise it is worked out for the exact place, which beats a reading from the next big city.
//!
//! What leaves the PC: the coordinates, rounded to about 1 km, go to both services (the Weather
//! Service only if the place may be in the US), and town searches go to Open-Meteo. Nothing else
//! is sent, and nothing at all until a location is set.
//!
//! How to use it: [`Weather::start`] once, [`Weather::values`] for what the widgets show (see
//! docs/widgets.md), and [`Weather::credits`] for the links that go next to it. Besides those
//! there are `set_location`, `search`, `wake`, and `state` for everything in detail.

mod engine;
mod json;
mod location;
mod merge;
mod nws;
mod open_meteo;
mod schedule;
mod service;
mod sun;
mod time;
mod types;
mod values;

pub use location::{Coords, Locate, LocateError, Location, Place, find_places};
pub use service::{State, Weather};
pub use time::Date;
pub use types::{Condition, Current, Day, Hour, Report, Source, Units, Wind};
pub use values::values;
