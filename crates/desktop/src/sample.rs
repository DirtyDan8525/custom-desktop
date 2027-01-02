//! Made-up devices, music and volumes, so that pictures can be taken of the notch on a computer
//! that has none of them. Only with `CUSTOM_DESKTOP_SAMPLE` set, and nothing real is changed then.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use cd_core::lists::{Attempt, Device, Network, Networks, Speaker};
use cd_core::live::batteries::Battery;
use cd_core::monitors::Monitor;
use cd_core::notch::Song;
use cd_core::progress::{Report, Tracker};
use cd_win::bluetooth::Devices;
use cd_win::media::Playing;
use cd_win::radios::{Radios, Switch};
use cd_win::volume::{App, AppVolume};
use cd_win::wifi::Around;

use crate::notch_view::Data;

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("CUSTOM_DESKTOP_SAMPLE").is_some());

pub fn is_on() -> bool {
    *ON
}

/// With `CUSTOM_DESKTOP_SPLIT` set, one monitor counts as two, side by side.
static SPLIT: LazyLock<bool> = LazyLock::new(|| std::env::var_os("CUSTOM_DESKTOP_SPLIT").is_some());

pub fn is_split() -> bool {
    *SPLIT
}

pub fn split(monitors: Vec<Monitor>) -> Vec<Monitor> {
    let [only] = &monitors[..] else { return monitors };
    let [left, top, right, bottom] = only.area;
    let middle = left.midpoint(right);
    let half = |name: &str, area, primary| Monitor { id: name.into(), name: name.into(), area, primary };
    vec![half("Left", [left, top, middle, bottom], true), half("Right", [middle, top, right, bottom], false)]
}

pub fn fill(data: &mut Data) {
    data.radios = Radios {
        wifi: Some(Switch::On),
        network: Some("Blue House".into()),
        cable: false,
        bluetooth: Some(Switch::On),
    };
    let report = Report {
        position: Duration::from_secs(75),
        length: Duration::from_secs(210),
        rate: 0.0,
        stamp: 1,
        age: None,
    };
    data.playing = Some(Playing {
        song: Song { title: "A Song with a Rather Long Title".into(), artist: "Some Artist".into() },
        cover: None,
        playing: true,
        progress: Tracker::default().update(Instant::now(), Some(report), false),
        can_go_next: true,
        can_go_previous: true,
        app: "sample".into(),
    });
    data.weather = Some(("partly-cloudy-day", "21\u{b0}".into()));
    data.battery = Some(Battery { name: "This PC".into(), kind: "laptop", percent: 80, charging: true });
    let windows = PathBuf::from(r"C:\Windows");
    let app = |file: &str, level, muted| AppVolume { app: App::Program(windows.join(file)), level, muted };
    data.volumes = vec![
        app("explorer.exe", 0.72, false),
        app(r"System32\notepad.exe", 0.35, false),
        app("regedit.exe", 0.5, true),
        AppVolume { app: App::System, level: 1.0, muted: false },
    ];
    let speaker =
        |id: &str, name: &str, kind, chosen| Speaker { id: id.into(), name: name.into(), kind, chosen };
    data.speakers = vec![
        speaker("a", "Headphones (Sample Buds)", "headphones", true),
        speaker("b", "Speakers (Desk Audio)", "speaker", false),
        speaker("c", "Screen 27 (Graphics Audio)", "screen", false),
    ];
    let device = |id, name: &str, kind, connected, percent, can_connect| Device {
        id,
        name: name.into(),
        kind,
        connected,
        percent,
        can_connect,
    };
    data.bluetooth = Devices {
        all: Some(vec![
            device(1, "Sample Buds", "headphones", true, Some(72), true),
            device(2, "Travel Mouse", "mouse", true, Some(35), false),
            device(3, "Kitchen Speaker", "speaker", false, None, true),
            device(4, "Big Headphones", "headphones", false, None, true),
            device(5, "Game Controller", "controller", false, None, false),
            device(6, "Somebody's Phone with a Long Name", "phone", false, None, false),
            device(7, "Typewriter", "keyboard", false, None, false),
        ]),
        attempt: Some(Attempt { what: 4, on: true, failed: false }),
    };
    let network = |name: &str, strength, locked, connected, known: bool| Network {
        name: name.into(),
        strength,
        locked,
        connected,
        profile: known.then(|| name.into()),
    };
    data.wifi = Around {
        networks: Networks::Found(vec![
            network("Blue House", 90, true, true, true),
            network("Office", 50, true, false, true),
            network("Library", 80, false, false, false),
            network("Neighbors upstairs", 40, true, false, false),
            network("Far away", 12, true, false, false),
        ]),
        attempt: None,
    };
}
