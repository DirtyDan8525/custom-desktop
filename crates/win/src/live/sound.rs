//! Listens to what the speakers play, for the music visualizer. Nothing is kept or sent anywhere:
//! the sound becomes a few bars and is gone.
//!
//! Listening keeps the PC awake and costs a little, so it only happens while something plays. In
//! between, one cheap question now and then is enough: how loud are the speakers?

use std::time::{Duration, Instant};

use cd_core::live::Update;
use cd_core::live::sound::{BARS, SILENCE, Spectrum, mono};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SESSIONFLAGS_DISPLAY_HIDE, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::Result;

use super::Changed;
use crate::volume::DeviceEvents;
use crate::worker::{Inbox, Worker};

/// How often to ask whether something plays.
const QUIET: Duration = Duration::from_millis(300);
/// After a mistake, such as a game that keeps the speakers for itself.
const TROUBLE: Duration = Duration::from_secs(5);
/// The time between two pictures.
const TICK: Duration = Duration::from_millis(30);
/// Longer than the pause between two songs.
const PATIENCE: Duration = Duration::from_secs(5);

pub fn start(changed: Changed) -> std::io::Result<Worker<()>> {
    Worker::start("sound", move |jobs, inbox| {
        let devices: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
        let events: IMMNotificationClient = DeviceEvents(Box::new(move || jobs.send(()))).into();
        unsafe { devices.RegisterEndpointNotificationCallback(&events) }?;
        changed(Update::Sound(vec![0.0; BARS]));
        watch(&devices, &inbox, &changed);
        let _ = unsafe { devices.UnregisterEndpointNotificationCallback(&events) };
        Ok(())
    })
}

/// Why listening ended.
enum End {
    Quiet,
    OtherSpeakers,
    Stop,
}

fn watch(devices: &IMMDeviceEnumerator, inbox: &Inbox<()>, changed: &Changed) {
    let mut speakers = Speakers::open(devices);
    let mut pause = QUIET;
    let mut complained = false;
    loop {
        // Without speakers there is nothing to do until Windows reports some.
        let news = if speakers.is_some() { inbox.wait_for(pause) } else { inbox.wait() };
        let Some(news) = news else { return };
        if !news.is_empty() {
            speakers = Speakers::open(devices);
        }
        pause = QUIET;
        let Some(open) = speakers.as_ref().filter(|open| open.plays()) else { continue };
        match open.listen(inbox, changed) {
            Ok(End::Stop) => return,
            Ok(End::Quiet) => complained = false,
            Ok(End::OtherSpeakers) => speakers = Speakers::open(devices),
            Err(error) => {
                if !complained {
                    log::warn!("cannot listen to the speakers right now: {error}");
                }
                complained = true;
                pause = TROUBLE;
                // Another sound format, for example, makes the old ones useless.
                speakers = Speakers::open(devices);
            }
        }
        // Whatever happened, the bars must not freeze halfway.
        changed(Update::Sound(vec![0.0; BARS]));
    }
}

struct Speakers {
    device: IMMDevice,
    meter: IAudioMeterInformation,
}

impl Speakers {
    /// `None` when there are no speakers at all.
    fn open(devices: &IMMDeviceEnumerator) -> Option<Self> {
        let device = unsafe { devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }.ok()?;
        let meter = unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;
        Some(Self { device, meter })
    }

    fn plays(&self) -> bool {
        unsafe { self.meter.GetPeakValue() }.is_ok_and(|peak| peak > SILENCE)
    }

    fn listen(&self, inbox: &Inbox<()>, changed: &Changed) -> Result<End> {
        let stream = Stream::open(&self.device)?;
        let mut spectrum = Spectrum::new(stream.rate);
        let mut samples = vec![];
        let mut shown = vec![0.0; BARS];
        let mut last = Instant::now();
        let (mut last_packet, mut last_sound) = (last, last);
        loop {
            match inbox.wait_for(TICK) {
                None => return Ok(End::Stop),
                Some(news) if !news.is_empty() => return Ok(End::OtherSpeakers),
                Some(_) => {}
            }
            let now = Instant::now();
            let seconds = (now - last).as_secs_f32().min(0.25);
            last = now;

            samples.clear();
            stream.read(&mut samples)?;
            if !samples.is_empty() {
                last_packet = now;
            } else if now - last_packet > 3 * TICK {
                // Windows sends nothing at all when no program plays. That is silence too.
                samples.resize((seconds * stream.rate as f32) as usize, 0.0);
            }
            if samples.iter().any(|sample| sample.abs() > SILENCE) {
                last_sound = now;
            }
            spectrum.add(samples.iter().copied());
            let levels = spectrum.step(seconds);
            if levels != shown {
                shown.copy_from_slice(levels);
                changed(Update::Sound(shown.clone()));
            }
            if now - last_sound > PATIENCE {
                return Ok(End::Quiet);
            }
        }
    }
}

/// A copy of what goes to the speakers. Ends when dropped.
struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    rate: u32,
}

impl Stream {
    fn open(device: &IMMDevice) -> Result<Self> {
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let about = *format;
            // Hidden, or the volume mixer of Windows would list us as a program that plays.
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_SESSIONFLAGS_DISPLAY_HIDE;
            let ready = if is_float(format) {
                // Room for a fifth of a second, in steps of 100 nanoseconds.
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, format, None)
            } else {
                Err(windows::Win32::Foundation::E_NOTIMPL.into())
            };
            CoTaskMemFree(Some(format.cast()));
            ready?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture, channels: about.nChannels.into(), rate: about.nSamplesPerSec })
        }
    }

    /// Everything since the last time.
    fn read(&self, samples: &mut Vec<f32>) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    samples.resize(samples.len() + frames as usize, 0.0);
                } else {
                    let count = frames as usize * self.channels;
                    mono(std::slice::from_raw_parts(data.cast::<f32>(), count), self.channels, samples);
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// Whether each sample is an `f32`, which is what Windows mixes in.
unsafe fn is_float(format: *const WAVEFORMATEX) -> bool {
    const FLOAT: u16 = 3;
    const EXTENSIBLE: u16 = 0xfffe;
    let about = unsafe { *format };
    let (tag, bits, extra) = (about.wFormatTag, about.wBitsPerSample, about.cbSize);
    let kind = if tag == EXTENSIBLE && extra >= 22 {
        let more = unsafe { *format.cast::<WAVEFORMATEXTENSIBLE>() };
        let kind = more.SubFormat;
        kind.data1
    } else {
        tag.into()
    };
    kind == u32::from(FLOAT) && bits == 32
}
