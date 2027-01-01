//! What is playing, from any app that shows up in Windows' own media controls. No sign-in.
//!
//! Microsoft lists a `globalMediaControl` permission for this, but that is only for packaged
//! apps. A normal program may use it without asking.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cd_core::notch::Song;
use cd_core::private::Private;
use cd_core::progress::{Progress, Report, Tracker};
use windows::Foundation::{DateTime, TypedEventHandler};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Sessions,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::core::Result;

use crate::worker::{Jobs, Worker};

/// Covers are usually far below this. Anything bigger is not worth the memory.
const BIGGEST_COVER: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub song: Song,
    /// An image file, usually PNG or JPEG, exactly as the app gave it. Often arrives a moment
    /// after the title.
    pub cover: Option<Cover>,
    pub playing: bool,
    /// Keeps counting by itself. `None` if the player does not say how far along it is, such as
    /// for a live stream.
    pub progress: Option<Progress>,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    /// Which app is playing, as Windows calls it, such as `Spotify.exe`.
    pub app: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Cover(pub Arc<[u8]>);

impl std::fmt::Debug for Cover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cover({} bytes)", self.0.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
}

enum Job {
    /// Another app took over, or the last one closed.
    SessionChanged,
    SongChanged,
    /// Playing, paused, another speed, or a jump to another place in the song.
    PlaybackChanged,
    Press(Button),
}

/// Keeps watching until dropped.
pub struct Media(Worker<Job>);

impl Media {
    /// `changed` runs on a background thread, once at the start and then after every change.
    /// `None` means nothing is playing.
    pub fn watch(changed: impl Fn(Option<Playing>) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("media", move |jobs, inbox| {
            let sessions = Sessions::RequestAsync()?.join()?;
            let events = jobs.clone();
            let token = sessions.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                events.send(Job::SessionChanged);
                Ok(())
            }))?;

            let mut current = Current::find(&sessions, &jobs);
            let mut shown = current.as_mut().and_then(Current::read);
            changed(shown.clone());
            while let Some(batch) = inbox.wait() {
                let mut next = shown.clone();
                if batch.iter().any(|job| matches!(job, Job::SessionChanged)) {
                    current = Current::find(&sessions, &jobs);
                    next = current.as_mut().and_then(Current::read);
                } else if batch.iter().any(|job| matches!(job, Job::SongChanged)) {
                    next = current.as_mut().and_then(Current::read);
                } else if batch.iter().any(|job| matches!(job, Job::PlaybackChanged))
                    && let (Some(current), Some(next)) = (&mut current, &mut next)
                {
                    current.read_playback(next);
                }
                if next != shown {
                    shown = next;
                    changed(shown.clone());
                }
                for job in batch {
                    if let (Job::Press(button), Some(current)) = (job, &current) {
                        current.press(button);
                    }
                }
            }
            let _ = sessions.RemoveCurrentSessionChanged(token);
            Ok(())
        })
        .map(Self)
    }

    pub fn press(&self, button: Button) {
        self.0.send(Job::Press(button));
    }
}

/// The app Windows thinks he would want to control, and our subscriptions to it.
struct Current {
    session: Session,
    song: Option<i64>,
    playback: Option<i64>,
    timeline: Option<i64>,
    tracker: Tracker,
}

