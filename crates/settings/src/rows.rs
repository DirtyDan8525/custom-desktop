//! What can be changed, page by page. To offer another setting, add one line here: the window, the
//! file, undo and reset all work from this list. Ranges must match what the app accepts, which the
//! tests check.

use Kind::{Choice, Color, Font, Items, Monitors, Number, Toggle};

pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// Each group is drawn as one block.
    pub groups: &'static [&'static [Row]],
}

pub struct Row {
    /// Where it is in the settings file: `section.name`.
    pub key: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    pub kind: Kind,
}

pub enum Kind {
    Toggle,
    Number {
        low: i64,
        high: i64,
        unit: &'static str,
    },
    /// What is written in the file, and what it is called in the window.
    Choice(&'static [(&'static str, &'static str)]),
    /// Notch contents, in the order they are shown.
    Items,
    /// The order of the monitors, best first.
    Monitors,
    /// `"auto"` or `"#rrggbb"`.
    Color,
    /// `"auto"` or the name of an installed font.
    Font,
}

const fn row(key: &'static str, title: &'static str, note: &'static str, kind: Kind) -> Row {
    Row { key, title, note, kind }
}

const fn px(low: i64, high: i64) -> Kind {
    Number { low, high, unit: "px" }
}

const MONITOR_NOTE: &str = "Uses the first one without a game or film on it. Drag to change the order";

pub const PAGES: &[Page] = &[
    Page {
        id: "dock",
        title: "Dock",
        groups: &[
            &[row("dock.enabled", "Show the dock", "", Toggle)],
            &[
                row("dock.icon_size", "Icon size", "", px(16, 96)),
                row("dock.corner_radius", "Corner radius", "", px(0, 48)),
                row("dock.gap", "Gap", "Space between the dock and the screen edge", px(0, 64)),
            ],
            &[
                row(
                    "dock.auto_hide",
                    "Hide when a window needs the space",
                    "Touch the edge of the screen to bring it back",
                    Toggle,
                ),
                row(
                    "dock.reserve_space",
                    "Keep maximized windows above the dock",
                    "Leaves a strip of wallpaper around it",
                    Toggle,
                ),
            ],
            &[row("monitors.dock", "Monitor", MONITOR_NOTE, Monitors)],
        ],
    },
    Page {
        id: "notch",
        title: "Notch",
        groups: &[
            &[row("notch.enabled", "Show the notch", "", Toggle)],
            &[
                row(
                    "notch.scale",
                    "Size of text and icons",
                    "At rest, only as big as the height allows",
                    Number { low: 50, high: 200, unit: "%" },
                ),
                row("notch.width", "Width", "Grows by itself when the contents need more", px(60, 800)),
                row("notch.height", "Height", "", px(20, 64)),
                row("notch.corner_radius", "Corner radius", "", px(0, 40)),
            ],
            &[
                row(
                    "notch.resting",
                    "Always visible",
                    "Click to add or remove, drag to change the order",
                    Items,
                ),
                row("notch.expanded", "When you point at it", "Shown from top to bottom", Items),
                row(
                    "notch.player_on_hover",
                    "Show the player while music plays",
                    "Takes the place of the list above",
                    Toggle,
                ),
                row("notch.popup_seconds", "Messages stay for", "", Number { low: 1, high: 30, unit: "s" }),
            ],
            &[row("monitors.notch", "Monitor", MONITOR_NOTE, Monitors)],
        ],
    },
    Page {
        id: "glass",
        title: "Glass and color",
        groups: &[
            &[
                row("look.glass_color", "Color", "", Color),
                row("look.glass_strength", "Strength", "", Number { low: 0, high: 100, unit: "%" }),
                row(
                    "look.glass",
                    "Blur",
                    "Automatic turns it off to save battery",
                    Choice(&[("auto", "Automatic"), ("blur", "Always"), ("simple", "Never")]),
                ),
            ],
            &[row("look.font", "Font", "For the text in the dock and the notch", Font)],
        ],
    },
    Page {
        id: "start",
        title: "Start menu",
        groups: &[
            &[
                row("start.button", "Show the button", "At the left end of the dock", Toggle),
                row(
                    "start.windows_key",
                    "Open with the Windows key",
                    "Shortcuts with the Windows key keep working",
                    Toggle,
                ),
            ],
            &[row("start.show_pinned", "Show pinned apps", "Turning this off does not forget them", Toggle)],
        ],
    },
];

/// The names in the settings file and in the window.
pub const NOTCH_ITEMS: [(&str, &str); 9] = [
    ("clock", "Clock"),
    ("date", "Date"),
    ("now-playing", "Song"),
    ("wifi", "Wi-Fi"),
    ("bluetooth", "Bluetooth"),
    ("volume", "Volume"),
    ("weather", "Weather"),
    ("music", "Music"),
    ("battery", "Battery"),
];

/// The first few can be everywhere. The others are only for the notch at rest.
pub fn offered(key: &str) -> &'static [(&'static str, &'static str)] {
    if key == "notch.resting" { &NOTCH_ITEMS } else { &NOTCH_ITEMS[..6] }
}

