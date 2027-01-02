//! The batteries of the laptop and of Bluetooth devices.

use std::collections::BTreeMap;

use crate::lists;
use crate::widget::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub name: String,
    /// The name of an icon.
    pub kind: &'static str,
    pub percent: u8,
    pub charging: bool,
}

/// Everything under `batteries` in docs/widgets.md.
pub fn values(batteries: &[Battery]) -> Value {
    let devices = batteries.iter().map(|battery| {
        Value::map([
            ("name", battery.name.as_str().into()),
            ("kind", battery.kind.into()),
            ("level", (f64::from(battery.percent.min(100)) / 100.0).into()),
            ("charging", battery.charging.into()),
        ])
    });
    Value::map([("devices", Value::List(devices.collect()))])
}

/// The battery of the PC itself, from the numbers Windows gives for it. `None` without one.
pub fn built_in(flags: u8, percent: u8) -> Option<Battery> {
    const CHARGING: u8 = 8;
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    if flags & NO_BATTERY != 0 || percent == UNKNOWN {
        return None;
    }
    let charging = flags & CHARGING != 0;
    Some(Battery { name: "This PC".into(), kind: "laptop", percent: percent.min(100), charging })
}

/// One of the several entries that Windows keeps for each Bluetooth device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The same for all entries of one device.
    pub device: u128,
    /// The entry for the device itself, and not for something it can do.
    pub main: bool,
    pub name: Option<String>,
    pub connected: bool,
    /// Bluetooth's "class of device" number. Newer low energy devices have none.
    pub class: Option<u32>,
    pub percent: Option<u8>,
}

/// A connected Bluetooth device.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Stays the same when it connects again.
    pub id: u128,
    pub name: String,
    /// The name of an icon.
    pub kind: &'static str,
    /// Many devices do not tell, or only some seconds after connecting.
    pub percent: Option<u8>,
}

/// The connected devices that tell Windows their battery level, in order of name. A headset that
/// is off keeps its last level, so what is not connected does not count.
pub fn bluetooth(entries: &[Entry]) -> Vec<Battery> {
    // Windows does not say whether a Bluetooth device is charging.
    let battery = |device: Device| {
        Some(Battery { name: device.name, kind: device.kind, percent: device.percent?, charging: false })
    };
    connected(entries).into_iter().filter_map(battery).collect()
}

/// All connected devices, in order of name.
pub fn connected(entries: &[Entry]) -> Vec<Device> {
    let mut found: Vec<Device> = together(entries)
        .into_iter()
        .filter(|known| known.connected)
        .map(|known| Device {
            id: known.device,
            name: known.name,
            kind: known.kind.unwrap_or("battery"),
            percent: known.percent,
        })
        .collect();
    found.sort_by_cached_key(|device| device.name.to_lowercase());
    found
}

/// Every paired device, connected or not. `can_connect` says which ones Windows lets us connect.
pub fn paired(entries: &[Entry], can_connect: impl Fn(u128) -> bool) -> Vec<lists::Device> {
    let mut found: Vec<lists::Device> = Vec::new();
    for known in together(entries).into_iter().filter(|known| known.has_main) {
        let device = lists::Device {
            id: known.device,
            name: known.name.as_str().into(),
            kind: known.kind.unwrap_or("bluetooth"),
            connected: known.connected,
            percent: known.percent,
            can_connect: can_connect(known.device),
        };
        // Phones and some headsets are there twice, once for each kind of Bluetooth.
        match found.iter_mut().find(|other| other.name == device.name) {
            Some(other) => {
                if device.can_connect && !other.can_connect {
                    (other.id, other.can_connect) = (device.id, true);
                }
                if other.kind == "bluetooth" {
                    other.kind = device.kind;
                }
                other.connected |= device.connected;
                other.percent = other.percent.or(device.percent);
            }
            None => found.push(device),
        }
    }
    found
}

struct Known {
    device: u128,
    has_main: bool,
    name: String,
    kind: Option<&'static str>,
    connected: bool,
    percent: Option<u8>,
}

/// One for each device that has a name.
fn together(entries: &[Entry]) -> Vec<Known> {
    let mut devices: BTreeMap<u128, Vec<&Entry>> = BTreeMap::new();
    for entry in entries {
        devices.entry(entry.device).or_default().push(entry);
    }
    let known = |(device, mut entries): (u128, Vec<&Entry>)| {
        entries.sort_by_key(|entry| !entry.main);
        // The main entry knows best. Without one, any entry will do.
        let has_main = entries[0].main;
        let connected = entries.iter().any(|entry| entry.connected && entry.main == has_main);
        let percent = entries.iter().find_map(|entry| entry.percent.filter(|percent| *percent <= 100));
        let name = entries.iter().find_map(|entry| entry.name.as_deref())?;
        let name = ["Hands-Free AG", "Hands-Free", "Avrcp Transport"]
            .iter()
            .find_map(|ending| name.strip_suffix(ending))
            .unwrap_or(name)
            .trim();
        let class = entries.iter().find_map(|entry| entry.class.and_then(kind_of_class));
        let kind = class.or_else(|| kind_of_name(name));
        Some(Known { device, has_main, name: name.to_owned(), kind, connected, percent })
    };
    devices.into_iter().filter_map(known).collect()
}

