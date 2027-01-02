//! The desktop app.
//!
//! `custom-desktop.exe`         starts the guard, which starts the app
//! `custom-desktop.exe --run`   the app itself, started by the guard
//! `custom-desktop.exe --quit`  asks the running app to close
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod apps;
#[cfg(windows)]
mod clock;
#[cfg(windows)]
mod cover;
#[cfg(windows)]
mod dock;
#[cfg(windows)]
mod dock_view;
#[cfg(windows)]
mod edge;
#[cfg(windows)]
mod fullscreen;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod monitor;
#[cfg(windows)]
mod notch;
#[cfg(windows)]
mod notch_view;
#[cfg(windows)]
mod pen;
#[cfg(windows)]
mod personal;
#[cfg(windows)]
mod report;
#[cfg(windows)]
mod sample;
#[cfg(windows)]
mod studio;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod widget_data;
#[cfg(windows)]
mod widget_editor;
#[cfg(windows)]
mod widget_menu;
#[cfg(windows)]
mod widget_pen;
#[cfg(windows)]
mod widget_pictures;
#[cfg(windows)]
mod widget_screens;
#[cfg(windows)]
mod widget_view;
#[cfg(windows)]
mod widgets;

#[cfg(windows)]
fn main() {
    let code = match std::env::args().nth(1).as_deref() {
        Some("--run") => app::run(),
        Some("--quit") => app::quit_running(),
        _ => app::start_guard(),
    };
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {}
