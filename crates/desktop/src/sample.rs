//! Made-up devices, music and volumes, so that pictures can be taken of the notch on a computer
//! that has none of them. Only with `CUSTOM_DESKTOP_SAMPLE` set, and nothing real is changed then.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use cd_core::notch::Song;
use cd_core::progress::{Report, Tracker};
use cd_win::media::Playing;
use cd_win::radios::{Radios, Switch};
use cd_win::volume::{App, AppVolume};

use crate::notch_view::Data;

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("CUSTOM_DESKTOP_SAMPLE").is_some());

pub fn is_on() -> bool {
    *ON
}

pub fn fill(data: &mut Data) {
    data.radios =
        Radios { wifi: Some(Switch::On), network: Some("Blue House".into()), bluetooth: Some(Switch::On) };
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
    let windows = PathBuf::from(r"C:\Windows");
    let app = |file: &str, level, muted| AppVolume { app: App::Program(windows.join(file)), level, muted };
    data.volumes = vec![
        app("explorer.exe", 0.72, false),
        app(r"System32\notepad.exe", 0.35, false),
        app("regedit.exe", 0.5, true),
        AppVolume { app: App::System, level: 1.0, muted: false },
    ];
}
