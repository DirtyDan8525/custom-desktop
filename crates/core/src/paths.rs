//! Where the app keeps its files. Nothing personal is ever stored in the install folder.

use std::io;
use std::path::{Path, PathBuf};

pub const APP_DIR: &str = "CustomDesktop-data";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    /// `base` is the local app data folder. The data folder is separate from the install
    /// folder so that updating or uninstalling cannot touch settings.
    pub fn under(base: &Path) -> Self {
        Self { root: base.join(APP_DIR) }
    }

    pub fn from_env() -> Option<Self> {
        std::env::var_os("LOCALAPPDATA").map(|base| Self::under(Path::new(&base)))
    }

    pub fn create(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.root)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.toml")
    }

    /// What was opened from the Start menu and how often. Never leaves this PC.
    pub fn opened(&self) -> PathBuf {
        self.root.join("opened.txt")
    }

    /// Notes, tasks and the pictures that widgets show.
    pub fn widget_contents(&self) -> PathBuf {
        self.root.join("widget-contents.toml")
    }

    /// The place for the weather and the calendar addresses, encrypted.
    pub fn secrets(&self) -> PathBuf {
        self.root.join("widget-secrets.bin")
    }

    /// The widgets that come with the app.
    pub fn built_in_widgets(&self) -> PathBuf {
        self.root.join("built-in-widgets")
    }

    /// Widgets that somebody added.
    pub fn own_widgets(&self) -> PathBuf {
        self.root.join("widgets")
    }

    /// Timers, the stopwatch and reminders.
    pub fn clocks(&self) -> PathBuf {
        self.root.join("clocks.json")
    }

    /// Where the files on the shelf are. Never the files themselves.
    pub fn shelf(&self) -> PathBuf {
        self.root.join("shelf.json")
    }

    pub fn log(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.log"))
    }

    /// Exists only while our app has the Windows taskbar hidden.
    pub fn taskbar_marker(&self) -> PathBuf {
        self.root.join("taskbar-hidden")
    }
}
