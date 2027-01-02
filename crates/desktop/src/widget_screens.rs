//! What widgets need to know about the screens, and the window for choosing pictures.

use cd_core::widget::Rect;
use cd_core::widget::placement::Monitor;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::{BOOL, PCWSTR, Result, w};

/// Makes Windows give the name of the connected screen itself, which stays the same.
const INTERFACE_NAME: u32 = 1;

fn until_zero(text: &[u16]) -> String {
    String::from_utf16_lossy(text.split(|unit| *unit == 0).next().unwrap_or_default())
}

/// Every screen that is connected now.
pub fn all() -> Vec<Monitor> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        let (mut dpi, mut unused) = (96, 96);
        unsafe {
            if !GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() {
                return true.into();
            }
            let _ = EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut device, INTERFACE_NAME);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        }
        let RECT { left, top, right, bottom } = info.monitorInfo.rcWork;
        let area = Rect::new(left as f32, top as f32, (right - left) as f32, (bottom - top) as f32);
        let mut key = until_zero(&device.DeviceID);
        if key.is_empty() {
            key = until_zero(&info.szDevice);
        }
        // Two screens can only have the same name if Windows does not know them.
        if list.iter().any(|other| other.key == key) {
            key = format!("{key} {}", list.len());
        }
        let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
        if area.width > 0.0 && area.height > 0.0 {
            list.push(Monitor { key, area, scale: dpi as f32 / 96.0, primary });
        }
        true.into()
    }
    let mut found: Vec<Monitor> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    found
}

/// Lets somebody choose pictures. Gives nothing if they change their mind.
pub fn choose_pictures(owner: Option<HWND>) -> Result<Vec<String>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(options | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.SetTitle(w!("Choose pictures"))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Pictures"),
            pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.heic;*.avif;*.bmp;*.gif;*.tif;*.tiff"),
        }])?;
        // Also fails when somebody presses Cancel.
        if dialog.Show(owner).is_err() {
            return Ok(Vec::new());
        }
        let chosen = dialog.GetResults()?;
        let mut paths = Vec::new();
        for at in 0..chosen.GetCount()? {
            let name = chosen.GetItemAt(at)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            paths.extend(name.to_string());
            CoTaskMemFree(Some(name.0.cast()));
        }
        Ok(paths)
    }
}
