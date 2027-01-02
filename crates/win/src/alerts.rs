//! Listens for what the pop-ups tell about: the volume, Bluetooth devices, the charger and the
//! battery. `cd_core::alerts` decides what is news. Windows calls us, so nothing runs in between.

use std::time::{Duration, Instant};

use cd_core::alerts::{Alert, Alerts as Rules, Power};
use cd_core::live::batteries::{built_in, connected};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceWatcher};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING};
use windows::core::{HSTRING, Result, implement_decl};
use windows_collections::IIterable;

use crate::live::batteries::{PowerEvent, entries};
use crate::volume::when_speakers_change;
use crate::worker::{Jobs, Worker};

/// When to look at the Bluetooth devices after Windows said that one changed. Its list is a little
/// behind, and many headsets tell their battery only after some seconds, which has no event.
const LOOKS: [Duration; 4] =
    [Duration::from_millis(300), Duration::from_secs(2), Duration::from_secs(6), Duration::from_secs(12)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    /// The default speakers changed.
    Speakers,
    Volume,
    Power,
    Bluetooth,
}

/// Listens until dropped.
pub struct Alerts(#[allow(dead_code, reason = "stops when dropped")] Worker<Job>);

impl Alerts {
    /// `news` runs on a background thread. Changes that our own app makes are told too.
    pub fn watch(news: impl Fn(Alert) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("alerts", move |jobs, inbox| {
            let devices: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
            let send = |job| {
                let jobs = jobs.clone();
                move || jobs.send(job)
            };
            let events = when_speakers_change(send(Job::Speakers));
            unsafe { devices.RegisterEndpointNotificationCallback(&events) }?;
            let _power = [GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING]
                .map(|setting| PowerEvent::watch(&setting, send(Job::Power)));
            let _bluetooth = Bluetooth::watch(&jobs);

            // What is so already is not news.
            let mut rules = Rules::default();
            let mut speakers = Speakers::open(&devices, &jobs);
            let tell = |alert: Option<Alert>| alert.into_iter().for_each(&news);
            tell(speakers.as_ref().and_then(|open| open.read(&mut rules)));
            tell(power().and_then(|now| rules.power(now)));
            rules.devices(&connected(&entries()), Instant::now());

            let mut looks: Vec<Instant> = vec![];
            loop {
                let batch = match looks.first() {
                    Some(next) => inbox.wait_for(next.saturating_duration_since(Instant::now())),
                    None => inbox.wait(),
                };
                let Some(batch) = batch else { break };
                if batch.contains(&Job::Speakers) {
                    rules.other_speakers();
                    speakers = Speakers::open(&devices, &jobs);
                }
                if batch.contains(&Job::Speakers) || batch.contains(&Job::Volume) {
                    tell(speakers.as_ref().and_then(|open| open.read(&mut rules)));
                }
                if batch.contains(&Job::Power) {
                    tell(power().and_then(|now| rules.power(now)));
                }
                let now = Instant::now();
                if looks.first().is_some_and(|next| *next <= now) {
                    looks.retain(|look| *look > now);
                    rules.devices(&connected(&entries()), now).into_iter().for_each(&news);
                }
                if batch.contains(&Job::Bluetooth) {
                    // Keeps the next look, or a device that never stops talking would delay it forever.
                    looks.truncate(1);
                    looks.extend(LOOKS.map(|after| now + after));
                    looks.sort();
                }
            }
            let _ = unsafe { devices.UnregisterEndpointNotificationCallback(&events) };
            Ok(())
        })
        .map(Self)
    }
}

fn power() -> Option<Power> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    let battery = built_in(status.BatteryFlag, status.BatteryLifePercent);
    // 255 means that Windows does not know, such as on some desktop PCs.
    Some(Power { plugged_in: status.ACLineStatus != 0, percent: battery.map(|battery| battery.percent) })
}

/// The volume of the default speakers, and our subscription to it.
struct Speakers {
    volume: IAudioEndpointVolume,
    events: IAudioEndpointVolumeCallback,
}

impl Speakers {
    /// `None` when there are no speakers at all.
    fn open(devices: &IMMDeviceEnumerator, jobs: &Jobs<Job>) -> Option<Self> {
        let events: IAudioEndpointVolumeCallback = VolumeEvents(jobs.clone()).into();
        unsafe {
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            volume.RegisterControlChangeNotify(&events).ok()?;
            Some(Self { volume, events })
        }
    }

    fn read(&self, rules: &mut Rules) -> Option<Alert> {
        let (level, muted) =
            unsafe { (self.volume.GetMasterVolumeLevelScalar().ok()?, self.volume.GetMute().ok()?) };
        rules.volume(level, muted.as_bool())
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.events) };
    }
}

struct VolumeEvents(Jobs<Job>);
implement_decl! { impl VolumeEvents as VolumeEvents_Impl: [IAudioEndpointVolumeCallback] }

impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0.send(Job::Volume);
        Ok(())
    }
}

/// Tells when a paired device connects or disconnects. Does not search for new devices.
struct Bluetooth(Vec<DeviceWatcher>);

impl Bluetooth {
    fn watch(jobs: &Jobs<Job>) -> Self {
        let filters = [
            BluetoothDevice::GetDeviceSelectorFromPairingState(true),
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
        ];
        let watch = |filter: Result<HSTRING>| match filter.and_then(|filter| start(&filter, jobs)) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                log::warn!("will not notice Bluetooth devices connecting: {error}");
                None
            }
        };
        Self(filters.into_iter().filter_map(watch).collect())
    }
}

fn start(filter: &HSTRING, jobs: &Jobs<Job>) -> Result<DeviceWatcher> {
    let also: IIterable<HSTRING> = vec![HSTRING::from("System.Devices.Aep.IsConnected")].into();
    let kind = DeviceInformationKind::AssociationEndpoint;
    let watcher =
        DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(filter, &also, kind)?;
    // Windows only tells about changes when somebody listens to all three.
    let [added, updated, removed] = [jobs.clone(), jobs.clone(), jobs.clone()];
    watcher.Added(&TypedEventHandler::new(move |_, _| {
        added.send(Job::Bluetooth);
        Ok(())
    }))?;
    watcher.Updated(&TypedEventHandler::new(move |_, _| {
        updated.send(Job::Bluetooth);
        Ok(())
    }))?;
    watcher.Removed(&TypedEventHandler::new(move |_, _| {
        removed.send(Job::Bluetooth);
        Ok(())
    }))?;
    watcher.Start()?;
    Ok(watcher)
}

impl Drop for Bluetooth {
    fn drop(&mut self) {
        for watcher in &self.0 {
            let _ = watcher.Stop();
        }
    }
}
