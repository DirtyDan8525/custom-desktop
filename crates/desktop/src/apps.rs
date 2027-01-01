//! Finding apps and their windows, and opening, switching and closing them.

use std::path::{Path, PathBuf};

use cd_core::dock::{AppId, Pin, Window};
use cd_core::tint;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
    HBITMAP, ReleaseDC,
};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_TargetParsingPath};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    DesktopWallpaper, IDesktopWallpaper, IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName,
    SIIGBF, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL, SetForegroundWindow, ShowWindowAsync, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

const APPS_FOLDER: &str = "shell:AppsFolder\\";

/// Copies and frees a string Windows gave us.
fn take(text: PWSTR) -> Option<String> {
    let copy = unsafe { text.to_string() }.ok().filter(|copy| !copy.is_empty());
    unsafe { CoTaskMemFree(Some(text.0 as _)) };
    copy
}

fn file_name(path: &str) -> String {
    Path::new(path).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The same windows Alt+Tab shows.
fn belongs_in_dock(window: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(window).as_bool() || GetWindowTextLengthW(window) == 0 {
            return false;
        }
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        if style & WS_EX_APPWINDOW.0 == 0 {
            let owned = GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
            if owned || style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
                return false;
            }
        }
        // Store apps that are suspended, and windows on other virtual desktops, are "cloaked".
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        cloaked == 0
    }
}

fn window_app_id(window: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(window).ok()?;
        let mut value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok().and_then(take);
        let _ = PropVariantClear(&mut value);
        text
    }
}

fn window_program(window: HWND) -> Option<String> {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut buffer = vec![0u16; 1024];
        let mut length = buffer.len() as u32;
        let read =
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(handle);
        read.ok()?;
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

pub fn title(window: isize) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetWindowTextW(HWND(window as _), &mut buffer) };
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn describe(window: HWND) -> Window {
    let handle = window.0 as isize;
    let (id, program) = (window_app_id(window), window_program(window));
    // Store apps all run inside the same Windows program, so only their id says what they are.
    let store_app = id.as_ref().filter(|id| id.contains('!'));
    let (name, launch) = match (store_app, &program) {
        (Some(id), _) => (title(handle), format!("{APPS_FOLDER}{id}")),
        (None, Some(program)) => (file_name(program), program.clone()),
        (None, None) => (title(handle), String::new()),
    };
    let program = if store_app.is_some() { None } else { program };
    Window { handle, app: AppId::new(id, program), name, launch }
}

/// `known` saves asking Windows about the same window again on every change.
pub fn windows(known: &[Window]) -> Vec<Window> {
    unsafe extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        if belongs_in_dock(window) {
            list.push(window);
        }
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found
        .into_iter()
        .map(|window| {
            let seen = known.iter().find(|known| known.handle == window.0 as isize);
            seen.cloned().unwrap_or_else(|| describe(window))
        })
        .collect()
}

pub fn read_pin(launch: &str) -> Pin {
    if let Some(id) = launch.strip_prefix(APPS_FOLDER) {
        let name = id.split(['_', '!']).next().unwrap_or(id).to_string();
        return Pin { app: AppId::new(Some(id.into()), None), name, launch: launch.into() };
    }
    let mut id = None;
    let mut program = Some(launch.to_string());
    if launch.to_lowercase().ends_with(".lnk") {
        let shortcut: windows::core::Result<IShellItem2> =
            unsafe { SHCreateItemFromParsingName(&HSTRING::from(launch), None) };
        let read =
            |key| shortcut.as_ref().ok().and_then(|item| unsafe { item.GetString(key) }.ok()).and_then(take);
        id = read(&PKEY_AppUserModel_ID);
        program = read(&PKEY_Link_TargetParsingPath);
    }
    Pin { app: AppId::new(id, program), name: file_name(launch), launch: launch.into() }
}

/// The apps pinned to the Windows taskbar right now.
pub fn windows_taskbar_pins() -> Vec<String> {
    let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) else { return Vec::new() };
    let folder = roaming.join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut pins: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("lnk")))
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    pins.sort_by_key(|path| path.to_lowercase());
    pins
}

pub fn launch(target: &str) {
    let path = HSTRING::from(target);
    let result =
        unsafe { ShellExecuteW(None, w!("open"), &path, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if result.0 as isize <= 32 {
        log::error!("could not open {target}");
    }
}

pub fn activate(window: isize) {
    let window = HWND(window as _);
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

pub fn minimize(window: isize) {
    let _ = unsafe { ShowWindowAsync(HWND(window as _), SW_MINIMIZE) };
}

pub fn close(window: isize) {
    let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// An icon as premultiplied BGRA pixels, top row first.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub fn icon(target: &str, size: i32) -> Option<Picture> {
    picture(target, size, SIIGBF_ICONONLY)
}

/// A small copy of the wallpaper, or `None` if the background is a plain color.
fn wallpaper() -> Option<Picture> {
    let path = unsafe {
        let desktop: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
        // No monitor means "the one picture on all of them", so fall back to the first monitor's.
        desktop.GetWallpaper(PCWSTR::null()).ok().and_then(take).or_else(|| {
            let monitor = desktop.GetMonitorDevicePathAt(0).ok().and_then(take)?;
            desktop.GetWallpaper(&HSTRING::from(monitor)).ok().and_then(take)
        })?
    };
    picture(&path, 48, SIIGBF_THUMBNAILONLY)
}

pub fn glass_color(setting: &str) -> tint::Color {
    tint::parse(setting)
        .or_else(|| wallpaper().map(|picture| tint::from_picture(&picture.pixels)))
        .unwrap_or(tint::NEUTRAL)
}

fn picture(target: &str, size: i32, kind: SIIGBF) -> Option<Picture> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(target), None).ok()?;
        let bitmap = item.GetImage(SIZE { cx: size, cy: size }, kind).ok()?;
        let picture = read_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        picture
    }
}

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Picture> {
    unsafe {
        let mut shape = BITMAP::default();
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut shape).cast())) == 0 {
            return None;
        }
        let (width, height) = (shape.bmWidth, shape.bmHeight.abs());
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        if rows == 0 {
            return None;
        }
        // Very old icons have no transparency at all and would come out invisible.
        if pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel[3] = 255);
        }
        Some(Picture { width: width as u32, height: height as u32, pixels })
    }
}
