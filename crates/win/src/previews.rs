//! Live pictures of other windows, drawn by Windows itself into one of ours. They cost us nothing
//! per frame, and we never get to see what is in them.

use cd_core::previews::{Place, Size};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsIconic, WINDOWPLACEMENT};

/// Gone when dropped.
pub struct Previews(Vec<Option<Preview>>);

struct Preview {
    window: HWND,
    picture: isize,
}

impl Previews {
    /// Nothing shows before `show`. `host` must be a top level window of ours. The pictures are
    /// always drawn on top of everything else in it.
    pub fn open(host: HWND, windows: &[HWND]) -> Self {
        let open = |window: &HWND| {
            // Fails for a window that closed a moment ago.
            let picture = unsafe { DwmRegisterThumbnail(host, *window) }.ok()?;
            Some(Preview { window: *window, picture })
        };
        Self(windows.iter().map(open).collect())
    }

    /// For `cd_core::previews::row`, in the same order as the windows. Nothing at all for a window
    /// that closed.
    pub fn sizes(&self) -> Vec<Size> {
        self.0.iter().map(|preview| preview.as_ref().map(Preview::size).unwrap_or_default()).collect()
    }

    /// The pictures of the row, moved to where the row is in `host`. What has no place is hidden.
    /// `opacity` goes from 0 to 1.
    pub fn show(&self, places: &[Place], opacity: f32) {
        for (index, preview) in self.0.iter().enumerate() {
            let Some(preview) = preview else { continue };
            let place = places.get(index).copied();
            let Place { x, y, size } = place.unwrap_or_default();
            let about = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                rcDestination: RECT { left: x, top: y, right: x + size.width, bottom: y + size.height },
                opacity: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
                fVisible: place.is_some().into(),
                ..Default::default()
            };
            // Fails when the window closed in the meantime. Its picture is gone by itself then.
            let _ = unsafe { DwmUpdateThumbnailProperties(preview.picture, &about) };
        }
    }
}

impl Preview {
    fn size(&self) -> Size {
        // A minimized window only counts as its small title bar, so ask how big it will be again.
        if unsafe { IsIconic(self.window) }.as_bool() {
            let mut place =
                WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if unsafe { GetWindowPlacement(self.window, &mut place) }.is_ok() {
                let normal = place.rcNormalPosition;
                return Size { width: normal.right - normal.left, height: normal.bottom - normal.top };
            }
        }
        let size = unsafe { DwmQueryThumbnailSourceSize(self.picture) }.unwrap_or_default();
        Size { width: size.cx, height: size.cy }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.picture) };
    }
}
