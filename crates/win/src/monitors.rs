//! The monitors that are on right now, recognized by their hardware. `\\.\DISPLAY1` is no help,
//! because Windows hands those numbers out again whenever a monitor comes or goes.

use cd_core::monitors::Monitor;
use cd_core::screen::is_usable;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

struct Hardware {
    /// Such as `\\.\DISPLAY1`.
    source: String,
    path: String,
    name: String,
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units.split(|unit| *unit == 0).next().unwrap_or_default())
}

fn hardware() -> Vec<Hardware> {
    let (mut paths, mut modes) = (Vec::new(), Vec::new());
    // The number can change between the two calls.
    for _ in 0..5 {
        let (mut path_count, mut mode_count) = (0, 0);
        unsafe {
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count).is_err() {
                return Vec::new();
            }
            paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            let result = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            );
            paths.truncate(path_count as usize);
            match result {
                result if result.is_ok() => break,
                ERROR_INSUFFICIENT_BUFFER => {}
                _ => return Vec::new(),
            }
        }
    }
    let names = paths.iter().filter_map(|path| unsafe {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        // The header is the first part of both.
        let known = DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
            && DisplayConfigGetDeviceInfo((&raw mut target).cast()) == 0;
        known.then(|| Hardware {
            source: text(&source.viewGdiDeviceName),
            path: text(&target.monitorDevicePath),
            name: text(&target.monitorFriendlyDeviceName),
        })
    });
    names.collect()
}

/// Empty for a moment while monitors are being switched. The app has to know about scaling per
/// monitor, or the numbers are wrong.
pub fn list() -> Vec<Monitor> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe { &mut *(list.0 as *mut Vec<HMONITOR>) }.push(monitor);
        true.into()
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut handles as isize)) };
    let hardware = hardware();
    let describe = |monitor: HMONITOR| {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let RECT { left, top, right, bottom } = unsafe {
            GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()).ok().ok()?;
            info.monitorInfo.rcMonitor
        };
        let area = [left, top, right, bottom];
        let source = text(&info.szDevice);
        let known = hardware.iter().find(|known| known.source == source && !known.path.is_empty());
        let monitor = Monitor {
            // Remote and virtual screens have no hardware.
            id: known.map_or_else(|| source.clone(), |known| known.path.clone()),
            name: known.map_or_else(String::new, |known| known.name.clone()),
            area,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        };
        is_usable(area).then_some(monitor)
    };
    handles.into_iter().filter_map(describe).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_monitor_and_tells_them_apart() {
        let found = list();
        println!("{found:#?}");
        assert_eq!(found.iter().filter(|monitor| monitor.primary).count(), 1);
        let mut ids: Vec<_> = found.iter().map(|monitor| &monitor.id).collect();
        ids.dedup();
        assert!(ids.len() == found.len() && ids.iter().all(|id| !id.is_empty()));
        assert_eq!(list(), found, "the same each time");
    }
}
