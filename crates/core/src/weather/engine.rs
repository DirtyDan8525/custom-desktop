//! Ties it together: decides, downloads, merges and saves. It has no thread and no clock of its
//! own, so tests can play through a whole day.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::location::{Coords, Locate, Location, follow};
use super::merge::merge;
use super::schedule::Schedule;
use super::service::State;
use super::types::Report;
use super::{nws, open_meteo};
use crate::fetch::{Fetch, FetchError};

/// Raise this when the saved shape changes. Older files are then ignored and replaced.
const VERSION: u32 = 1;
const REST: i64 = 15 * 60;

/// What is saved. It stays on this PC.
#[derive(Default, Serialize, Deserialize)]
struct Cache {
    version: u32,
    at: Option<Coords>,
    /// Whether `at` came from following the PC.
    followed: bool,
    lookup: Option<nws::Lookup>,
    service: Option<Report>,
    open_meteo: Option<Report>,
}

impl Cache {
    fn fits(&self, location: &Location) -> bool {
        match location {
            Location::NotSet => false,
            Location::Place(place) => self.at == Some(place.at) && !self.followed,
            Location::Coordinates(at) => self.at == Some(*at) && !self.followed,
            Location::FollowDevice => self.at.is_some() && self.followed,
        }
    }

    fn is_empty(&self) -> bool {
        self.service.is_none() && self.open_meteo.is_none()
    }

    fn fetched_at(&self) -> i64 {
        let times = [&self.service, &self.open_meteo].into_iter().flatten().map(|report| report.fetched_at);
        times.max().unwrap_or(0)
    }
}

pub struct Engine {
    fetch: Arc<dyn Fetch>,
    locate: Box<dyn Locate>,
    file: PathBuf,
    location: Location,
    cache: Cache,
    schedule: Schedule,
    /// Whether Open-Meteo and the Weather Service failed the last time.
    failing: [bool; 2],
}

impl Engine {
    /// Reads the saved weather, so there is something to show before the first download.
    pub fn new(fetch: Arc<dyn Fetch>, locate: Box<dyn Locate>, file: PathBuf, location: Location) -> Self {
        let saved = std::fs::read(&file).ok().and_then(|body| serde_json::from_slice::<Cache>(&body).ok());
        let cache = saved.filter(|cache| cache.version == VERSION && cache.fits(&location));
        let cache = cache.unwrap_or_default();
        let schedule = Schedule::since(cache.fetched_at());
        Self { fetch, locate, file, location, cache, schedule, failing: [false; 2] }
    }

    pub fn state(&self, now: i64) -> State {
        if self.location == Location::NotSet {
            return State::NotSet;
        }
        match merge(self.cache.service.as_ref(), self.cache.open_meteo.as_ref(), now) {
            Some(report) => State::Ready(Box::new(report)),
            None => State::Loading,
        }
    }

    pub fn set_location(&mut self, location: Location) {
        if !self.cache.fits(&location) {
            self.cache = Cache::default();
            self.schedule = Schedule::default();
        }
        self.location = location;
    }

    pub fn wake(&mut self, now: i64) {
        self.schedule.wake(now);
    }

    /// Refreshes if it is time to. `show` gets every new state. Returns the seconds until there is
    /// something to do again.
    pub fn step(&mut self, now: i64, luck: f64, show: &mut dyn FnMut(State)) -> i64 {
        if self.location == Location::NotSet {
            return REST;
        }
        if self.schedule.due(now) {
            self.refresh(now, luck, show);
        }
        self.schedule.wait(now)
    }

    fn refresh(&mut self, now: i64, luck: f64, show: &mut dyn FnMut(State)) {
        let at = match &self.location {
            Location::NotSet => return,
            Location::Place(place) => place.at,
            Location::Coordinates(at) => *at,
            Location::FollowDevice => match follow(self.cache.at, self.locate.locate()) {
                Ok(at) => at,
                Err(error) => {
                    self.schedule.failed(now, None, luck);
                    return show(State::NoLocation(error));
                }
            },
        };

        // After a move, the old weather stays until there is some for the new spot.
        let moved = self.cache.at != Some(at);
        let mut lookup = if moved { None } else { self.cache.lookup.take() };

        let open_meteo = open_meteo::fetch(&*self.fetch, at, now);
        if let Ok(report) = &open_meteo
            && self.cache.is_empty()
            && let Some(early) = merge(None, Some(report), now)
        {
            // Nothing on screen yet, so do not wait for the other service.
            show(State::Ready(Box::new(early)));
        }
        let service = nws::fetch(&*self.fetch, at, &mut lookup, now);

        let problems = [open_meteo.as_ref().err(), service.as_ref().err()];
        // Said once, not every 15 minutes. The other service hides the problem on the screen.
        for ((name, problem), failing) in
            ["Open-Meteo", "the Weather Service"].iter().zip(problems).zip(&mut self.failing)
        {
            if let Some(problem) = problem.filter(|_| !*failing) {
                log::warn!("no weather from {name}, will keep trying: {problem}");
            }
            *failing = problem.is_some();
        }
        let nothing = open_meteo.is_err() && !matches!(service, Ok(Some(_)));
        if nothing {
            let retry_after = problems.iter().flatten().filter_map(|problem| match problem {
                FetchError::Status { retry_after, .. } => *retry_after,
                _ => None,
            });
            self.schedule.failed(now, retry_after.max(), luck);
            if !moved {
                self.cache.lookup = lookup;
            }
            return;
        }
        self.schedule.succeeded(now, luck);

        if moved {
            self.cache = Cache::default();
        }
        self.cache.version = VERSION;
        self.cache.at = Some(at);
        self.cache.followed = self.location == Location::FollowDevice;
        self.cache.lookup = lookup;
        if let Ok(report) = open_meteo {
            self.cache.open_meteo = Some(report);
        }
        if let Ok(report) = service {
            self.cache.service = report;
        }
        if let Err(error) = self.save() {
            log::warn!("could not save the weather: {error}");
        }
        show(self.state(now));
    }

