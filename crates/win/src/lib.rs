//! Small, safe wrappers around the parts of Windows the app and the guard share.
#![cfg(windows)]

pub mod autostart;
pub mod http;
pub mod instance;
pub mod location;
pub mod taskbar;
pub mod wake;
pub mod watch;

/// The hidden window's class name, which is how `--quit` finds the running app.
pub const WINDOW_CLASS: windows::core::PCWSTR = windows::core::w!("CustomDesktop.Main");