/// Good behind white icons, so all of them are dark.
pub const COLORS: [(&str, &str); 8] = [
    ("#1c1c22", "Graphite"),
    ("#1e3a5f", "Navy"),
    ("#0f4c4f", "Teal"),
    ("#1f4a30", "Forest"),
    ("#5a4413", "Bronze"),
    ("#6a2c17", "Rust"),
    ("#5c1a33", "Wine"),
    ("#3d2a6b", "Violet"),
];

impl Page {
    pub fn rows(&self) -> impl Iterator<Item = &'static Row> {
        self.groups.iter().flat_map(|group| group.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cd_core::{notch_style, settings::Settings};

    /// Writes this into an otherwise empty file, and returns what the app makes of it.
    fn read_back(key: &str, written: &str) -> Option<toml::Value> {
        let (section, name) = key.split_once('.')?;
        let settings = Settings::parse(&format!("[{section}]\n{name} = {written}")).ok()?;
        crate::store::lookup(&settings, key)
    }

    #[test]
    fn the_app_reads_every_setting_and_accepts_every_value() {
        for row in PAGES.iter().flat_map(Page::rows) {
            let texts: Vec<String> = match &row.kind {
                Toggle => vec!["true".into(), "false".into()],
                Number { low, high, .. } => vec![low.to_string(), high.to_string()],
                Choice(choices) => choices.iter().map(|(value, _)| format!("\"{value}\"")).collect(),
                Items => vec!["[]".into(), "[\"volume\", \"clock\"]".into()],
                Monitors => vec!["[]".into(), "[\"One\", \"Two\"]".into()],
                Font => vec!["\"auto\"".into(), "\"Comic Sans MS\"".into()],
                Color => vec!["\"auto\"".into(), "\"#1e3a5f\"".into()],
            };
            for text in texts {
                let expected = toml::from_str::<toml::Table>(&format!("it = {text}")).unwrap()["it"].clone();
                assert_eq!(read_back(row.key, &text), Some(expected), "{}", row.key);
            }
            if let Number { low, high, .. } = row.kind {
                let wild = read_back(row.key, &(high + 1).to_string()).unwrap();
                assert_eq!(wild.as_integer(), Some(high), "{} could go higher", row.key);
                let wild = (low > 0).then(|| read_back(row.key, &(low - 1).to_string()).unwrap());
                assert!(wild.is_none_or(|v| v.as_integer() == Some(low)), "{} could go lower", row.key);
            }
        }
    }

    #[test]
    fn every_notch_item_is_offered() {
        let named = NOTCH_ITEMS.map(|(name, _)| format!("\"{name}\"")).join(",");
        let settings = Settings::parse(&format!("[notch]\nresting = [{named}]")).unwrap();
        assert!(settings.notch.resting.iter().eq(notch_style::Item::ALL));
    }

    #[test]
    fn colors_can_be_read() {
        assert!(COLORS.iter().all(|(color, _)| cd_core::tint::parse(color).is_some()));
    }
}
