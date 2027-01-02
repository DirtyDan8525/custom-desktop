//! How the notch looks and what is in it. Everything here can be changed by the user.

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

use crate::alerts::Alert;
use crate::notch::Rules;

/// Something the notch can contain. In the settings file these are names like `"now-playing"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Item {
    Clock,
    Date,
    /// Only there while there is a song.
    NowPlaying,
    Wifi,
    Bluetooth,
    /// The volume of each app. While resting, only an icon.
    Volume,
    /// Opens the timers. While resting, the time that is left.
    Timers,
    /// Opens the file shelf. While resting, how many files lie on it.
    Files,
    /// The next three are only for resting. The weather right now, once a place is set.
    Weather,
    /// Moving bars and a tiny cover, only while music plays.
    Music,
    /// The battery of a laptop. Makes room for the music while that plays.
    Battery,
}

impl Item {
    /// Everything that can be added, for a list to choose from.
    pub const ALL: [Self; 11] = [
        Self::Clock,
        Self::Date,
        Self::NowPlaying,
        Self::Wifi,
        Self::Bluetooth,
        Self::Volume,
        Self::Timers,
        Self::Files,
        Self::Weather,
        Self::Music,
        Self::Battery,
    ];
}

/// An ordered list where everything appears once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Items(Vec<Item>);

impl Items {
    pub fn new(items: impl IntoIterator<Item = Item>) -> Self {
        let mut list = Self::default();
        items.into_iter().for_each(|item| list.add(item));
        list
    }

    pub fn iter(&self) -> impl Iterator<Item = Item> + '_ {
        self.0.iter().copied()
    }

    pub fn contains(&self, item: Item) -> bool {
        self.0.contains(&item)
    }

    /// Adds it at the end. Does nothing if it is already there.
    pub fn add(&mut self, item: Item) {
        if !self.contains(item) {
            self.0.push(item);
        }
    }

    pub fn remove(&mut self, item: Item) {
        self.0.retain(|known| *known != item);
    }

    /// Moves something that is in the list. A place past the end means the end.
    pub fn move_to(&mut self, item: Item, place: usize) {
        if self.contains(item) {
            self.remove(item);
            self.0.insert(place.min(self.0.len()), item);
        }
    }
}

impl<'de> Deserialize<'de> for Items {
    /// Leaves out what this version does not know, such as an item from a newer version or a typo.
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Entry {
            Known(Item),
            Unknown(serde::de::IgnoredAny),
        }
        let entries = Vec::<Entry>::deserialize(from)?;
        Ok(Self::new(entries.into_iter().filter_map(|entry| match entry {
            Entry::Known(item) => Some(item),
            Entry::Unknown(_) => None,
        })))
    }
}

/// Sizes are in pixels at 100% scale. Out-of-range numbers are pulled back when loading.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotchStyle {
    pub enabled: bool,
    /// How big everything in the notch is, in percent. While resting, only as far as the height
    /// allows.
    #[serde(deserialize_with = "within::<_, 50, 200>")]
    pub scale: u32,
    /// Width while resting. It grows by itself if the things in it need more room.
    #[serde(deserialize_with = "within::<_, 60, 800>")]
    pub width: u32,
    /// Height while resting.
    #[serde(deserialize_with = "within::<_, 20, 64>")]
    pub height: u32,
    /// How round the corners are.
    #[serde(deserialize_with = "within::<_, 0, 40>")]
    pub corner_radius: u32,
    /// How long a message pops up. A song gets a little over half of that.
    #[serde(deserialize_with = "within::<_, 1, 30>")]
    pub popup_seconds: u32,
    /// Hovering while music plays shows a small player instead of the quick settings.
    pub player_on_hover: bool,
    /// Small pop-ups for what happens to the PC.
    pub popup_volume: bool,
    pub popup_bluetooth: bool,
    pub popup_charger: bool,
    pub popup_low_battery: bool,
    /// Play the reminder sound of Windows when a timer is over.
    pub timer_sound: bool,
    /// What is always visible, left to right.
    pub resting: Items,
    /// What the quick settings show, top to bottom.
    pub expanded: Items,
}

