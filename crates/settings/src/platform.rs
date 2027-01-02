//! The few things only Windows can do. Elsewhere the window still opens, to work on how it looks.

#[cfg(windows)]
pub const TITLE: &str = "Custom Desktop settings";

#[cfg(windows)]
pub use windows_only::*;

#[cfg(windows)]
mod windows_only {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;

    use cd_win::{WINDOW_CLASS, instance::Instance};
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    };
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DwmSetWindowAttribute,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    };
    use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR, w};

    /// What winit calls every window it makes.
    const CLASS: PCWSTR = w!("Window Class");

    /// `None` if the window is already open, which then comes to the front.
    pub fn only_one() -> Option<Instance> {
        for _ in 0..40 {
            if let Some(instance) = Instance::claim(w!("Local\\CustomDesktop.Settings")) {
                return Some(instance);
            }
            unsafe {
                if let Ok(window) = FindWindowW(CLASS, &HSTRING::from(super::TITLE)) {
                    if IsIconic(window).as_bool() {
                        let _ = ShowWindow(window, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(window);
                    return None;
                }
            }
            // The other one is just starting or closing.
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Lets Windows put its tinted wallpaper behind the window. Needs Windows 11.
    pub fn mica(window: &slint::Window) -> bool {
        let handle = window.with_winit_window(|window| {
            let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else { return None };
            Some(HWND(handle.hwnd.get() as _))
        });
        let Some(Some(window)) = handle else { return false };
        let kind = DWMSBT_MAINWINDOW;
        unsafe { DwmSetWindowAttribute(window, DWMWA_SYSTEMBACKDROP_TYPE, (&raw const kind).cast(), 4) }
            .is_ok()
    }

    /// The new Segoe came with Windows 11.
    pub fn font() -> &'static str {
        let fonts = std::env::var_os("WINDIR").map(|windows| Path::new(&windows).join("Fonts/SegUIVar.ttf"));
        if fonts.is_some_and(|font| font.exists()) { "Segoe UI Variable Text" } else { "Segoe UI" }
    }

    /// Every font with letters in it, by name. Call from a thread of its own.
    pub fn fonts() -> Vec<String> {
        let read = |installed: &IDWriteFontCollection, index| unsafe {
            let family = installed.GetFontFamily(index).ok()?;
            let font = family.GetFont(0).ok()?;
            if font.IsSymbolFont().as_bool() || !font.HasCharacter('a' as u32).ok()?.as_bool() {
                return None;
            }
            let names = family.GetFamilyNames().ok()?;
            let mut name = vec![0; names.GetStringLength(0).ok()? as usize + 1];
            names.GetString(0, &mut name).ok()?;
            name.pop();
            String::from_utf16(&name).ok().filter(|name| !name.starts_with('@'))
        };
        let mut installed = None;
        let collection = unsafe {
            DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)
                .and_then(|factory| factory.GetSystemFontCollection(&mut installed, false))
        };
        if let Err(error) = collection {
            log::warn!("could not list the fonts: {error}");
        }
        let Some(installed) = installed else { return Vec::new() };
        let count = unsafe { installed.GetFontFamilyCount() };
        let mut names: Vec<String> = (0..count).filter_map(|index| read(&installed, index)).collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        log::info!("{} fonts to choose from", names.len());
        names
    }

    /// Call from a thread of its own.
    pub fn wallpaper() -> Option<PathBuf> {
        let take = |text: PWSTR| unsafe {
            let path = text.to_string().ok().filter(|path| !path.is_empty());
            CoTaskMemFree(Some(text.0.cast()));
            path
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
            let shared = desktop.GetWallpaper(PCWSTR::null()).ok().and_then(take);
            let path = shared.or_else(|| {
                let monitor = desktop.GetMonitorDevicePathAt(0).ok().and_then(take)?;
                desktop.GetWallpaper(&HSTRING::from(monitor)).ok().and_then(take)
            });
            path.map(PathBuf::from)
        }
    }

    pub use cd_win::monitors::list as monitors;

    pub fn app_is_running() -> bool {
        unsafe { FindWindowW(WINDOW_CLASS, PCWSTR::null()) }.is_ok()
    }

    pub fn start_app() {
        let started = std::env::current_exe()
            .map(|exe| exe.with_file_name("custom-desktop.exe"))
            .and_then(|app| Command::new(app).spawn());
        if let Err(error) = started {
            log::error!("could not start Custom Desktop: {error}");
        }
    }

    pub fn open_in_editor(file: &Path) {
        if let Err(error) = Command::new("notepad.exe").arg(file).spawn() {
            log::error!("could not open the settings file: {error}");
        }
    }
}

#[cfg(not(windows))]
pub use elsewhere::*;

#[cfg(not(windows))]
mod elsewhere {
    use std::path::{Path, PathBuf};

    use cd_core::monitors::Monitor;

    pub fn only_one() -> Option<()> {
        Some(())
    }

    pub fn mica(_: &slint::Window) -> bool {
        false
    }

    pub fn font() -> &'static str {
        "Inter"
    }

    pub fn fonts() -> Vec<String> {
        ["DejaVu Serif", "Inter", "Inter Display"].map(Into::into).into()
    }

    pub fn wallpaper() -> Option<PathBuf> {
        std::env::var_os("WALLPAPER").map(PathBuf::from)
    }

    pub fn monitors() -> Vec<Monitor> {
        let monitor =
            |name: &str, area, primary| Monitor { id: name.into(), name: name.into(), area, primary };
        vec![
            monitor("LG 27", [0, 0, 2560, 1440], true),
            monitor("Acer 24", [320, -1080, 2240, 0], false),
            monitor("Samsung 24", [-1080, -300, 0, 1620], false),
        ]
    }

    pub fn app_is_running() -> bool {
        std::env::var_os("APP_IS_CLOSED").is_none()
    }

    pub fn start_app() {}

    pub fn open_in_editor(_: &Path) {}
}
