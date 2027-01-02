//! Small pop-ups for what happens to the PC: the volume, Bluetooth devices, the charger and a low
//! battery. This decides what is news. `cd_win::alerts` tells what Windows says.
//!
//! The first report of everything is only remembered, so starting the app shows nothing.

use std::time::{Duration, Instant};

use crate::live::batteries::Device;

/// Tell about the battery when it goes down to these.
const LOW: [u8; 3] = [20, 10, 5];
/// A device that comes back this soon only lost its connection for a moment.
const FLICKER: Duration = Duration::from_secs(20);
/// Many devices tell their battery a little after connecting. Later than this is not news.
const BATTERY_WITHIN: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
pub enum Alert {
    /// From 0 to 1.
    Volume {
        level: f32,
        muted: bool,
    },
    /// Comes a second time with the same `id` when the battery is known later. Update the pop-up
    /// if it is still there.
    Connected(Device),
    /// `percent` is `None` on a PC that does not know it.
    Charger {
        plugged_in: bool,
        percent: Option<u8>,
    },
    LowBattery {
        percent: u8,
    },
}

impl Alert {
    /// The two lines of the pop-up. The volume is drawn instead.
    pub fn words(&self) -> (String, String) {
        let percent = |percent: &Option<u8>| percent.map_or(String::new(), |percent| format!("{percent}%"));
        match self {
            Self::Volume { .. } => Default::default(),
            Self::Connected(device) => {
                let battery = device.percent.map_or(String::new(), |percent| format!(", {percent}%"));
                (device.name.clone(), format!("Connected{battery}"))
            }
            Self::Charger { plugged_in: true, percent: level } => ("Charging".into(), percent(level)),
            Self::Charger { percent: level, .. } => ("On battery".into(), percent(level)),
            Self::LowBattery { percent } => ("Battery is low".into(), format!("{percent}% left")),
        }
    }

    /// Whether this is only a newer word about the same thing.
    pub fn continues(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Connected(new), Self::Connected(old)) => new.id == old.id,
            (
                Self::LowBattery { .. } | Self::Charger { .. },
                Self::LowBattery { .. } | Self::Charger { .. },
            ) => true,
            (Self::Volume { .. }, Self::Volume { .. }) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    pub plugged_in: bool,
    pub percent: Option<u8>,
}

#[derive(Debug)]
struct Seen {
    id: u128,
    since: Instant,
    /// `None` while it is connected.
    gone: Option<Instant>,
    knows_battery: bool,
}

#[derive(Debug, Default)]
pub struct Alerts {
    volume: Option<(f32, bool)>,
    power: Option<Power>,
    /// The lowest step of `LOW` that was told already.
    told: Option<u8>,
    devices: Option<Vec<Seen>>,
}

impl Alerts {
    pub fn volume(&mut self, level: f32, muted: bool) -> Option<Alert> {
        let old = self.volume.replace((level, muted))?;
        // Windows also reports changes too small to hear or see.
        let same = old.1 == muted && (old.0 - level).abs() < 0.004;
        if same {
            self.volume = Some(old);
            return None;
        }
        Some(Alert::Volume { level, muted })
    }

    /// Other speakers have their own volume. Nobody changed anything.
    pub fn other_speakers(&mut self) {
        self.volume = None;
    }

    pub fn power(&mut self, now: Power) -> Option<Alert> {
        let old = self.power.replace(now);
        if old.is_some_and(|old| old.plugged_in != now.plugged_in) {
            // Shows the percentage too, so a low battery is not news right after it.
            self.told = if now.plugged_in { None } else { now.percent.and_then(step) };
            return Some(Alert::Charger { plugged_in: now.plugged_in, percent: now.percent });
        }
        let percent = now.percent.filter(|_| !now.plugged_in)?;
        let step = step(percent)?;
        if self.told.is_some_and(|told| told <= step) {
            return None;
        }
        self.told = Some(step);
        Some(Alert::LowBattery { percent })
    }

