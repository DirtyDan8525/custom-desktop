//! The settings file. People edit it by hand, so a mistake must never lose what was there.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::notch_style::{Item, Items, NotchStyle};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Which defaults this file was made with. Leave it alone.
    #[serde(default)]
    pub version: u32,
    /// Start when you sign in to Windows.
    pub start_with_windows: bool,
    pub look: Look,
    pub dock: Dock,
    pub start: Start,
    pub notch: NotchStyle,
}

/// Shared by everything we draw, so the dock, notch and widgets always match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// `"auto"` takes the color from your wallpaper. Or choose one, like `"#1e3a5f"`.
    pub glass_color: String,
    /// How strong that color is, from 0 (clear glass) to 100 (almost solid).
    pub glass_strength: u32,
    /// `"auto"` blurs what is behind the glass whenever Windows can. `"blur"` always tries to, and
    /// `"simple"` is plain see-through glass.
    pub glass: GlassMode,
    /// `"auto"` is the font of Windows. Or the name of any installed font.
    pub font: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GlassMode {
    #[default]
    Auto,
    Blur,
    Simple,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dock {
    pub enabled: bool,
    /// Space between the dock and the screen edge, in pixels at 100% scale.
    pub gap: u32,
    /// Icon size in pixels at 100% scale.
    pub icon_size: u32,
    /// How round the corners are, in pixels at 100% scale.
    pub corner_radius: u32,
    /// Slide away while a window is where the dock is. Touching the edge of the screen with the
    /// mouse brings it back.
    pub auto_hide: bool,
    /// Stop maximized windows above the dock, which leaves a strip of wallpaper around it.
    pub reserve_space: bool,
    /// Pinned apps, left to right: shortcuts, programs, or `shell:AppsFolder\...`.
    pub pinned: Vec<String>,
    /// Whether the pins from the Windows taskbar have been copied over. Happens once.
    pub pins_imported: bool,
}

/// Goes up when a default changes that is already saved in everybody's file.
const VERSION: u32 = 4;

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            start_with_windows: false,
            look: Look::default(),
            dock: Dock::default(),
            start: Start::default(),
            notch: NotchStyle::default(),
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self { glass_color: "auto".into(), glass_strength: 45, glass: GlassMode::Auto, font: "auto".into() }
    }
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            enabled: true,
            gap: 12,
            icon_size: 36,
            corner_radius: 18,
            auto_hide: true,
            reserve_space: false,
            pinned: Vec::new(),
            pins_imported: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    /// Open our Start menu with the Windows key. Off, the key belongs to Windows.
    pub windows_key: bool,
    /// Show pinned apps. Off hides them without forgetting them.
    pub show_pinned: bool,
    /// Pinned apps, by the id Windows gives them.
    pub pinned: Vec<String>,
}

impl Default for Start {
    fn default() -> Self {
        Self { windows_key: false, show_pinned: true, pinned: Vec::new() }
    }
}

const HEADER: &str = "# Custom Desktop settings. Save this file and changes apply right away.\n\n";

