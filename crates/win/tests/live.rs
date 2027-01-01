//! Talks to the real weather services, so it only runs when asked to:
//! `cargo test -p cd-win --test live -- --ignored`
#![cfg(windows)]

use std::sync::{Arc, mpsc};
use std::time::Duration;

use cd_core::fetch::{Fetch, FetchError};
use cd_core::paths::Paths;
use cd_core::weather::{Location, Source, State, Weather, find_places};
use cd_win::http::Http;
use cd_win::location::Windows;

#[test]
fn a_small_town_from_search_to_forecast() {
    let http = Arc::new(Http::new().unwrap());
    let places = find_places(&*http, "Grand Marais, MN").unwrap();
    assert_eq!(places[0].region, "Minnesota");

    let base = std::env::temp_dir().join(format!("cd-live-{}", std::process::id()));
    let paths = Paths::under(&base);
    paths.create().unwrap();
    let (tell, told) = mpsc::channel();
    let changed = move || {
        let _ = tell.send(());
    };
    let weather =
        Weather::start(&paths, Location::Place(places[0].clone()), http, Box::new(Windows), changed).unwrap();
    // Open-Meteo first, then both.
    told.recv_timeout(Duration::from_secs(60)).unwrap();
    told.recv_timeout(Duration::from_secs(60)).unwrap();
    let State::Ready(report) = weather.state() else { panic!() };
    println!("{:?}, {:?}, {} days", report.sources, report.current, report.days.len());
    assert_eq!(report.sources, [Source::WeatherService, Source::OpenMeteo]);
    assert_eq!((report.hours.len(), report.days.len()), (48, 10));
}

#[test]
fn errors_and_limits() {
    let http = Http::new().unwrap();
    let missing = http.get("https://api.weather.gov/points/0,0");
    assert!(matches!(missing, Err(FetchError::Status { code: 404, .. })), "{missing:?}");
    let small = Http::with_limit(100).unwrap();
    assert_eq!(small.get("https://api.weather.gov/points/46.79,-92.1"), Err(FetchError::TooBig));
}
