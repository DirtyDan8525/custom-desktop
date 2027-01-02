//! Where the screens are, and what is on them.

use cd_core::screen::{self, Edges, Seen};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITOR_DEFAULTTONULL, MONITORINFO, MONITORINFOEXW, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed, MONITORINFOF_PRIMARY, WS_CAPTION,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::sample;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub whole: RECT,
    /// Without the taskbar and everything else that reserved space.
    pub free: RECT,
    /// How much everything is enlarged. 1.5 means 150%.
    pub scale: f32,
}

pub fn edges(rect: &RECT) -> Edges {
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn scale(monitor: HMONITOR) -> f32 {
    let (mut dpi, mut unused) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) };
    dpi as f32 / 96.0
}

/// The screen that was here when we last looked. `None` for a moment while screens are being
/// switched off or on.
pub fn screen_at([left, top, right, bottom]: Edges) -> Option<Screen> {
    let middle = POINT { x: left.midpoint(right), y: top.midpoint(bottom) };
    unsafe {
        let monitor = MonitorFromPoint(middle, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let known = GetMonitorInfoW(monitor, &mut info).as_bool();
        if sample::is_split() {
            (info.rcMonitor.left, info.rcMonitor.right) = (left, right);
        }
        (known && screen::is_usable(edges(&info.rcMonitor))).then(|| Screen {
            whole: info.rcMonitor,
            free: info.rcWork,
            scale: scale(monitor),
        })
    }
}

fn until_zero(text: &[u16]) -> String {
    String::from_utf16_lossy(text.split(|unit| *unit == 0).next().unwrap_or_default())
}

/// One line per screen, for the log. The name is the model, such as `GSM5BBF`, without the serial
/// number.
pub fn describe_all() -> Vec<String> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<String>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(monitor, (&raw mut info).cast());
            let _ = EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut device, 0);
        }
        let id = until_zero(&device.DeviceID);
        let model = id.split('\\').nth(1).unwrap_or("unknown model");
        let main = if info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0 { ", primary" } else { "" };
        let RECT { left, top, right, bottom } = info.monitorInfo.rcMonitor;
        let percent = (scale(monitor) * 100.0).round();
        let (width, height) = (right - left, bottom - top);
        list.push(format!("{width}x{height} at {left},{top}, scale {percent}%, {model}{main}"));
        true.into()
    }
    let mut found: Vec<String> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    found
}

/// Store apps that are suspended, and windows on other virtual desktops, are "cloaked".
pub fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    cloaked != 0
}

/// The desktop itself, and Windows' own full-size surfaces such as Start and Task view.
const PARTS_OF_WINDOWS: [&str; 4] =
    ["Progman", "WorkerW", "Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow"];

/// `None` if nobody can see it, or if it is not really a window of its own.
pub fn describe(window: HWND) -> Option<Seen> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let (style, extra) =
            (GetWindowLongPtrW(window, GWL_STYLE) as u32, GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        // No game is see-through, but invisible overlays are. Only believe one that is being used.
        if extra & WS_EX_LAYERED.0 != 0 && window != GetForegroundWindow() {
            return None;
        }
        // Overlays of graphics drivers and chat apps lie over everything without being an app.
        if extra & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) != 0 || cloaked(window) {
            return None;
        }
        let mut class = [0u16; 64];
        GetClassNameW(window, &mut class);
        if PARTS_OF_WINDOWS.contains(&until_zero(&class).as_str()) {
            return None;
        }
        let mut place = RECT::default();
        // Without the invisible borders that windows are resized with.
        let size = size_of::<RECT>() as u32;
        let frame = (&raw mut place).cast();
        if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, frame, size).is_err() {
            GetWindowRect(window, &mut place).ok()?;
        }
        Some(Seen {
            place: edges(&place),
            maximized: IsZoomed(window).as_bool() && style & WS_CAPTION.0 == WS_CAPTION.0,
            on_top: extra & WS_EX_TOPMOST.0 != 0,
        })
    }
}

/// Every window that somebody could be looking at, from front to back, with its handle.
pub fn windows() -> Vec<(isize, Seen)> {
    unsafe extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<(isize, Seen)>) };
        list.extend(describe(window).map(|seen| (window.0 as isize, seen)));
        true.into()
    }
    let mut seen: Vec<(isize, Seen)> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut seen as isize)) };
    seen
}

/// The Windows taskbars that are there, with the one of the main screen first.
pub fn taskbars() -> Vec<(HWND, Edges)> {
    let mut found = Vec::new();
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut last = None;
        while let Ok(window) = unsafe { FindWindowExW(None, last, class, PCWSTR::null()) } {
            let mut place = RECT::default();
            let known =
                unsafe { GetWindowRect(window, &mut place).is_ok() && IsWindowVisible(window).as_bool() };
            if known {
                found.push((window, edges(&place)));
            }
            last = Some(window);
        }
    }
    found
}
