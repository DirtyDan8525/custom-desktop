//! Two pretend players at the same time. Nothing makes a sound.
#![cfg(windows)]

use std::path::Path;
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use cd_win::media::{Button, Media};

struct Player(Child);

impl Player {
    /// Windows tells programs apart by the name of their file, so each gets its own copy.
    fn start(folder: &Path, name: &str, title: &str) -> Self {
        let tests = std::env::current_exe().unwrap();
        let mut places = tests.ancestors().map(|folder| folder.join("examples").join("player.exe"));
        let example = places.find(|file| file.is_file()).expect("cargo builds the examples first");
        let copy = folder.join(name);
        std::fs::copy(example, &copy).unwrap();
        Self(Command::new(copy).arg(title).spawn().unwrap())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for(seen: &Receiver<(String, bool)>, title: &str, playing: bool) {
    let end = Instant::now() + Duration::from_secs(20);
    let mut last = None;
    while let Ok(now) = seen.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if now == (title.to_owned(), playing) {
            return;
        }
        last = Some(now);
    }
    panic!("never saw {title}, playing: {playing}. The last was {last:?}");
}

#[test]
fn follows_whoever_started_last() {
    let folder = std::env::temp_dir().join(format!("cd-players-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (sender, seen) = channel();
    let media = Media::watch(move |now| {
        let now = now.map(|now| (now.song.title.0, now.playing)).unwrap_or_default();
        let _ = sender.send(now);
    })
    .unwrap();

    let music = Player::start(&folder, "music.exe", "Music");
    wait_for(&seen, "Music", true);
    media.press(Button::PlayPause);
    wait_for(&seen, "Music", false);
    // The case that went wrong: paused music, and then a video.
    let video = Player::start(&folder, "video.exe", "Video");
    wait_for(&seen, "Video", true);
    // The button has to reach the video, and not the music.
    media.press(Button::PlayPause);
    wait_for(&seen, "Video", false);
    media.press(Button::PlayPause);
    wait_for(&seen, "Video", true);
    // Closing it goes back to the music.
    drop(video);
    wait_for(&seen, "Music", false);
    media.press(Button::PlayPause);
    wait_for(&seen, "Music", true);

    // Both play now. Pausing the later one goes back to the first.
    let video = Player::start(&folder, "video.exe", "Video");
    wait_for(&seen, "Video", true);
    media.press(Button::PlayPause);
    wait_for(&seen, "Music", true);
    drop((video, music));
    let _ = std::fs::remove_dir_all(&folder);
}