fn kind_of_class(class: u32) -> Option<&'static str> {
    match (class >> 8) & 0x1f {
        1 => Some("laptop"),
        2 => Some("phone"),
        4 => Some("headphones"),
        5 if class & 0x40 != 0 => Some("keyboard"),
        5 if class & 0x80 != 0 => Some("mouse"),
        5 if matches!((class >> 2) & 0xf, 1 | 2) => Some("controller"),
        _ => None,
    }
}

fn kind_of_name(name: &str) -> Option<&'static str> {
    // In this order, because a headphone is not a phone.
    const WORDS: [(&str, &str); 11] = [
        ("mouse", "mouse"),
        ("keyboard", "keyboard"),
        ("controller", "controller"),
        ("gamepad", "controller"),
        ("headphone", "headphones"),
        ("headset", "headphones"),
        ("earphone", "headphones"),
        ("buds", "headphones"),
        ("airpods", "headphones"),
        ("phone", "phone"),
        ("galaxy", "phone"),
    ];
    let name = name.to_lowercase();
    WORDS.iter().find(|(word, _)| name.contains(word)).map(|(_, kind)| *kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::ICONS;

    fn entry(device: u128, main: bool, name: &str, connected: bool, percent: Option<u8>) -> Entry {
        Entry { device, main, name: Some(name.into()), connected, class: None, percent }
    }

    #[test]
    fn has_the_documented_names() {
        let laptop = Battery { name: "Laptop".into(), kind: "laptop", percent: 250, charging: true };
        let value = values(&[laptop]);
        let Some(Value::Map(device)) = value.at("devices.0").map(|device| device.into_owned()) else {
            panic!()
        };
        assert_eq!(device.keys().collect::<Vec<_>>(), ["charging", "kind", "level", "name"]);
        assert_eq!(device["level"], Value::Number(1.0));
        assert_eq!(values(&[]).at("devices").as_deref(), Some(&Value::List(vec![])));
    }

    #[test]
    fn the_entries_of_a_device_become_one_battery() {
        let entries = [
            entry(1, false, "WH-1000 Hands-Free AG", false, Some(70)),
            Entry { class: Some(0x24_0404), ..entry(1, true, "WH-1000", true, None) },
            entry(2, true, "Travel Mouse", true, Some(35)),
            entry(3, true, "Keyboard in a drawer", false, Some(90)),
            entry(4, true, "Without a battery", true, None),
            entry(5, true, "Nonsense", true, Some(255)),
            entry(6, false, "Buds Hands-Free", true, Some(5)),
        ];
        let found = bluetooth(&entries);
        let short: Vec<_> = found.iter().map(|b| (b.name.as_str(), b.kind, b.percent)).collect();
        assert_eq!(
            short,
            [("Buds", "headphones", 5), ("Travel Mouse", "mouse", 35), ("WH-1000", "headphones", 70)]
        );
        let all: Vec<_> = connected(&entries).iter().map(|device| (device.id, device.percent)).collect();
        assert_eq!(all, [(6, Some(5)), (5, None), (2, Some(35)), (1, Some(70)), (4, None)]);
    }

    #[test]
    fn every_paired_device_is_listed_once() {
        let entries = [
            entry(1, false, "Buds Hands-Free AG", false, Some(70)),
            entry(1, true, "Buds", false, None),
            entry(2, true, "Galaxy", false, None),
            entry(3, true, "Galaxy", true, None),
            entry(4, false, "Only a service", true, None),
        ];
        let found = paired(&entries, |device| device == 1);
        let short: Vec<_> =
            found.iter().map(|d| (d.name.0.as_str(), d.kind, d.connected, d.can_connect)).collect();
        assert_eq!(short, [("Buds", "headphones", false, true), ("Galaxy", "phone", true, false)]);
    }

    #[test]
    fn the_battery_of_the_pc() {
        let battery = |flags, percent| built_in(flags, percent).map(|b| (b.percent, b.charging));
        assert_eq!(battery(0, 60), Some((60, false)));
        assert_eq!(battery(8 | 1, 80), Some((80, true)));
        assert_eq!(battery(128, 255), None);
        assert_eq!(battery(255, 255), None);
        assert_eq!(battery(0, 255), None);
    }

    #[test]
    fn kinds() {
        for (class, kind) in
            [(0x5a_020c, "phone"), (0x2540, "keyboard"), (0x2580, "mouse"), (0x2508, "controller")]
        {
            assert_eq!(kind_of_class(class), Some(kind));
            assert!(ICONS.contains(&kind));
        }
        assert_eq!(kind_of_class(0x1f00), None);
        assert_eq!(kind_of_name("My Headphones"), Some("headphones"));
        assert_eq!(kind_of_name("MX Master"), None);
    }
}