    /// Everything that is connected right now.
    pub fn devices(&mut self, connected: &[Device], now: Instant) -> Vec<Alert> {
        let first = self.devices.is_none();
        let seen = self.devices.get_or_insert_default();
        for known in seen.iter_mut().filter(|known| known.gone.is_none()) {
            if !connected.iter().any(|device| device.id == known.id) {
                known.gone = Some(now);
            }
        }
        seen.retain(|known| known.gone.is_none_or(|gone| now.saturating_duration_since(gone) < FLICKER));

        let mut alerts = vec![];
        for device in connected {
            let knows_battery = device.percent.is_some();
            match seen.iter_mut().find(|known| known.id == device.id) {
                Some(known) => {
                    known.gone = None;
                    let fresh = now.saturating_duration_since(known.since) < BATTERY_WITHIN;
                    if knows_battery && !known.knows_battery && fresh && !first {
                        alerts.push(Alert::Connected(device.clone()));
                    }
                    known.knows_battery |= knows_battery;
                }
                None => {
                    // One that was there from the start counts as knowing, so it stays quiet.
                    seen.push(Seen {
                        id: device.id,
                        since: now,
                        gone: None,
                        knows_battery: knows_battery || first,
                    });
                    if !first {
                        alerts.push(Alert::Connected(device.clone()));
                    }
                }
            }
        }
        alerts
    }
}

/// The lowest step that is reached.
fn step(percent: u8) -> Option<u8> {
    LOW.into_iter().rev().find(|step| percent <= *step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume() {
        let mut alerts = Alerts::default();
        assert_eq!(alerts.volume(0.5, false), None);
        assert_eq!(alerts.volume(0.5, false), None);
        assert_eq!(alerts.volume(0.52, false), Some(Alert::Volume { level: 0.52, muted: false }));
        assert_eq!(alerts.volume(0.52, true), Some(Alert::Volume { level: 0.52, muted: true }));
        alerts.other_speakers();
        assert_eq!(alerts.volume(0.1, false), None);
    }

    #[test]
    fn many_tiny_changes_add_up() {
        let mut alerts = Alerts::default();
        alerts.volume(0.5, false);
        assert_eq!(alerts.volume(0.503, false), None);
        assert!(alerts.volume(0.506, false).is_some());
    }

    #[test]
    fn a_low_battery_is_told_once_per_step() {
        let mut alerts = Alerts::default();
        let mut told = vec![];
        for percent in [25, 21, 20, 19, 20, 21, 19, 10, 9, 5, 1] {
            if let Some(alert) = alerts.power(Power { plugged_in: false, percent: Some(percent) }) {
                told.push(alert);
            }
        }
        assert_eq!(told, [20, 10, 5].map(|percent| Alert::LowBattery { percent }));
    }

    #[test]
    fn the_charger() {
        let mut alerts = Alerts::default();
        let mut power = |plugged_in, percent| alerts.power(Power { plugged_in, percent: Some(percent) });
        // Already low when the app starts.
        assert_eq!(power(false, 15), Some(Alert::LowBattery { percent: 15 }));
        assert_eq!(power(true, 15), Some(Alert::Charger { plugged_in: true, percent: Some(15) }));
        assert_eq!(power(true, 16), None);
        assert_eq!(power(false, 16), Some(Alert::Charger { plugged_in: false, percent: Some(16) }));
        assert_eq!(power(false, 15), None);
        assert_eq!(power(false, 10), Some(Alert::LowBattery { percent: 10 }));
        let mut desktop = Alerts::default();
        assert_eq!(desktop.power(Power { plugged_in: true, percent: None }), None);
    }

    fn device(id: u128, percent: Option<u8>) -> Device {
        Device { id, name: format!("Device {id}"), kind: "headphones", percent }
    }

    #[test]
    fn a_device_connects_and_tells_its_battery_later() {
        let (mut alerts, start) = (Alerts::default(), Instant::now());
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(alerts.devices(&[device(1, None)], at(0)), []);
        assert_eq!(alerts.devices(&[device(1, Some(50))], at(1)), []);
        let both = |percent| [device(1, Some(50)), device(2, percent)];
        assert_eq!(alerts.devices(&both(None), at(100)), [Alert::Connected(device(2, None))]);
        assert_eq!(alerts.devices(&both(None), at(103)), []);
        assert_eq!(alerts.devices(&both(Some(80)), at(105)), [Alert::Connected(device(2, Some(80)))]);
        assert_eq!(alerts.devices(&both(Some(79)), at(106)), []);
    }

    #[test]
    fn a_short_loss_of_connection_is_not_news() {
        let (mut alerts, start) = (Alerts::default(), Instant::now());
        let at = |seconds| start + Duration::from_secs(seconds);
        alerts.devices(&[device(1, Some(50))], at(0));
        alerts.devices(&[], at(10));
        assert_eq!(alerts.devices(&[device(1, Some(50))], at(15)), []);
        alerts.devices(&[], at(20));
        assert_eq!(alerts.devices(&[device(1, Some(50))], at(60)).len(), 1);
    }
}