impl Settings {
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_any(text).map(|(settings, _)| settings)
    }

    /// Also says whether old defaults were replaced.
    fn parse_any(text: &str) -> Result<(Self, bool), String> {
        let mut settings: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        // The first version wrote every default into the file. A file without the pins was typed
        // by somebody, who meant it.
        let outdated = settings.version < VERSION && settings.dock.pins_imported;
        if outdated {
            let (dock, new) = (&mut settings.dock, Dock::default());
            let (icon_size, corner_radius) = if settings.version < 1 { (32, 16) } else { (44, 22) };
            if settings.version < 1 {
                dock.reserve_space = false;
            }
            if settings.version < 2 {
                if dock.icon_size == icon_size {
                    dock.icon_size = new.icon_size;
                }
                if dock.corner_radius == corner_radius {
                    dock.corner_radius = new.corner_radius;
                }
                if settings.notch.width == 140 {
                    settings.notch.width = NotchStyle::default().width;
                }
            }
            let (notch, new) = (&mut settings.notch, NotchStyle::default());
            let before = [Item::Weather, Item::Clock, Item::Music, Item::Battery];
            let clock_only = settings.version < 3 && notch.resting == Items::new([Item::Clock]);
            if clock_only || notch.resting == Items::new(before) {
                notch.resting = new.resting;
            }
            let before =
                [Item::Date, Item::Clock, Item::Wifi, Item::Bluetooth, Item::NowPlaying, Item::Volume];
            if notch.expanded == Items::new(before) {
                notch.expanded = new.expanded;
            }
        }
        settings.version = VERSION.max(settings.version);
        Ok((settings.clamped(), outdated))
    }

    /// Out-of-range numbers are pulled back to something usable instead of being refused.
    fn clamped(mut self) -> Self {
        self.look.glass_strength = self.look.glass_strength.min(100);
        self.dock.gap = self.dock.gap.min(64);
        self.dock.icon_size = self.dock.icon_size.clamp(16, 96);
        self.dock.corner_radius = self.dock.corner_radius.min(48);
        self
    }

    pub fn to_text(&self) -> String {
        let body = toml::to_string_pretty(self).expect("settings are always valid TOML");
        format!("{HEADER}{body}")
    }

    /// Reads the file, creating it on first run. A broken file is reported and left untouched.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let (settings, outdated) = Self::parse_any(&text)?;
                // Written down, so that choosing the old value from now on is respected.
                if outdated && let Err(error) = settings.save(path) {
                    log::warn!("could not update the settings file: {error}");
                }
                Ok(settings)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let settings = Self::default();
                settings.save(path).map_err(|error| error.to_string())?;
                Ok(settings)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Writes to a second file first, so a crash halfway cannot leave half a settings file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let draft = path.with_extension("toml.new");
        std::fs::write(&draft, self.to_text())?;
        std::fs::rename(&draft, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cd-settings-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn defaults_survive_a_round_trip() {
        let settings = Settings::default();
        assert_eq!(Settings::parse(&settings.to_text()).unwrap(), settings);
    }

    #[test]
    fn missing_values_use_defaults() {
        let settings = Settings::parse("[dock]\ngap = 20\n").unwrap();
        assert_eq!(settings.dock.gap, 20);
        assert_eq!(settings.dock.icon_size, Dock::default().icon_size);
    }

    /// What the first version saved on its first start.
    const FIRST_VERSION: &str = "[dock]\nenabled = true\ngap = 12\nicon_size = 32\ncorner_radius = 16\n\
        reserve_space = true\npinned = ['a.lnk']\npins_imported = true\n";

    #[test]
    fn old_defaults_are_replaced_once() {
        let path = temp("old-defaults");
        std::fs::write(&path, FIRST_VERSION).unwrap();
        let mut settings = Settings::load(&path).unwrap();
        let expected = Dock { pinned: vec!["a.lnk".into()], pins_imported: true, ..Dock::default() };
        assert_eq!(settings.dock, expected);
        settings.dock.reserve_space = true;
        settings.dock.icon_size = 32;
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
    }

    #[test]
    fn sizes_from_before_the_notch_grew_are_replaced() {
        let old = "version = 1\n[dock]\nicon_size = 44\ncorner_radius = 22\nreserve_space = true\n\
            pins_imported = true\n[notch]\nwidth = 140\nresting = ['clock']\n";
        let new = Settings::parse(old).unwrap();
        assert_eq!((new.dock.icon_size, new.dock.corner_radius, new.notch.width), (36, 18, 200));
        assert!(new.dock.reserve_space && new.notch.resting.contains(Item::Music));
        let own = old.replace("44", "40").replace("140", "180").replace("= 22", "= 9");
        let kept = Settings::parse(&own).unwrap();
        assert_eq!((kept.dock.icon_size, kept.dock.corner_radius, kept.notch.width), (40, 9, 180));
        let newer = |version| Settings::parse(&old.replace("version = 1", version)).unwrap();
        assert_eq!(newer("version = 2").dock.icon_size, 44);
        assert!(newer("version = 2").notch.resting.contains(Item::Music));
        assert_eq!(newer("version = 3").notch.resting, Items::new([Item::Clock]));
    }

    #[test]
    fn timers_and_files_join_a_notch_that_was_never_changed() {
        let old = "version = 3\n[dock]\npins_imported = true\n[notch]\n\
            resting = ['weather', 'clock', 'music', 'battery']\n\
            expanded = ['date', 'clock', 'wifi', 'bluetooth', 'now-playing', 'volume']\n";
        assert_eq!(Settings::parse(old).unwrap().notch, NotchStyle::default());
        let own = Settings::parse(&old.replace("'date', ", "").replace("'music', ", "")).unwrap().notch;
        assert!(!own.has(Item::Timers) && !own.has(Item::Files));
    }

    #[test]
    fn own_choices_survive_new_defaults() {
        let old = FIRST_VERSION.replace("icon_size = 32", "icon_size = 50").replace("= 16", "= 8");
        let dock = Settings::parse(&old).unwrap().dock;
        assert_eq!((dock.icon_size, dock.corner_radius), (50, 8));
        assert!(Settings::parse("[dock]\nreserve_space = true").unwrap().dock.reserve_space);
    }

    #[test]
    fn the_windows_key_is_only_taken_when_asked() {
        assert!(!Settings::default().start.windows_key);
        assert!(!Settings::parse("[start]\npinned = [\"Steam\"]\n").unwrap().start.windows_key);
        assert!(Settings::parse("[start]\nwindows_key = true\n").unwrap().start.windows_key);
    }

    #[test]
    fn the_notch_is_on_unless_switched_off() {
        assert!(Settings::parse("[notch]\nwidth = 200\n").unwrap().notch.enabled);
        assert!(!Settings::parse("[notch]\nenabled = false\n").unwrap().notch.enabled);
    }

    #[test]
    fn the_kind_of_glass_can_be_forced() {
        assert_eq!(Settings::default().look.glass, GlassMode::Auto);
        assert_eq!(Settings::parse("[look]\nglass = 'simple'\n").unwrap().look.glass, GlassMode::Simple);
    }

    #[test]
    fn settings_from_a_newer_version_still_load() {
        assert!(Settings::parse("from_the_future = true\n").is_ok());
    }

    #[test]
    fn silly_numbers_are_pulled_back() {
        let settings = Settings::parse("[dock]\nicon_size = 5000\ngap = 900\n").unwrap();
        assert_eq!((settings.dock.icon_size, settings.dock.gap), (96, 64));
    }

    #[test]
    fn first_run_creates_the_file() {
        let path = temp("first-run");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        assert!(path.exists());
    }

    #[test]
    fn a_broken_file_is_reported_and_kept() {
        let path = temp("broken");
        std::fs::write(&path, "dock = oops").unwrap();
        assert!(Settings::load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "dock = oops");
    }

    #[test]
    fn saving_replaces_the_old_file() {
        let path = temp("replace");
        let mut settings = Settings::default();
        settings.save(&path).unwrap();
        settings.dock.gap = 30;
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap().dock.gap, 30);
    }
}
