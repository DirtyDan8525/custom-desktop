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
    told.recv_timeout(Duration::from_secs(90)).unwrap();
    // Open-Meteo comes first and the rest follows, unless one of them is down.
    let _ = told.recv_timeout(Duration::from_secs(20));
    let State::Ready(report) = weather.state() else { panic!() };
    println!("{:?}, {:?}, {} days", report.sources, report.current, report.days.len());
    assert!(report.sources.contains(&Source::WeatherService));
    assert!(report.hours.len() == 48 && report.days.len() >= 7);
}

#[test]
fn errors_and_limits() {
    let http = Http::new().unwrap();
    let missing = http.get("https://api.weather.gov/points/0,0");
    assert!(matches!(missing, Err(FetchError::Status { code: 404, .. })), "{missing:?}");
    let small = Http::with_limit(100).unwrap();
    assert_eq!(small.get("https://api.weather.gov/points/46.79,-92.1"), Err(FetchError::TooBig));
}

#[test]
fn open_meteo_answers() {
    let http = Http::new().unwrap();
    let url = "https://api.open-meteo.com/v1/forecast?latitude=46.79&longitude=-92.1&current=temperature_2m";
    let answer = http.get(url).map(|body| String::from_utf8_lossy(&body).into_owned());
    println!("{answer:?}");
    assert!(answer.unwrap().contains("temperature_2m"));
}

#[test]
fn compare() {
    let long = "https://api.open-meteo.com/v1/forecast?latitude=46.79&longitude=-92.1&current=temperature_2m";
    let urls =
        [long, "https://geocoding-api.open-meteo.com/v1/search?name=Duluth", "https://api.open-meteo.com/"];
    for url in urls {
        for unpack in [0, 1, 2, 3, 3, 1] {
            let http = Http::with(1 << 20, unpack).unwrap();
            let started = std::time::Instant::now();
            let got =
                http.get(url).map(|body| String::from_utf8_lossy(&body[..body.len().min(300)]).into_owned());
            println!("{unpack} {:?} {}: {got:?}", started.elapsed(), &url[..40]);
        }
    }
    for args in [&["-sv", "-m", "20", "--compressed", long][..], &["-sv", "-m", "20", long]] {
        let out = std::process::Command::new("curl.exe").args(args).output().unwrap();
        println!("{}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    }
    panic!("show the output");
}