    /// Writes to a second file first, so a crash halfway cannot leave half a file.
    fn save(&self) -> std::io::Result<()> {
        let draft = self.file.with_extension("json.new");
        std::fs::write(&draft, serde_json::to_vec(&self.cache)?)?;
        std::fs::rename(&draft, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::location::LocateError;
    use super::super::nws::tests as service;
    use super::super::open_meteo::tests as open;
    use super::super::types::Source;
    use super::*;

    const NOW: i64 = service::NOW;

    /// Both services, each with a switch.
    #[derive(Default)]
    struct Net {
        service_down: Mutex<bool>,
        open_down: Mutex<bool>,
        asked: Mutex<Vec<String>>,
    }

    impl Net {
        fn down(&self, service: bool, open: bool) {
            *self.service_down.lock().unwrap() = service;
            *self.open_down.lock().unwrap() = open;
        }

        fn take_asked(&self) -> Vec<String> {
            std::mem::take(&mut self.asked.lock().unwrap())
        }
    }

    impl Fetch for Net {
        fn get(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            self.asked.lock().unwrap().push(url.into());
            let open_meteo = url.starts_with("https://api.open-meteo.com/");
            let down = if open_meteo { &self.open_down } else { &self.service_down };
            if *down.lock().unwrap() {
                return Err(FetchError::Offline("test".into()));
            }
            Ok(match url {
                _ if open_meteo => open::FIXTURE,
                _ if url.contains("/points/") => service::POINT,
                _ if url.contains("/stations?") => service::STATIONS,
                _ if url.contains("/gridpoints/") => service::GRID,
                _ => service::READING,
            }
            .into())
        }
    }

    struct Pc(Arc<Mutex<Result<Coords, LocateError>>>);

    impl Locate for Pc {
        fn locate(&self) -> Result<Coords, LocateError> {
            *self.0.lock().unwrap()
        }
    }

    fn spot(lat: f64, lon: f64) -> Coords {
        Coords::new(lat, lon).unwrap()
    }

    fn file(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("cd-weather-{}-{name}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    fn engine(net: &Arc<Net>, file: &std::path::Path, location: Location) -> Engine {
        let nowhere = Pc(Arc::new(Mutex::new(Err(LocateError::Denied))));
        Engine::new(net.clone(), Box::new(nowhere), file.into(), location)
    }

    fn duluth() -> Location {
        Location::Coordinates(spot(46.79, -92.1))
    }

    fn step(engine: &mut Engine, now: i64) -> (Vec<State>, i64) {
        let mut shown = Vec::new();
        let wait = engine.step(now, 0.5, &mut |state| shown.push(state));
        (shown, wait)
    }

    fn ready(state: &State) -> &Report {
        match state {
            State::Ready(report) => report,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_first_answer_is_shown_early_and_then_both() {
        let net = Arc::new(Net::default());
        let mut engine = engine(&net, &file("first"), duluth());
        assert_eq!(engine.state(NOW), State::Loading);
        let (shown, wait) = step(&mut engine, NOW);
        assert_eq!(ready(&shown[0]).sources, [Source::OpenMeteo]);
        assert_eq!(ready(&shown[1]).sources, [Source::WeatherService, Source::OpenMeteo]);
        assert_eq!((shown.len(), wait), (2, 900));
        // Later ones change the screen once.
        assert_eq!(step(&mut engine, NOW + 900).0.len(), 1);
    }

    #[test]
    fn nothing_is_sent_without_a_location() {
        let net = Arc::new(Net::default());
        let mut engine = engine(&net, &file("unset"), Location::NotSet);
        step(&mut engine, NOW);
        assert_eq!(engine.state(NOW), State::NotSet);
        assert!(net.take_asked().is_empty());
    }

    #[test]
    fn a_restart_without_network_shows_the_saved_weather() {
        let net = Arc::new(Net::default());
        let file = file("restart");
        step(&mut engine(&net, &file, duluth()), NOW);
        net.down(true, true);
        let mut again = engine(&net, &file, duluth());
        let later = NOW + 2 * 3600;
        assert_eq!(ready(&again.state(later)).age_text(later), "2 h ago");
        // Failing says nothing and tries again soon.
        assert_eq!(step(&mut again, later), (vec![], 15));
        assert!(matches!(again.state(later), State::Ready(_)));
        // Another town does not get this one's weather.
        let other = engine(&net, &file, Location::Coordinates(spot(47.75, -90.33)));
        assert_eq!(other.state(later), State::Loading);
    }

    #[test]
    fn a_damaged_file_is_ignored() {
        let net = Arc::new(Net::default());
        let file = file("damaged");
        std::fs::write(&file, "{\"version\":1,").unwrap();
        let mut engine = engine(&net, &file, duluth());
        assert_eq!(engine.state(NOW), State::Loading);
        assert_eq!(step(&mut engine, NOW).0.len(), 2);
    }

    #[test]
    fn either_service_can_be_down() {
        for (service_down, left) in [(true, Source::OpenMeteo), (false, Source::WeatherService)] {
            let net = Arc::new(Net::default());
            net.down(service_down, !service_down);
            let mut engine = engine(&net, &file(&format!("down-{service_down}")), duluth());
            let (shown, wait) = step(&mut engine, NOW);
            assert_eq!(ready(shown.last().unwrap()).sources, [left]);
            assert_eq!(wait, 900);
        }
    }

    #[test]
    fn a_short_outage_of_one_service_changes_nothing() {
        let net = Arc::new(Net::default());
        let mut engine = engine(&net, &file("outage"), duluth());
        step(&mut engine, NOW);
        net.down(true, false);
        let (shown, _) = step(&mut engine, NOW + 900);
        assert_eq!(ready(&shown[0]).current.temp, -2.0);
        assert_eq!(ready(&shown[0]).sources.len(), 2);
    }

    #[test]
    fn waking_up_gets_new_weather() {
        let net = Arc::new(Net::default());
        let mut engine = engine(&net, &file("wake"), duluth());
        step(&mut engine, NOW);
        assert!(step(&mut engine, NOW + 600).0.is_empty());
        engine.wake(NOW + 600);
        assert_eq!(step(&mut engine, NOW + 600).0.len(), 1);
    }

    #[test]
    fn following_the_pc() {
        let net = Arc::new(Net::default());
        let pc = Arc::new(Mutex::new(Err(LocateError::Denied)));
        let file = file("follow");
        let mut engine =
            Engine::new(net.clone(), Box::new(Pc(pc.clone())), file.clone(), Location::FollowDevice);
        assert_eq!(step(&mut engine, NOW).0, [State::NoLocation(LocateError::Denied)]);
        assert!(net.take_asked().is_empty());

        *pc.lock().unwrap() = Ok(spot(46.79, -92.1));
        step(&mut engine, NOW + 60);
        assert!(net.take_asked().iter().any(|url| url.contains("/points/46.79,-92.1")));

        // Around the corner: same spot, no new lookup.
        *pc.lock().unwrap() = Ok(spot(46.8, -92.11));
        step(&mut engine, NOW + 1000);
        let asked = net.take_asked();
        assert!(asked[0].contains("latitude=46.79&") && !asked.iter().any(|url| url.contains("/points/")));

        // Turned off later: the last spot still counts, and the old weather never goes away.
        *pc.lock().unwrap() = Err(LocateError::Unavailable);
        assert_eq!(step(&mut engine, NOW + 2000).0.len(), 1);
        net.take_asked();

        // A real trip, first without network.
        *pc.lock().unwrap() = Ok(spot(47.75, -90.33));
        net.down(true, true);
        assert!(step(&mut engine, NOW + 3000).0.is_empty());
        assert!(matches!(engine.state(NOW + 3000), State::Ready(_)));
        net.down(false, false);
        net.take_asked();
        step(&mut engine, NOW + 3100);
        assert!(net.take_asked().iter().any(|url| url.contains("/points/47.75,-90.33")));
    }

    #[test]
    fn changing_the_location() {
        let net = Arc::new(Net::default());
        let mut engine = engine(&net, &file("change"), duluth());
        step(&mut engine, NOW);
        engine.set_location(duluth());
        assert!(matches!(engine.state(NOW), State::Ready(_)));
        engine.set_location(Location::FollowDevice);
        assert_eq!(engine.state(NOW), State::Loading);
        engine.set_location(Location::NotSet);
        assert_eq!(engine.state(NOW), State::NotSet);
    }
}
