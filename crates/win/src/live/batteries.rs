//! The battery of the PC, and those of Bluetooth devices that Windows shows in its own settings.

use std::ffi::c_void;
use std::time::Duration;

use cd_core::live::Update;
use cd_core::live::batteries::{Battery, Entry, bluetooth, built_in};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_Get_DevNode_PropertyW, CM_Get_Device_ID_List_SizeW,
    CM_Get_Device_ID_ListW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPROP_TYPE_BOOLEAN, DEVPROP_TYPE_BYTE, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING, DEVPROP_TYPE_UINT32,
    DEVPROPTYPE,
};
use windows::Win32::Foundation::{DEVPROPKEY, HANDLE};
use windows::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GetSystemPowerStatus, HPOWERNOTIFY, PowerSettingRegisterNotification,
    PowerSettingUnregisterNotification, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING};
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK;
use windows::core::{GUID, HSTRING, PCWSTR, w};

use super::Changed;
use crate::worker::Worker;

/// Windows has no event for the battery of a Bluetooth device. Looking takes a few milliseconds.
const EVERY: Duration = Duration::from_secs(30);

pub fn start(changed: Changed) -> std::io::Result<Worker<()>> {
    Worker::start("batteries", move |jobs, inbox| {
        let _events = [GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING].map(|setting| {
            PowerEvent::watch(&setting, {
                let jobs = jobs.clone();
                move || jobs.send(())
            })
        });
        let mut shown = None;
        loop {
            let now = read();
            if shown.as_ref() != Some(&now) {
                shown = Some(now.clone());
                changed(Update::Batteries(now));
            }
            if inbox.wait_for(EVERY).is_none() {
                return Ok(());
            }
        }
    })
}

fn read() -> Vec<Battery> {
    let mut status = SYSTEM_POWER_STATUS::default();
    let known = unsafe { GetSystemPowerStatus(&mut status) }.is_ok();
    let own = known.then(|| built_in(status.BatteryFlag, status.BatteryLifePercent)).flatten();
    own.into_iter().chain(bluetooth(&entries())).collect()
}

type Callback = Box<dyn Fn() + Send + Sync>;

/// Tells us at once about the charger or about each percent of the PC's own battery. Windows also
/// calls once at the start.
pub(crate) struct PowerEvent(Option<HPOWERNOTIFY>);

impl PowerEvent {
    pub fn watch(setting: &GUID, call: impl Fn() + Send + Sync + 'static) -> Self {
        // These few bytes are never given back, because Windows does not say whether its last
        // call is over.
        let call: Callback = Box::new(call);
        let call: &'static Callback = Box::leak(Box::new(call));
        let subscribe = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_changed),
            Context: (&raw const *call).cast_mut().cast(),
        }));
        let recipient = HANDLE((&raw mut *subscribe).cast());
        let mut handle = std::ptr::null_mut();
        let result = unsafe {
            PowerSettingRegisterNotification(setting, DEVICE_NOTIFY_CALLBACK, recipient, &mut handle)
        };
        if let Err(error) = result.ok() {
            log::warn!("will notice the charger late: {error}");
            return Self(None);
        }
        Self(Some(HPOWERNOTIFY(handle as isize)))
    }
}

impl Drop for PowerEvent {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            let _ = unsafe { PowerSettingUnregisterNotification(handle) };
        }
    }
}

unsafe extern "system" fn power_changed(context: *const c_void, _: u32, _: *const c_void) -> u32 {
    unsafe { (*context.cast::<Callback>())() };
    0
}

const fn key(group: u128, pid: u32) -> DEVPROPKEY {
    DEVPROPKEY { fmtid: GUID::from_u128(group), pid }
}

const NAME: DEVPROPKEY = key(0xb725f130_47ef_101a_a5f1_02608c9eebac, 10);
/// The same for everything that is in one case.
const CONTAINER: DEVPROPKEY = key(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c, 2);
// Windows' own settings use these three, but Microsoft does not describe them.
const BATTERY: DEVPROPKEY = key(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5, 2);
const CONNECTED: DEVPROPKEY = key(0x83da6326_97a6_4088_9453_a1923f573b29, 15);
const CLASS: DEVPROPKEY = key(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a, 10);

/// Everything Windows knows about paired Bluetooth devices.
pub(crate) fn entries() -> Vec<Entry> {
    [w!("BTHENUM"), w!("BTHLE"), w!("BTHLEDEVICE"), w!("BTHHFENUM")]
        .into_iter()
        .flat_map(ids)
        .filter_map(|id| entry(&id))
        .collect()
}

/// The ids of all devices of one kind.
fn ids(kind: PCWSTR) -> Vec<String> {
    let mut length = 0;
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR;
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut length, kind, flags) } != CR_SUCCESS {
        return vec![];
    }
    let mut list = vec![0; length as usize];
    if list.is_empty() || unsafe { CM_Get_Device_ID_ListW(kind, &mut list, flags) } != CR_SUCCESS {
        return vec![];
    }
    list.split(|unit| *unit == 0).filter(|id| !id.is_empty()).map(String::from_utf16_lossy).collect()
}

fn entry(id: &str) -> Option<Entry> {
    let mut node = 0;
    // Fails for what is not there any more.
    let found = unsafe { CM_Locate_DevNodeW(&mut node, &HSTRING::from(id), CM_LOCATE_DEVNODE_NORMAL) };
    if found != CR_SUCCESS {
        return None;
    }
    let container = property(node, &CONTAINER, DEVPROP_TYPE_GUID)?;
    Some(Entry {
        // Only compared with each other, so the order of the bytes does not matter.
        device: u128::from_le_bytes(container.try_into().ok()?),
        main: id.split('\\').nth(1).is_some_and(|part| part.to_ascii_uppercase().starts_with("DEV_")),
        name: property(node, &NAME, DEVPROP_TYPE_STRING).map(text).filter(|name| !name.is_empty()),
        connected: property(node, &CONNECTED, DEVPROP_TYPE_BOOLEAN).is_some_and(|yes| yes != [0]),
        class: property(node, &CLASS, DEVPROP_TYPE_UINT32)
            .and_then(|class| Some(u32::from_le_bytes(class.try_into().ok()?))),
        percent: property(node, &BATTERY, DEVPROP_TYPE_BYTE).and_then(|percent| percent.first().copied()),
    })
}

fn property(node: u32, key: &DEVPROPKEY, kind: DEVPROPTYPE) -> Option<Vec<u8>> {
    let mut value = vec![0; 1024];
    let mut size = value.len() as u32;
    let mut found = DEVPROPTYPE::default();
    let result =
        unsafe { CM_Get_DevNode_PropertyW(node, key, &mut found, Some(value.as_mut_ptr()), &mut size, 0) };
    if result != CR_SUCCESS || found != kind {
        return None;
    }
    value.truncate(size as usize);
    Some(value)
}

fn text(bytes: Vec<u8>) -> String {
    let units: Vec<u16> = bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned()
}
