//! The settings file. People edit it by hand, so a mistake must never lose what was there.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::notch_style::NotchStyle;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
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
    /// Stop other windows from going underneath the dock.
    pub reserve_space: bool,
    /// Pinned apps, left to right: shortcuts, programs, or `shell:AppsFolder\...`.
    pub pinned: Vec<String>,
    /// Whether the pins from the Windows taskbar have been copied over. Happens once.
    pub pins_imported: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { glass_color: "auto".into(), glass_strength: 45, glass: GlassMode::Auto }
    }
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            enabled: true,
            gap: 12,
            icon_size: 32,
            corner_radius: 16,
            reserve_space: true,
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
        toml::from_str::<Self>(text).map(Self::clamped).map_err(|error| error.to_string())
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
            Ok(text) => Self::parse(&text),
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
