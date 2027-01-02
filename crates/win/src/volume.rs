//! The volume of each app on the default speakers, like the Windows volume mixer.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, PROPERTYKEY, S_OK};
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateExpired, DEVICE_STATE, EDataFlow,
    ERole, IAudioSessionControl, IAudioSessionControl2, IAudioSessionEvents, IAudioSessionEvents_Impl,
    IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, ISimpleAudioVolume, MMDeviceEnumerator, eMultimedia,
    eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{BOOL, GUID, Interface, PCWSTR, PWSTR, Ref, Result, implement_decl};

use crate::worker::{Jobs, Worker};

#[derive(Clone, Debug, PartialEq)]
pub struct AppVolume {
    pub app: App,
    /// From 0 to 1.
    pub level: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum App {
    /// The sounds Windows itself makes.
    System,
    /// The program file, also good for finding its icon.
    Program(PathBuf),
}

impl App {
    /// Such as `Discord`. `None` for Windows' own sounds.
    pub fn name(&self) -> Option<String> {
        match self {
            Self::System => None,
            Self::Program(path) => path.file_stem().map(|name| name.to_string_lossy().into_owned()),
        }
    }
}

enum Job {
    /// The default speakers changed.
    Device,
    /// An app started or stopped using sound.
    Apps,
    Read,
    SetLevel(App, f32),
    SetMuted(App, bool),
}

/// Keeps watching until dropped.
pub struct Volumes(Worker<Job>);

impl Volumes {
    /// `changed` runs on a background thread, once at the start and then after every change. An
    /// app that plays through several programs or sounds at once is one entry.
    pub fn watch(changed: impl Fn(Vec<AppVolume>) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("volumes", move |jobs, inbox| {
            let devices: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
            let news = jobs.clone();
            let events = when_speakers_change(move || news.send(Job::Device));
            unsafe { devices.RegisterEndpointNotificationCallback(&events) }?;

            let mut speakers = Speakers::open(&devices, &jobs);
            let mut sounds = speakers.as_ref().map(|open| open.sounds(&jobs)).unwrap_or_default();
            let mut shown = read(&sounds);
            changed(shown.clone());
            while let Some(batch) = inbox.wait() {
                if batch.iter().any(|job| matches!(job, Job::Device)) {
                    speakers = Speakers::open(&devices, &jobs);
                }
                if batch.iter().any(|job| matches!(job, Job::Device | Job::Apps)) {
                    sounds = speakers.as_ref().map(|open| open.sounds(&jobs)).unwrap_or_default();
                }
                for job in batch {
                    match job {
                        Job::SetLevel(app, level) => set(&sounds, &app, |sound| unsafe {
                            sound.SetMasterVolume(level, std::ptr::null())
                        }),
                        Job::SetMuted(app, muted) => {
                            set(&sounds, &app, |sound| unsafe { sound.SetMute(muted, std::ptr::null()) })
                        }
                        _ => {}
                    }
                }
                let next = read(&sounds);
                if next != shown {
                    shown = next;
                    changed(shown.clone());
                }
            }
            let _ = unsafe { devices.UnregisterEndpointNotificationCallback(&events) };
            Ok(())
        })
        .map(Self)
    }

    /// From 0 to 1. Anything else is pulled back into range.
    pub fn set_level(&self, app: &App, level: f32) {
        if !level.is_nan() {
            self.0.send(Job::SetLevel(app.clone(), level.clamp(0.0, 1.0)));
        }
    }

    pub fn set_muted(&self, app: &App, muted: bool) {
        self.0.send(Job::SetMuted(app.clone(), muted));
    }
}

/// The default speakers, and our subscription to new sounds on them.
struct Speakers {
    manager: IAudioSessionManager2,
    events: IAudioSessionNotification,
}

impl Speakers {
    /// `None` when there are no speakers at all.
    fn open(devices: &IMMDeviceEnumerator, jobs: &Jobs<Job>) -> Option<Self> {
        let events: IAudioSessionNotification = NewSounds(jobs.clone()).into();
        let manager = unsafe {
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
            manager.RegisterSessionNotification(&events).ok()?;
            manager
        };
        Some(Self { manager, events })
    }

    /// Windows only starts reporting new sounds after this list was asked for once.
    fn sounds(&self, jobs: &Jobs<Job>) -> Vec<Sound> {
        let Ok(list) = (unsafe { self.manager.GetSessionEnumerator() }) else { return Vec::new() };
        let count = unsafe { list.GetCount() }.unwrap_or(0);
        (0..count).filter_map(|index| Sound::open(unsafe { list.GetSession(index) }.ok()?, jobs)).collect()
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.events) };
    }
}

/// One sound of one program, and our subscription to it.
struct Sound {
    app: App,
    control: IAudioSessionControl,
    volume: ISimpleAudioVolume,
    events: Option<IAudioSessionEvents>,
}

impl Sound {
    fn open(control: IAudioSessionControl, jobs: &Jobs<Job>) -> Option<Self> {
        let about: IAudioSessionControl2 = control.cast().ok()?;
        let app = unsafe {
            if control.GetState().ok()? == AudioSessionStateExpired {
                return None;
            }
            if about.IsSystemSoundsSession() == S_OK {
                App::System
            } else {
                App::Program(program(about.GetProcessId().ok()?)?)
            }
        };
        let events: IAudioSessionEvents = SoundEvents(jobs.clone()).into();
        let subscribed = unsafe { control.RegisterAudioSessionNotification(&events) }.is_ok();
        Some(Self { app, volume: control.cast().ok()?, control, events: subscribed.then_some(events) })
    }

