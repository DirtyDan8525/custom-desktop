//! What the app uses. All waiting happens on a background thread, which sleeps in between.

use std::hash::{BuildHasher, Hasher};
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::engine::Engine;
use super::location::{Locate, LocateError, Location, Place, find_places};
use super::types::{Report, Units};
use super::values::values;
use crate::fetch::{Fetch, FetchError};
use crate::paths::Paths;
use crate::widget::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The user has not picked a location.
    NotSet,
    /// The first download is under way, or there has been no network yet.
    Loading,
    /// The user wants to follow the PC, but it has never said where it is.
    NoLocation(LocateError),
    /// Stays like this from then on, also without network. See [`Report::age_seconds`].
    Ready(Box<Report>),
}

struct Inner {
    state: State,
    chosen: Location,
    /// Set until the background thread has seen it.
    location_changed: bool,
    wake: bool,
    stop: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    bell: Condvar,
    fetch: Arc<dyn Fetch>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ring(&self, change: impl FnOnce(&mut Inner)) {
        change(&mut self.lock());
        self.bell.notify_all();
    }
}

/// The running weather service. Dropping it stops it.
pub struct Weather {
    shared: Arc<Shared>,
}

impl Weather {
    /// Saved weather is there as soon as this returns. `changed` is called from the background
    /// thread when there is something new to draw, so it should only post a message.
    pub fn start(
        paths: &Paths,
        location: Location,
        fetch: Arc<dyn Fetch>,
        locate: Box<dyn Locate>,
        changed: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let file = paths.root().join("weather.json");
        let mut engine = Engine::new(fetch.clone(), locate, file, location.clone());
        let state = engine.state(now());
        let inner = Inner { state, chosen: location, location_changed: false, wake: false, stop: false };
        let shared = Arc::new(Shared { inner: Mutex::new(inner), bell: Condvar::new(), fetch });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("weather".into())
            .spawn(move || run(&worker, &mut engine, &changed))?;
        Ok(Self { shared })
    }

    /// What to draw right now. Never waits for the network.
    pub fn state(&self) -> State {
        let state = self.shared.lock().state.clone();
        match state {
            State::Ready(report) => State::Ready(Box::new(report.at(now()))),
            other => other,
        }
    }

    /// Everything under `weather` in docs/widgets.md. Empty until there is some weather.
    pub fn values(&self, units: Units) -> Value {
        let (state, chosen) = {
            let inner = self.shared.lock();
            (inner.state.clone(), inner.chosen.clone())
        };
        let State::Ready(report) = state else { return Value::Nothing };
        let name = match &chosen {
            Location::Place(place) => Some(place.name.as_str()),
            _ => None,
        };
        values(&report, name, units, now())
    }

    /// Texts and links that must be shown next to the weather, see [`Report::credits`].
    pub fn credits(&self) -> Vec<(&'static str, &'static str)> {
        match &self.shared.lock().state {
            State::Ready(report) => report.credits(),
            _ => Vec::new(),
        }
    }

    pub fn set_location(&self, location: Location) {
        self.shared.ring(|inner| {
            if inner.chosen != location {
                inner.state = if location == Location::NotSet { State::NotSet } else { State::Loading };
                inner.chosen = location;
                inner.location_changed = true;
            }
        });
    }

    /// Call this when the PC wakes up or the network is back. Too often does no harm.
    pub fn wake(&self) {
        self.shared.ring(|inner| inner.wake = true);
    }

    /// Looks for towns with this name. `done` is called from another thread.
    pub fn search(&self, text: &str, done: impl FnOnce(Result<Vec<Place>, FetchError>) + Send + 'static) {
        let (fetch, text) = (self.shared.fetch.clone(), text.to_owned());
        let work = move || done(find_places(&*fetch, &text));
        if let Err(error) = std::thread::Builder::new().name("weather-search".into()).spawn(work) {
            log::error!("could not search for a place: {error}");
        }
    }
}

impl Drop for Weather {
    fn drop(&mut self) {
        self.shared.ring(|inner| inner.stop = true);
    }
}