impl Current {
    fn find(sessions: &Sessions, jobs: &Jobs<Job>) -> Option<Self> {
        // Windows reports "nothing is playing" as an error.
        let session = sessions.GetCurrentSession().ok()?;
        let events = jobs.clone();
        let song = session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            events.send(Job::SongChanged);
            Ok(())
        }));
        let events = jobs.clone();
        let playback = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            events.send(Job::PlaybackChanged);
            Ok(())
        }));
        let events = jobs.clone();
        let timeline = session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
            events.send(Job::PlaybackChanged);
            Ok(())
        }));
        Some(Self {
            song: song.ok(),
            playback: playback.ok(),
            timeline: timeline.ok(),
            tracker: Tracker::default(),
            session,
        })
    }

    fn read(&mut self) -> Option<Playing> {
        // Fails when the app closes at this very moment. A session change follows.
        let about = self.session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let text = |text: Result<windows::core::HSTRING>| Private(text.unwrap_or_default().to_string_lossy());
        let song = Song { title: text(about.Title()), artist: text(about.Artist()) };
        if song.title.0.is_empty() {
            return None;
        }
        let mut playing = Playing {
            song,
            cover: about.Thumbnail().ok().and_then(|picture| read_cover(&picture).ok().flatten()),
            playing: false,
            progress: None,
            can_go_next: false,
            can_go_previous: false,
            app: self.session.SourceAppUserModelId().unwrap_or_default().to_string_lossy(),
        };
        self.read_playback(&mut playing);
        Some(playing)
    }

    fn read_playback(&mut self, playing: &mut Playing) {
        let Ok(info) = self.session.GetPlaybackInfo() else { return };
        // No speed means normal speed.
        let rate = info.PlaybackRate().and_then(|rate| rate.Value()).unwrap_or(1.0);
        playing.playing = info.PlaybackStatus().is_ok_and(|status| status == Status::Playing);
        if let Ok(controls) = info.Controls() {
            playing.can_go_next = controls.IsNextEnabled().unwrap_or(false);
            playing.can_go_previous = controls.IsPreviousEnabled().unwrap_or(false);
        }
        playing.progress = self.tracker.update(Instant::now(), self.report(rate).ok(), playing.playing);
    }

    fn report(&self, rate: f64) -> Result<Report> {
        let timeline = self.session.GetTimelineProperties()?;
        let start = timeline.StartTime()?.ticks();
        let updated = timeline.LastUpdatedTime()?.ticks();
        Ok(Report {
            position: span(timeline.Position()?.ticks().saturating_sub(start)),
            length: span(timeline.EndTime()?.ticks().saturating_sub(start)),
            rate,
            stamp: updated,
            // Players that never set the time leave it at 0.
            age: (updated > 0).then(|| span(DateTime::now().ticks().saturating_sub(updated))),
        })
    }

    fn press(&self, button: Button) {
        let session = &self.session;
        let accepted = match button {
            Button::Play => session.TryPlayAsync(),
            Button::Pause => session.TryPauseAsync(),
            Button::PlayPause => session.TryTogglePlayPauseAsync(),
            Button::Next => session.TrySkipNextAsync(),
            Button::Previous => session.TrySkipPreviousAsync(),
        }
        .and_then(|answer| answer.join());
        if !matches!(accepted, Ok(true)) {
            log::warn!("the media app did not accept {button:?}");
        }
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        if let Some(token) = self.song {
            let _ = self.session.RemoveMediaPropertiesChanged(token);
        }
        if let Some(token) = self.playback {
            let _ = self.session.RemovePlaybackInfoChanged(token);
        }
        if let Some(token) = self.timeline {
            let _ = self.session.RemoveTimelinePropertiesChanged(token);
        }
    }
}

/// Windows counts time in steps of 100 nanoseconds. Anything negative becomes zero.
fn span(ticks: i64) -> Duration {
    let ticks = ticks.max(0) as u64;
    Duration::from_micros(ticks / 10) + Duration::from_nanos(ticks % 10 * 100)
}

fn read_cover(picture: &IRandomAccessStreamReference) -> Result<Option<Cover>> {
    let stream = picture.OpenReadAsync()?.join()?;
    let size = stream.Size()?;
    if size == 0 || size > BIGGEST_COVER {
        return Ok(None);
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(size as u32)?.join()?;
    let mut bytes = vec![0; loaded as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(Some(Cover(bytes.into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn converts_windows_time() {
        assert_eq!(span(15_000_001), Duration::from_nanos(1_500_000_100));
        assert_eq!(span(-1), Duration::ZERO);
    }

    /// Test programs have no package identity, the same as the real app.
    #[test]
    fn works_for_a_normal_program() {
        let (sender, first) = channel();
        let media = Media::watch(move |playing| {
            let _ = sender.send(playing.is_some());
        })
        .unwrap();
        assert!(first.recv_timeout(Duration::from_secs(20)).is_ok());
        // With nothing playing this must simply do nothing.
        media.press(Button::Pause);
    }
}
