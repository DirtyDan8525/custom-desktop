//! Tells us when something in a folder changes. The thread sleeps until Windows wakes it.

use std::path::Path;

use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW,
    FindNextChangeNotification,
};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows::core::HSTRING;

pub fn folder(path: &Path, changed: impl Fn() + Send + 'static) -> windows::core::Result<()> {
    let path = HSTRING::from(path);
    std::thread::Builder::new()
        .name("settings-watch".into())
        .spawn(move || {
            let events = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let handle = match unsafe { FindFirstChangeNotificationW(&path, false, events) } {
                Ok(handle) => handle,
                Err(error) => return log::error!("cannot watch the settings folder: {error}"),
            };
            while unsafe { WaitForSingleObject(handle, INFINITE) } == WAIT_OBJECT_0 {
                changed();
                if let Err(error) = unsafe { FindNextChangeNotification(handle) } {
                    return log::error!("stopped watching the settings folder: {error}");
                }
            }
        })
        .map(|_| ())
        .map_err(Into::into)
}