impl Default for NotchStyle {
    fn default() -> Self {
        Self {
            enabled: true,
            scale: 100,
            width: 200,
            height: 32,
            corner_radius: 14,
            popup_seconds: 5,
            player_on_hover: true,
            popup_volume: true,
            popup_bluetooth: true,
            popup_charger: true,
            popup_low_battery: true,
            timer_sound: true,
            resting: Items::new([
                Item::Weather,
                Item::Timers,
                Item::Clock,
                Item::Files,
                Item::Music,
                Item::Battery,
            ]),
            expanded: Items::new([
                Item::Date,
                Item::Clock,
                Item::Wifi,
                Item::Bluetooth,
                Item::NowPlaying,
                Item::Volume,
                Item::Timers,
                Item::Files,
            ]),
        }
    }
}

impl NotchStyle {
    /// Whether he wants to see this one.
    pub fn shows(&self, alert: &Alert) -> bool {
        match alert {
            Alert::Volume { .. } => self.popup_volume,
            Alert::Connected(_) => self.popup_bluetooth,
            Alert::Charger { .. } => self.popup_charger,
            Alert::LowBattery { .. } => self.popup_low_battery,
        }
    }

    pub fn has_popups(&self) -> bool {
        self.popup_volume || self.popup_bluetooth || self.popup_charger || self.popup_low_battery
    }

    pub fn has(&self, item: Item) -> bool {
        self.resting.contains(item) || self.expanded.contains(item)
    }

    pub fn rules(&self) -> Rules {
        let message_for = Duration::from_secs(self.popup_seconds.max(1).into());
        Rules {
            message_for,
            song_for: message_for * 3 / 5,
            longest: message_for * 12 / 5,
            player_on_hover: self.player_on_hover,
            ..Rules::default()
        }
    }
}

fn within<'de, D: Deserializer<'de>, const LOW: u32, const HIGH: u32>(from: D) -> Result<u32, D::Error> {
    let number = i64::deserialize(from)?;
    Ok(number.clamp(LOW.into(), HIGH.into()) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same shape as the real settings file.
    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct File {
        notch: NotchStyle,
    }

    fn parse(text: &str) -> NotchStyle {
        toml::from_str::<File>(text).unwrap().notch
    }

    #[test]
    fn the_clock_has_company_by_default() {
        let items = [Item::Weather, Item::Timers, Item::Clock, Item::Files, Item::Music, Item::Battery];
        assert_eq!(parse("").resting, Items::new(items));
        assert_eq!(parse("").rules(), Rules::default());
    }

    #[test]
    fn survives_a_round_trip() {
        let mut file = File::default();
        file.notch.resting = Items::new([Item::Clock, Item::NowPlaying]);
        file.notch.expanded = Items::default();
        let text = toml::to_string_pretty(&file).unwrap();
        assert!(text.contains("\"now-playing\""));
        assert_eq!(toml::from_str::<File>(&text).unwrap(), file);
    }

    #[test]
    fn unknown_and_repeated_items_are_left_out() {
        let style = parse("[notch]\nresting = ['wifi', 'teleporter', 7, { a = 1 }, 'clock', 'wifi']");
        assert_eq!(style.resting, Items::new([Item::Wifi, Item::Clock]));
        assert_eq!(style.expanded, NotchStyle::default().expanded);
    }

    #[test]
    fn silly_numbers_are_pulled_back() {
        let style = parse("[notch]\nwidth = 9000\nheight = -5\ncorner_radius = 41\npopup_seconds = 0");
        assert_eq!((style.width, style.height, style.corner_radius, style.popup_seconds), (800, 20, 40, 1));
    }

    #[test]
    fn items_can_be_added_removed_and_moved() {
        let mut items = Items::new([Item::Clock, Item::Wifi, Item::Date]);
        items.move_to(Item::Date, 0);
        items.add(Item::Clock);
        assert_eq!(items, Items::new([Item::Date, Item::Clock, Item::Wifi]));
        items.move_to(Item::Date, 99);
        items.move_to(Item::Volume, 0);
        items.remove(Item::Clock);
        items.remove(Item::Clock);
        assert_eq!(items, Items::new([Item::Wifi, Item::Date]));
    }

    #[test]
    fn everything_can_be_written_and_read_back() {
        let style = NotchStyle { expanded: Items::new(Item::ALL), ..Default::default() };
        let text = toml::to_string(&File { notch: style.clone() }).unwrap();
        assert_eq!(parse(&text).expanded.iter().count(), Item::ALL.len());
        assert_eq!(parse(&text), style);
    }
}
