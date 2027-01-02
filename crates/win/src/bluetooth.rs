//! Paired Bluetooth devices: which are connected, their batteries, and connecting headphones.
//!
//! Windows has no function for connecting a device. Only the driver for Bluetooth sound takes such
//! a request, which is what the settings of Windows use too. Mice, keyboards, controllers and
//! phones connect by themselves.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use cd_core::lists::{Attempt, Device, Trying};
use cd_core::live::batteries::paired;
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceWatcher};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{E_FAIL, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_UNPLUGGED, IDeviceTopology, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, eAll,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_ONESHOT_DISCONNECT,
    KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET, KSPROPSETID_BtAudio,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, HSTRING, Result};

use crate::live::batteries::entries;
use crate::worker::{Jobs, Worker};

/// Headphones that are off never answer.
const PATIENCE: Duration = Duration::from_secs(12);
/// The list that has the batteries is a little behind the events.
const LATER: Duration = Duration::from_millis(800);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Devices {
    /// `None` until they were looked up.
    pub all: Option<Vec<Device>>,
    pub attempt: Option<Attempt<u128>>,
}

enum Job {
    Read,
    Connect(u128, bool),
}

/// Keeps watching until dropped. Only needed while the list is open.
pub struct Bluetooth(Worker<Job>);

impl Bluetooth {
    /// `changed` runs on a background thread: once soon, and after every change.
    pub fn watch(changed: impl Fn(Devices) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("bluetooth", move |jobs, inbox| {
            let _watching = [
                BluetoothDevice::GetDeviceSelectorFromPairingState(true),
                BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
            ]
            .map(|which| which.and_then(|which| Watching::start(&which, &jobs)))
            .map(|started| started.inspect_err(|error| log::warn!("cannot watch Bluetooth: {error}")).ok());
            let mut trying = Trying::default();
            let mut sound = sound_drivers().unwrap_or_default();
            let mut shown = Devices::default();
            let mut later = None;
            loop {
                let all = paired(&entries(), |device| sound.contains_key(&device));
                trying.check(Instant::now(), |id| all.iter().any(|one| one.id == *id && one.connected));
                let now = Devices { all: Some(all), attempt: trying.attempt().cloned() };
                if now != shown {
                    shown = now;
                    changed(shown.clone());
                }
                let next = [trying.until(), later].into_iter().flatten().min();
                let batch = match next {
                    Some(at) => inbox.wait_for(at.saturating_duration_since(Instant::now())),
                    None => inbox.wait(),
                };
                let Some(batch) = batch else { return Ok(()) };
                let now = Instant::now();
                later = if batch.is_empty() { later.filter(|at| *at > now) } else { Some(now + LATER) };
                sound = sound_drivers().unwrap_or_default();
                for job in batch {
                    let Job::Connect(device, on) = job else { continue };
                    trying.begin(now, device, on, PATIENCE);
                    shown.attempt = trying.attempt().cloned();
                    changed(shown.clone());
                    let drivers = sound.get(&device).map_or(&[][..], Vec::as_slice);
                    if let Err(error) = connect(drivers, on) {
                        log::warn!(
                            "a Bluetooth device could not be {}: {error}",
                            if on { "connected" } else { "disconnected" }
                        );
                        trying.fail();
                    }
                }
            }
        })
        .map(Self)
    }

    /// Only for a device that `can_connect`.
    pub fn connect(&self, device: u128, on: bool) {
        self.0.send(Job::Connect(device, on));
    }
}

/// Says when a paired device comes, goes, connects or disconnects.
struct Watching(DeviceWatcher);

impl Watching {
    fn start(which: &HSTRING, jobs: &Jobs<Job>) -> Result<Self> {
        let properties: windows::Foundation::Collections::IIterable<HSTRING> =
            vec![HSTRING::from("System.Devices.Aep.IsConnected")].into();
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            which,
            &properties,
            DeviceInformationKind::AssociationEndpoint,
        )?;
        let tell = || {
            let jobs = jobs.clone();
            move || {
                jobs.send(Job::Read);
                Ok(())
            }
        };
        let (added, updated, removed) = (tell(), tell(), tell());
        watcher.Added(&TypedEventHandler::new(move |_, _| added()))?;
        watcher.Updated(&TypedEventHandler::new(move |_, _| updated()))?;
        watcher.Removed(&TypedEventHandler::new(move |_, _| removed()))?;
        watcher.Start()?;
        Ok(Self(watcher))
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let _ = self.0.Stop();
    }
}

