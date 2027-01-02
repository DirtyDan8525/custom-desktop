//! Small, safe wrappers around the parts of Windows the app and the guard share.
#![cfg(windows)]

pub mod alarm;
pub mod alerts;
pub mod autostart;
pub mod battery;
pub mod bluetooth;
pub mod clipboard;
pub mod desktop_layer;
pub mod http;
pub mod installed;
pub mod instance;
pub mod live;
pub mod local_time;
pub mod location;
pub mod media;
pub mod previews;
pub mod quiet;
pub mod radios;
pub mod secret;
pub mod shelf;
pub mod speakers;
pub mod start_key;
pub mod taskbar;
pub mod volume;
pub mod wake;
pub mod watch;
pub mod wifi;
mod worker;

/// The hidden window's class name, which is how `--quit` finds the running app.
pub const WINDOW_CLASS: windows::core::PCWSTR = windows::core::w!("CustomDesktop.Main");
