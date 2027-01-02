//! The lists inside the open notch: Bluetooth devices, Wi-Fi networks and speakers. This decides
//! what each row says and what a click on it does. No drawing and no Windows in here.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::clocks::Id;
use crate::private::Private;
use crate::shelf::{Shelf, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Bluetooth,
    Wifi,
    Sound,
    Timers,
    Files,
}

pub const BLUETOOTH_SETTINGS: &str = "ms-settings:bluetooth";
pub const WIFI_SETTINGS: &str = "ms-settings:network-wifi";
pub const CABLE_SETTINGS: &str = "ms-settings:network-ethernet";
pub const SOUND_SETTINGS: &str = "ms-settings:sound";
const ADD_DEVICE: &str = "ms-settings:connecteddevices";
const LOCATION_SETTINGS: &str = "ms-settings:privacy-location";
/// Windows' own list of networks, which asks for passwords so that we never see one.
const NETWORKS_OF_WINDOWS: &str = "ms-availablenetworks:";

/// A paired Bluetooth device.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u128,
    pub name: Private,
    /// The same names as in `live::batteries`, or `"bluetooth"`.
    pub kind: &'static str,
    pub connected: bool,
    pub percent: Option<u8>,
    /// Windows only lets apps connect headphones and speakers. Everything else connects by itself.
    pub can_connect: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: Private,
    /// From 0 to 100.
    pub strength: u8,
    pub locked: bool,
    pub connected: bool,
    /// The name Windows saved it under. Windows can join it without asking for anything.
    pub profile: Option<Private>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Networks {
    /// Still looking.
    #[default]
    Unknown,
    /// Since Windows 11 24H2 a list of networks counts as a location.
    NotAllowed,
    Found(Vec<Network>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Speaker {
    /// What Windows calls it internally.
    pub id: String,
    /// Such as `Headphones (My Buds)`.
    pub name: Private,
    pub kind: &'static str,
    pub chosen: bool,
}

/// What he clicked last, while it takes a moment or after it went wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt<T> {
    pub what: T,
    /// Connecting, or else disconnecting.
    pub on: bool,
    pub failed: bool,
}

/// Keeps track of one attempt. Windows does not always say how it ended, so it has limited time.
#[derive(Debug)]
pub struct Trying<T> {
    attempt: Option<Attempt<T>>,
    until: Option<Instant>,
}

impl<T> Default for Trying<T> {
    fn default() -> Self {
        Self { attempt: None, until: None }
    }
}

impl<T> Trying<T> {
    pub fn begin(&mut self, now: Instant, what: T, on: bool, patience: Duration) {
        self.attempt = Some(Attempt { what, on, failed: false });
        self.until = Some(now + patience);
    }

    pub fn attempt(&self) -> Option<&Attempt<T>> {
        self.attempt.as_ref()
    }

    /// When to call `check` if nothing happens before.
    pub fn until(&self) -> Option<Instant> {
        self.until
    }

    pub fn fail(&mut self) {
        if let Some(attempt) = self.attempt.as_mut().filter(|_| self.until.is_some()) {
            attempt.failed = true;
            self.until = None;
        }
    }

    /// Compares it with how things are now.
    pub fn check(&mut self, now: Instant, is_on: impl Fn(&T) -> bool) {
        let Some(attempt) = &self.attempt else { return };
        if is_on(&attempt.what) == attempt.on {
            *self = Self::default();
        } else if self.until.is_some_and(|until| until <= now) {
            self.fail();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Kind(&'static str),
    /// How many of its three bars are bright.
    Wifi(u8),
    Add,
    Info,
    /// The picture that Windows has for a file.
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Nothing,
    Bluetooth {
        device: u128,
        connect: bool,
    },
    /// Join the network with this profile.
    Join {
        name: Private,
        profile: Private,
    },
    Leave,
    Speaker(String),
    /// Pauses it, or goes on.
    Timer(Id),
    Stopwatch,
    /// Shows it in its folder.
    Show(PathBuf),
    /// Something only Windows can do, at this address.
    Windows(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub icon: Icon,
    pub title: Private,
    pub note: Private,
    /// Connected or chosen.
    pub on: bool,
    pub locked: bool,
    pub percent: Option<u8>,
    pub action: Action,
}

impl Row {
    fn link(icon: Icon, title: &str, note: &str, address: &'static str) -> Self {
        Self {
            icon,
            title: title.into(),
            note: note.into(),
            on: false,
            locked: false,
            percent: None,
            action: Action::Windows(address),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub title: &'static str,
    /// Whether it is on, for what can be switched.
    pub switch: Option<bool>,
    pub rows: Vec<Row>,
    /// How many rows, from the top, can be taken away.
    pub removable: usize,
    /// Instead of rows.
    pub hint: Option<&'static str>,
    /// The last line. Empty if there is none.
    pub more: &'static str,
    /// Empty if it is not a page of Windows.
    pub more_at: &'static str,
}

/// `on` is `None` if something else keeps it off, such as a switch on the laptop.
pub fn bluetooth(on: Option<bool>, devices: Option<&[Device]>, attempt: Option<&Attempt<u128>>) -> List {
    let mut list = List {
        title: "Bluetooth",
        switch: Some(on == Some(true)),
        rows: Vec::new(),
        removable: 0,
        hint: None,
        more: "More Bluetooth settings",
        more_at: BLUETOOTH_SETTINGS,
    };
    if on != Some(true) {
        list.hint = Some(if on.is_some() { "Bluetooth is off" } else { "Something keeps Bluetooth off" });
        return list;
    }
    let Some(devices) = devices else {
        list.hint = Some("Looking for devices...");
        return list;
    };
    let mut devices: Vec<&Device> = devices.iter().collect();
    devices.sort_by_cached_key(|device| (!device.connected, device.name.0.to_lowercase()));
    list.rows = devices
        .into_iter()
        .map(|device| {
            let attempt = attempt.filter(|attempt| attempt.what == device.id);
            let note = match attempt {
                Some(Attempt { failed: false, on: true, .. }) => "Connecting...",
                Some(Attempt { failed: false, .. }) => "Disconnecting...",
                Some(Attempt { on: true, .. }) if !device.connected => "Did not answer. Is it on?",
                Some(_) if device.connected => "Could not disconnect",
                _ if device.connected => "Connected",
                _ if device.can_connect => "Not connected",
                _ => "Connects when you use it",
            };
            Row {
                icon: Icon::Kind(device.kind),
                title: device.name.clone(),
                note: note.into(),
                on: device.connected,
                locked: false,
                percent: device.percent.filter(|_| device.connected),
                action: match (attempt, device.can_connect) {
                    (Some(Attempt { failed: false, .. }), _) => Action::Nothing,
                    (_, true) => Action::Bluetooth { device: device.id, connect: !device.connected },
                    _ => Action::Windows(BLUETOOTH_SETTINGS),
                },
            }
        })
        .collect();
    list.rows.push(Row::link(Icon::Add, "Add device", "Opens the Windows settings", ADD_DEVICE));
    list
}

/// `current` is the network we are on, which is also known when the list is not allowed.
pub fn wifi(
    on: Option<bool>,
    networks: &Networks,
    current: Option<&Private>,
    attempt: Option<&Attempt<Private>>,
) -> List {
    let mut list = List {
        title: "Wi-Fi",
        switch: Some(on == Some(true)),
        rows: Vec::new(),
        removable: 0,
        hint: None,
        more: "More Wi-Fi settings",
        more_at: WIFI_SETTINGS,
    };
    if on != Some(true) {
        list.hint = Some(if on.is_some() { "Wi-Fi is off" } else { "Something keeps Wi-Fi off" });
        return list;
    }
    let found = match networks {
        Networks::Unknown => {
            list.hint = Some("Looking for networks...");
            return list;
        }
        Networks::NotAllowed => {
            list.rows.extend(current.map(|name| Row {
                icon: Icon::Wifi(3),
                title: name.clone(),
                note: "Connected".into(),
                on: true,
                locked: false,
                percent: None,
                action: Action::Leave,
            }));
            let all = Row::link(
                Icon::Wifi(3),
                "Show all networks",
                "Opens the list of Windows",
                NETWORKS_OF_WINDOWS,
            );
            let allow = Row::link(
                Icon::Info,
                "See networks here",
                "Windows wants location turned on",
                LOCATION_SETTINGS,
            );
            list.rows.extend([all, allow]);
            return list;
        }
        Networks::Found(found) if found.is_empty() => {
            list.hint = Some("No networks found");
            return list;
        }
        Networks::Found(found) => found,
    };
    list.rows = found
        .iter()
        .map(|network| {
            let attempt = attempt.filter(|attempt| attempt.what == network.name);
            let note = match attempt {
                Some(Attempt { failed: false, on: true, .. }) => "Connecting...",
                Some(Attempt { failed: false, .. }) => "Disconnecting...",
                Some(Attempt { on: true, .. }) if !network.connected => "Could not connect",
                _ if network.connected => "Connected",
                _ if network.profile.is_some() => "Saved",
                _ if network.locked => "Needs a password",
                _ => "Open to everybody",
            };
            Row {
                icon: Icon::Wifi(bars(network.strength)),
                title: network.name.clone(),
                note: note.into(),
                on: network.connected,
                locked: network.locked,
                percent: None,
                action: match (&network.profile, attempt) {
                    (_, Some(Attempt { failed: false, .. })) => Action::Nothing,
                    _ if network.connected => Action::Leave,
                    (Some(profile), _) => {
                        Action::Join { name: network.name.clone(), profile: profile.clone() }
                    }
                    (None, _) => Action::Windows(NETWORKS_OF_WINDOWS),
                },
            }
        })
        .collect();
    list
}

fn bars(strength: u8) -> u8 {
    match strength {
        67.. => 3,
        34.. => 2,
        _ => 1,
    }
}

/// The volume of every app goes below these.
pub fn sound(speakers: &[Speaker], apps: usize) -> List {
    let rows = speakers.iter().map(|speaker| {
        let (title, rest) = speaker.names();
        Row {
            icon: Icon::Kind(speaker.kind),
            title: title.into(),
            note: if speaker.chosen { "Playing here" } else { rest }.into(),
            on: speaker.chosen,
            locked: false,
            percent: None,
            action: if speaker.chosen { Action::Nothing } else { Action::Speaker(speaker.id.clone()) },
        }
    });
    List {
        title: "Sound",
        switch: None,
        rows: rows.collect(),
        removable: 0,
        hint: (speakers.is_empty() && apps == 0).then_some("No speakers found"),
        more: "More sound settings",
        more_at: SOUND_SETTINGS,
    }
}

/// What lies on the shelf. Dragged out by the window.
pub fn files(shelf: &Shelf) -> List {
    let rows = shelf.items().iter().map(|item| {
        let folder = item.path.parent().and_then(Path::file_name).map(|name| name.to_string_lossy());
        let note = match item.state {
            State::Here => folder.unwrap_or_default().into_owned(),
            State::Away => "Its drive is not connected".into(),
            State::Gone => "Not there any more".into(),
        };
        let here = item.state == State::Here;
        Row {
            icon: Icon::File,
            title: Private(item.path.file_name().unwrap_or(item.path.as_os_str()).to_string_lossy().into()),
            note: Private(note),
            on: here,
            locked: false,
            percent: None,
            action: if here { Action::Show(item.path.clone()) } else { Action::Nothing },
        }
    });
    let empty = shelf.items().is_empty();
    List {
        title: "Files",
        switch: None,
        rows: rows.collect(),
        removable: shelf.items().len(),
        hint: empty.then_some("Drag files here to keep them at hand"),
        more: if empty { "" } else { "Clear the list" },
        more_at: "",
    }
}

impl Speaker {
    /// Windows says `Headphones (My Buds)`, `Speakers (Some Audio Chip)` or `DELL U2723QE (Some
    /// Graphics Chip)`. Only for headphones the brackets hold what he calls them.
    pub fn names(&self) -> (&str, &str) {
        let name = self.name.0.as_str();
        let Some((before, inside)) = name.strip_suffix(')').and_then(|name| name.split_once(" (")) else {
            return (name, "");
        };
        if self.kind == "headphones" { (inside, before) } else { (before, inside) }
    }
}

/// One line for each name. Windows lists a network it knows twice, and one for each of its
/// transmitters. The one we are on comes first, then those it knows, then the strongest.
pub fn merge(seen: impl IntoIterator<Item = Network>) -> Vec<Network> {
    let mut found: Vec<Network> = Vec::new();
    for network in seen {
        // Hidden networks have no name to show.
        if network.name.0.trim().is_empty() {
            continue;
        }
        match found.iter_mut().find(|known| known.name == network.name) {
            Some(known) => {
                known.strength = known.strength.max(network.strength);
                known.connected |= network.connected;
                known.locked |= network.locked;
                known.profile = known.profile.take().or(network.profile);
            }
            None => found.push(network),
        }
    }
    found.sort_by_cached_key(|network| {
        // Small changes in strength do not make rows jump around.
        let weak = 3 - bars(network.strength);
        (!network.connected, network.profile.is_none(), weak, network.name.0.to_lowercase())
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::Found;

    #[test]
    fn only_files_that_are_there_do_something() {
        let mut shelf = Shelf::default();
        assert_eq!((files(&shelf).hint.is_some(), files(&shelf).more), (true, ""));
        shelf.add([("/a/one.txt".into(), None), ("/b/two.txt".into(), None)]);
        shelf.check(|item| if item.path.ends_with("two.txt") { Found::Nothing } else { Found::Here(None) });
        let list = files(&shelf);
        assert_eq!(shown(&list), [("one.txt", "a"), ("two.txt", "Not there any more")]);
        assert_eq!(list.rows[0].action, Action::Show("/a/one.txt".into()));
        assert_eq!((&list.rows[1].action, list.removable), (&Action::Nothing, 2));
    }

    fn device(id: u128, name: &str, connected: bool, can_connect: bool) -> Device {
        Device { id, name: name.into(), kind: "headphones", connected, percent: Some(40), can_connect }
    }

    fn network(name: &str, strength: u8, connected: bool, profile: Option<&str>) -> Network {
        Network { name: name.into(), strength, locked: true, connected, profile: profile.map(Private::from) }
    }

    fn shown(list: &List) -> Vec<(&str, &str)> {
        list.rows.iter().map(|row| (row.title.0.as_str(), row.note.0.as_str())).collect()
    }

    #[test]
    fn connected_devices_come_first() {
        let devices =
            [device(1, "Mouse", false, false), device(2, "Buds", false, true), device(3, "Z", true, true)];
        let list = bluetooth(Some(true), Some(&devices), None);
        let expected = [
            ("Z", "Connected"),
            ("Buds", "Not connected"),
            ("Mouse", "Connects when you use it"),
            ("Add device", "Opens the Windows settings"),
        ];
        assert_eq!(shown(&list), expected);
        assert_eq!(list.rows[0].action, Action::Bluetooth { device: 3, connect: false });
        assert_eq!(list.rows[1].action, Action::Bluetooth { device: 2, connect: true });
        assert_eq!(list.rows[2].action, Action::Windows(BLUETOOTH_SETTINGS));
        // A headset that is off keeps its last level.
        assert_eq!((list.rows[0].percent, list.rows[1].percent), (Some(40), None));
    }

    #[test]
    fn says_how_connecting_goes() {
        let devices = [device(2, "Buds", false, true)];
        let mut attempt = Attempt { what: 2, on: true, failed: false };
        let row = |attempt: &Attempt<u128>| {
            bluetooth(Some(true), Some(&devices), Some(attempt)).rows.swap_remove(0)
        };
        assert_eq!((row(&attempt).note, row(&attempt).action), ("Connecting...".into(), Action::Nothing));
        attempt.failed = true;
        assert_eq!(row(&attempt).note.0, "Did not answer. Is it on?");
        assert_eq!(row(&attempt).action, Action::Bluetooth { device: 2, connect: true });
    }

    #[test]
    fn an_attempt_ends_well_or_runs_out_of_time() {
        let now = Instant::now();
        let second = Duration::from_secs(1);
        let mut trying = Trying::default();
        trying.begin(now, 7, true, 10 * second);
        trying.check(now + second, |_| false);
        assert!(!trying.attempt().unwrap().failed);
        trying.check(now + 11 * second, |_| false);
        assert!(trying.attempt().unwrap().failed && trying.until().is_none());
        // It connected after all.
        trying.check(now + 12 * second, |_| true);
        assert!(trying.attempt().is_none());
        trying.begin(now, 7, false, second);
        trying.fail();
        assert!(trying.attempt().unwrap().failed);
    }

    #[test]
    fn says_why_there_is_no_list() {
        assert_eq!(bluetooth(Some(false), Some(&[]), None).hint, Some("Bluetooth is off"));
        assert_eq!(bluetooth(Some(true), None, None).hint, Some("Looking for devices..."));
        assert_eq!(wifi(None, &Networks::Unknown, None, None).hint, Some("Something keeps Wi-Fi off"));
        assert_eq!(wifi(Some(true), &Networks::Found(vec![]), None, None).hint, Some("No networks found"));
        assert!(sound(&[], 0).hint.is_some() && sound(&[], 1).hint.is_none());
    }

    #[test]
    fn networks_are_listed_once_and_in_a_useful_order() {
        let found = merge([
            network("Cafe", 90, false, None),
            network("", 90, false, None),
            network("Home", 30, true, None),
            network("Home", 60, false, Some("Home 2")),
            network("Work", 20, false, Some("Work")),
        ]);
        let names: Vec<_> = found.iter().map(|network| network.name.0.as_str()).collect();
        assert_eq!(names, ["Home", "Work", "Cafe"]);
        assert_eq!((found[0].strength, found[0].connected), (60, true));
        let list = wifi(Some(true), &Networks::Found(found), None, None);
        assert_eq!(list.rows[0].action, Action::Leave);
        assert_eq!(list.rows[1].action, Action::Join { name: "Work".into(), profile: "Work".into() });
        assert_eq!(list.rows[2].action, Action::Windows(NETWORKS_OF_WINDOWS), "never asks for a password");
        assert_eq!(list.rows[0].icon, Icon::Wifi(2));
    }

    #[test]
    fn without_permission_it_still_shows_where_we_are() {
        let list = wifi(Some(true), &Networks::NotAllowed, Some(&"Home".into()), None);
        assert_eq!(list.rows[0].note.0, "Connected");
        assert_eq!(list.rows.last().unwrap().action, Action::Windows(LOCATION_SETTINGS));
    }

    #[test]
    fn speakers_are_called_by_their_own_name() {
        let speaker =
            |id: &str, name: &str, kind, chosen| Speaker { id: id.into(), name: name.into(), kind, chosen };
        let all = [
            speaker("a", "Headphones (My Buds)", "headphones", true),
            speaker("b", "Speakers (Realtek(R) Audio)", "speaker", false),
            speaker("c", "Just a name", "speaker", false),
        ];
        let list = sound(&all, 2);
        let expected = [("My Buds", "Playing here"), ("Speakers", "Realtek(R) Audio"), ("Just a name", "")];
        assert_eq!(shown(&list), expected);
        assert_eq!(list.rows[1].action, Action::Speaker("b".into()));
    }
}