    fn read(&self) -> Option<AppVolume> {
        let (level, muted) = unsafe { (self.volume.GetMasterVolume().ok()?, self.volume.GetMute().ok()?) };
        Some(AppVolume { app: self.app.clone(), level, muted: muted.as_bool() })
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(events) = &self.events {
            let _ = unsafe { self.control.UnregisterAudioSessionNotification(events) };
        }
    }
}

/// `None` for programs that already closed.
fn program(id: u32) -> Option<PathBuf> {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let read = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let read =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        read
    };
    read.ok()?;
    Some(Path::new(&String::from_utf16_lossy(&path[..length as usize])).to_owned())
}

fn read(sounds: &[Sound]) -> Vec<AppVolume> {
    merge(sounds.iter().filter_map(Sound::read))
}

/// One entry per app: as loud as its loudest sound, and muted only if all of them are.
fn merge(sounds: impl Iterator<Item = AppVolume>) -> Vec<AppVolume> {
    let mut apps: Vec<AppVolume> = Vec::new();
    for sound in sounds {
        match apps.iter_mut().find(|known| known.app == sound.app) {
            Some(known) => {
                known.level = known.level.max(sound.level);
                known.muted &= sound.muted;
            }
            None => apps.push(sound),
        }
    }
    // Windows lists them in no useful order. Its own sounds go last.
    apps.sort_by_cached_key(|entry| (entry.app == App::System, entry.app.name().map(|n| n.to_lowercase())));
    apps
}

fn set(sounds: &[Sound], app: &App, change: impl Fn(&ISimpleAudioVolume) -> Result<()>) {
    for sound in sounds.iter().filter(|sound| sound.app == *app) {
        if let Err(error) = change(&sound.volume) {
            log::warn!("could not change an app's volume: {error}");
        }
    }
}

// Windows calls these from its own threads, and they must return quickly and never unsubscribe
// from inside a call. So they only pass the news on to our thread.

/// Calls back when other speakers become the default.
pub(crate) fn when_speakers_change(call: impl Fn() + Send + Sync + 'static) -> IMMNotificationClient {
    DeviceEvents { call: Box::new(call), all: false }.into()
}

/// Calls back also when speakers come, go or get another name.
pub(crate) fn when_any_speakers_change(call: impl Fn() + Send + Sync + 'static) -> IMMNotificationClient {
    DeviceEvents { call: Box::new(call), all: true }.into()
}

struct DeviceEvents {
    call: Box<dyn Fn() + Send + Sync>,
    all: bool,
}

impl DeviceEvents {
    fn any(&self) -> Result<()> {
        if self.all {
            (self.call)();
        }
        Ok(())
    }
}

implement_decl! { impl DeviceEvents as DeviceEvents_Impl: [IMMNotificationClient] }

impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.any()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.any()
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.any()
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            (self.call)();
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

struct NewSounds(Jobs<Job>);
implement_decl! { impl NewSounds as NewSounds_Impl: [IAudioSessionNotification] }

impl IAudioSessionNotification_Impl for NewSounds_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.0.send(Job::Apps);
        Ok(())
    }
}

struct SoundEvents(Jobs<Job>);
implement_decl! { impl SoundEvents as SoundEvents_Impl: [IAudioSessionEvents] }

impl IAudioSessionEvents_Impl for SoundEvents_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        self.0.send(Job::Read);
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        // Starting and stopping sound happens all the time and changes nothing in the list.
        if state == AudioSessionStateExpired {
            self.0.send(Job::Apps);
        }
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.0.send(Job::Apps);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn sound(app: App, level: f32, muted: bool) -> AppVolume {
        AppVolume { app, level, muted }
    }

    #[test]
    fn an_app_with_several_sounds_is_one_entry() {
        let chat = || App::Program(PathBuf::from(r"C:\Apps\Chat.exe"));
        let game = || App::Program(PathBuf::from(r"C:\Games\arena.exe"));
        let sounds = [
            sound(App::System, 1.0, false),
            sound(chat(), 0.2, true),
            sound(game(), 0.5, false),
            sound(chat(), 0.8, false),
        ];
        let expected = [sound(game(), 0.5, false), sound(chat(), 0.8, false), sound(App::System, 1.0, false)];
        assert_eq!(merge(sounds.into_iter()), expected);
        assert_eq!(chat().name().as_deref(), Some("Chat"));
    }

    #[test]
    fn finds_our_own_program_file() {
        let path = program(std::process::id()).unwrap();
        assert_eq!(path.file_name(), std::env::current_exe().unwrap().file_name());
    }

    /// Also has to work on a computer without speakers, such as the build machine.
    #[test]
    fn reports_once_at_the_start() {
        let (sender, first) = channel();
        let volumes = Volumes::watch(move |apps| {
            let _ = sender.send(apps);
        })
        .unwrap();
        assert!(first.recv_timeout(Duration::from_secs(20)).is_ok());
        volumes.set_level(&App::Program("nobody.exe".into()), 2.0);
    }
}
