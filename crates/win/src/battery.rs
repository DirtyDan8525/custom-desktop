//! The battery of the PC itself. Windows says when it changes, so this sleeps in between.

use cd_core::live::batteries::{Battery, built_in};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING};

use crate::live::batteries::PowerEvent;
use crate::worker::Worker;

/// Keeps watching until dropped.
pub struct BatteryWatch(#[allow(dead_code)] Worker<()>);

impl BatteryWatch {
    /// `changed` runs on a background thread: once at the start and then after every change.
    /// `None` on a PC without a battery.
    pub fn start(changed: impl Fn(Option<Battery>) + Send + 'static) -> std::io::Result<Self> {
        Worker::start("battery", move |jobs, inbox| {
            let _events = [GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING].map(|setting| {
                let jobs = jobs.clone();
                PowerEvent::watch(&setting, move || jobs.send(()))
            });
            let mut shown = read();
            changed(shown.clone());
            while inbox.wait().is_some() {
                let now = read();
                if now != shown {
                    shown = now;
                    changed(shown.clone());
                }
            }
            Ok(())
        })
        .map(Self)
    }
}

pub(crate) fn read() -> Option<Battery> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    built_in(status.BatteryFlag, status.BatteryLifePercent)
}