fn property(group: u128, pid: u32) -> PROPERTYKEY {
    PROPERTYKEY { fmtid: GUID::from_u128(group), pid }
}

/// The drivers that can connect a device, for each device that plays or records sound. The device
/// has the same number as in the list of batteries.
fn sound_drivers() -> Result<BTreeMap<u128, Vec<HSTRING>>> {
    let mut drivers: BTreeMap<u128, Vec<HSTRING>> = BTreeMap::new();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        // Headphones that are not connected count as unplugged.
        let states = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0);
        let found = devices.EnumAudioEndpoints(eAll, states)?;
        for index in 0..found.GetCount()? {
            let Ok(Some((device, driver))) = found.Item(index).and_then(|one| driver_of(&one)) else {
                continue;
            };
            let known = drivers.entry(device).or_default();
            if !known.contains(&driver) {
                known.push(driver);
            }
        }
    }
    Ok(drivers)
}

/// The number of the device behind a sound output, and its driver. `None` if it is not Bluetooth.
unsafe fn driver_of(output: &IMMDevice) -> Result<Option<(u128, HSTRING)>> {
    unsafe {
        let container = property(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c, 2);
        let value = output.OpenPropertyStore(STGM_READ)?.GetValue(&container)?;
        let device = number(&PropVariantToGUID(&value)?);
        let topology: IDeviceTopology = output.Activate(CLSCTX_ALL, None)?;
        let id = topology.GetConnector(0)?.GetDeviceIdConnectedTo()?;
        let driver = id.to_hstring();
        CoTaskMemFree(Some(id.0.cast()));
        let bluetooth = driver.to_string_lossy().to_ascii_lowercase().contains("bth");
        Ok(bluetooth.then_some((device, driver)))
    }
}

/// Like `Entry::device`, which is made from the bytes as they are in memory.
fn number(id: &GUID) -> u128 {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&id.data1.to_le_bytes());
    bytes[4..6].copy_from_slice(&id.data2.to_le_bytes());
    bytes[6..8].copy_from_slice(&id.data3.to_le_bytes());
    bytes[8..].copy_from_slice(&id.data4);
    u128::from_le_bytes(bytes)
}

/// Music and calls have a driver each. One that answers is enough.
fn connect(drivers: &[HSTRING], on: bool) -> Result<()> {
    let devices: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let what = if on { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let property = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: what.0 as u32,
                Flags: KSPROPERTY_TYPE_GET,
            },
        },
    };
    let mut result = Err(E_FAIL.into());
    for driver in drivers {
        let asked = unsafe {
            devices.GetDevice(driver).and_then(|driver| {
                let control: IKsControl = driver.Activate(CLSCTX_ALL, None)?;
                let size = size_of::<KSIDENTIFIER>() as u32;
                control.KsProperty(&property, size, std::ptr::null_mut(), 0, &mut 0)
            })
        };
        if result.is_err() {
            result = asked;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_device_has_one_number_everywhere() {
        let id = GUID::from_u128(0x01020304_0506_0708_090a_0b0c0d0e0f10);
        let in_memory: [u8; 16] = unsafe { std::mem::transmute(id) };
        assert_eq!(number(&id), u128::from_le_bytes(in_memory));
    }

    /// Also has to work on a computer without Bluetooth, such as the build machine.
    #[test]
    fn reports_soon_and_survives_a_wrong_device() {
        let (sender, news) = channel();
        let list = Bluetooth::watch(move |now| {
            let _ = sender.send(now);
        })
        .unwrap();
        assert!(news.recv_timeout(Duration::from_secs(20)).unwrap().all.is_some());
        list.connect(1, true);
        let end = Instant::now() + Duration::from_secs(20);
        while !news.recv_timeout(end - Instant::now()).unwrap().attempt.is_some_and(|it| it.failed) {}
    }
}