fn run(shared: &Shared, engine: &mut Engine, changed: &dyn Fn()) {
    /// Sleep does not always count as waiting, so look at the clock now and then.
    const LONGEST_NAP: i64 = 5 * 60;

    loop {
        let location = {
            let mut inner = shared.lock();
            if inner.stop {
                return;
            }
            if std::mem::take(&mut inner.wake) {
                engine.wake(now());
            }
            std::mem::take(&mut inner.location_changed).then(|| inner.chosen.clone())
        };
        if let Some(location) = location {
            engine.set_location(location);
        }

        let wait = engine.step(now(), luck(), &mut |state| {
            let mut inner = shared.lock();
            // The user may have picked another place during the download.
            if !inner.location_changed && !inner.stop {
                inner.state = state;
                drop(inner);
                changed();
            }
        });

        let inner = shared.lock();
        let nap = Duration::from_secs(wait.clamp(1, LONGEST_NAP) as u64);
        let idle = |inner: &mut Inner| !(inner.stop || inner.wake || inner.location_changed);
        drop(shared.bell.wait_timeout_while(inner, nap, idle));
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
}

/// A random number from 0 to 1. The standard library seeds every hasher differently.
fn luck() -> f64 {
    let bits = std::hash::RandomState::new().build_hasher().finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::super::location::Coords;
    use super::*;

    struct Slow;

    impl Fetch for Slow {
        fn get(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            std::thread::sleep(Duration::from_millis(50));
            if url.contains("geocoding") {
                return Ok(include_str!("fixtures/geocode.json").into());
            }
            if !url.contains("open-meteo") {
                return Err(FetchError::Offline("test".into()));
            }
            // Move the recorded answer to now.
            let text = include_str!("fixtures/open_meteo.json");
            let shift = now() - 1_798_839_900;
            let moved = text.split_inclusive([',', ':', '[', ']', '}']).map(|part| {
                let digits = part.trim_end_matches([',', ':', '[', ']', '}']);
                match digits.parse::<i64>() {
                    Ok(time) if time > 1_000_000_000 => part.replace(digits, &(time + shift).to_string()),
                    _ => part.to_owned(),
                }
            });
            Ok(moved.collect::<String>().into())
        }
    }

    struct Nowhere;

    impl Locate for Nowhere {
        fn locate(&self) -> Result<Coords, LocateError> {
            Err(LocateError::Denied)
        }
    }

    #[test]
    fn works_in_the_background() {
        let base = std::env::temp_dir().join(format!("cd-weather-service-{}", std::process::id()));
        let paths = Paths::under(&base);
        paths.create().unwrap();
        let (tell, told) = mpsc::channel();
        let changed = move || {
            let _ = tell.send(());
        };
        let weather =
            Weather::start(&paths, Location::NotSet, Arc::new(Slow), Box::new(Nowhere), changed).unwrap();
        assert_eq!(weather.state(), State::NotSet);

        weather.set_location(Location::Coordinates(Coords::new(46.79, -92.1).unwrap()));
        assert_eq!(weather.state(), State::Loading);
        told.recv_timeout(Duration::from_secs(20)).unwrap();
        let State::Ready(report) = weather.state() else { panic!() };
        assert_eq!((report.current.temp, report.age_text(now()).as_str()), (-1.1, "just now"));

        assert_eq!(weather.values(Units::Celsius).at("temp").as_deref(), Some(&Value::Number(-1.1)));
        assert_eq!(weather.credits().len(), 1);

        let (found, places) = mpsc::channel();
        weather.search("Grand Marais", move |result| {
            let _ = found.send(result);
        });
        assert_eq!(places.recv_timeout(Duration::from_secs(20)).unwrap().unwrap().len(), 3);

        drop(weather);
        // The thread ends and lets go of its callback.
        while told.recv_timeout(Duration::from_secs(20)).is_ok() {}
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn luck_is_between_0_and_1() {
        assert!((0..100).map(|_| luck()).all(|luck| (0.0..1.0).contains(&luck)));
    }
}
