//! Talks to the real weather services, so it only runs when asked to:
//! `cargo test -p cd-win --test live -- --ignored --nocapture`
//!
//! A service that is down or slow gives a warning. Only an answer that we cannot use is a failure.
#![cfg(windows)]

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use cd_core::fetch::{Fetch, FetchError};
use cd_core::paths::Paths;
use cd_core::weather::{Location, Source, State, Units, Weather, find_places};
use cd_win::http::Http;
use cd_win::location::Windows;

const PATIENCE: Duration = Duration::from_secs(60);

/// GitHub shows lines like this one on the page of the check.
fn warn(what: &str, why: &str) {
    println!("\n::warning title=Live weather::{what} could not be checked: {why}");
}

/// Trouble on their side or on the way there, and not in this code.
fn is_outage(error: &FetchError) -> bool {
    matches!(error, FetchError::Offline(_) | FetchError::Status { code: 429 | 500.., .. })
}

fn answered<T>(what: &str, result: Result<T, FetchError>) -> Option<T> {
    match result {
        Ok(answer) => Some(answer),
        Err(error) if is_outage(&error) => {
            warn(what, &error.to_string());
            None
        }
        Err(error) => panic!("{what}: {error}"),
    }
}

/// The address, and how the download went. `None` is still running.
type Download = (String, Option<Result<(), FetchError>>);

/// Remembers how each download went.
struct Watched {
    http: Http,
    log: Mutex<Vec<Download>>,
}

impl Fetch for Watched {
    fn get(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let index = {
            let mut log = self.log.lock().unwrap();
            log.push((url.into(), None));
            log.len() - 1
        };
        let result = self.http.get(url);
        self.log.lock().unwrap()[index].1 = Some(result.as_ref().map(|_| ()).map_err(Clone::clone));
        result
    }
}

#[test]
#[ignore = "needs the internet"]
fn a_small_town_from_search_to_forecast() {
    let watched = Arc::new(Watched { http: Http::new().unwrap(), log: Mutex::default() });
    let Some(places) = answered("Town search", find_places(&*watched, "Grand Marais, MN")) else { return };
    assert_eq!(places[0].region, "Minnesota");

    let base = std::env::temp_dir().join(format!("cd-live-{}", std::process::id()));
    let paths = Paths::under(&base);
    paths.create().unwrap();
    let (tell, told) = mpsc::channel();
    let changed = move || {
        let _ = tell.send(());
    };
    let place = Location::Place(places[0].clone());
    let weather = Weather::start(&paths, place, watched.clone(), Box::new(Windows), changed).unwrap();

    // Open-Meteo comes first and the rest follows, unless one of them is down.
    let started = Instant::now();
    let mut sources = vec![];
    while sources.len() < 2 && told.recv_timeout(PATIENCE.saturating_sub(started.elapsed())).is_ok() {
        let State::Ready(report) = weather.state() else { continue };
        println!("{:?}, {:?}, {} days", report.sources, report.current, report.days.len());
        assert!(report.hours.len() == 48 && report.days.len() >= 7);
        sources = report.sources;
    }
    println!("{:?}", weather.values(Units::Fahrenheit));

    let log = watched.log.lock().unwrap();
    for (source, name, start) in [
        (Source::OpenMeteo, "Open-Meteo", "https://api.open-meteo.com/"),
        (Source::WeatherService, "The Weather Service", "https://api.weather.gov/"),
    ] {
        if sources.contains(&source) {
            println!("{name} answered");
            continue;
        }
        let mut asked = log.iter().filter(|(url, _)| url.starts_with(start)).map(|(_, result)| result);
        match asked.clone().flatten().find_map(|result| result.as_ref().err()) {
            Some(error) => drop(answered::<()>(name, Err(error.clone()))),
            None if asked.clone().next().is_none() || asked.any(Option::is_none) => warn(name, "too slow"),
            None => panic!("{name} answered, but we could not read it"),
        }
    }
}

#[test]
#[ignore = "needs the internet"]
fn errors_and_limits() {
    let http = Http::new().unwrap();
    match http.get("https://api.weather.gov/points/0,0") {
        Err(FetchError::Status { code: 404, .. }) => {}
        other => drop(answered("A missing place", other).map(|_| panic!("there is no weather at 0,0"))),
    }
    let small = Http::with_limit(100).unwrap();
    match small.get("https://api.weather.gov/points/46.79,-92.1") {
        Err(FetchError::TooBig) => {}
        other => drop(answered("The size limit", other).map(|_| panic!("the limit was ignored"))),
    }
}
