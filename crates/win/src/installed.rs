//! The installed apps, from the same list Windows' own Start menu shows. It has both Store apps and
//! desktop apps.

use std::collections::HashSet;
use std::path::PathBuf;

use cd_core::start::{App, skip};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_LocalAppData, FOLDERID_Programs,
    IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SHGetKnownFolderPath,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{GUID, HSTRING, PWSTR};

/// Shell lists need COM on the thread that reads them.
struct Com(bool);

impl Com {
    fn start() -> Self {
        // Fails only when this thread already uses COM in another way, which works just as well.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Copies a text Windows made for us and gives its memory back.
fn take(text: PWSTR) -> String {
    unsafe {
        let copy = text.to_hstring().to_string_lossy();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

/// Every app, in no particular order. This can take a moment, so call it away from the thread that
/// draws.
pub fn list() -> windows::core::Result<Vec<App>> {
    let _com = Com::start();
    let mut apps = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut batch = [const { None::<IShellItem> }; 32];
            let mut count = 0;
            items.Next(&mut batch, Some(&mut count))?;
            if count == 0 {
                return Ok(apps);
            }
            for item in batch.into_iter().flatten() {
                // One broken entry should not hide all the others.
                let (Ok(name), Ok(id)) = (
                    item.GetDisplayName(SIGDN_NORMALDISPLAY),
                    item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING),
                ) else {
                    continue;
                };
                let app = App { name: take(name), id: take(id) };
                if !skip::is_extra(&app) && seen.insert(app.id.clone()) {
                    apps.push(app);
                }
            }
        }
    }
}

/// How long it must stay quiet before an install counts as finished.
const QUIET: u32 = 2_000;
/// Windows sometimes needs longer to update its own list, so there is one more look after this.
const LATER: u32 = 15_000;

/// Calls `changed` after apps were installed or removed, and once more a little later. Call `list`
/// again then, and compare, because it can also be a false alarm.
///
/// Desktop apps add a shortcut to one of the two Start menu folders, and every Store app gets a folder
/// of its own in `Packages`. The thread sleeps until Windows reports a change in one of them.
pub fn watch(changed: impl Fn() + Send + 'static) -> std::io::Result<()> {
    let places = [
        known_folder(&FOLDERID_Programs).map(|path| (path, true)),
        known_folder(&FOLDERID_CommonPrograms).map(|path| (path, true)),
        known_folder(&FOLDERID_LocalAppData).map(|path| (path.join("Packages"), false)),
    ];
    watch_places(places.into_iter().flatten().collect(), QUIET, LATER, changed)
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(|path| take(path).into())
}

/// Each place says whether the folders inside it count too.
fn watch_places(
    places: Vec<(PathBuf, bool)>,
    quiet: u32,
    later: u32,
    changed: impl Fn() + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new().name("installed-watch".into()).spawn(move || {
        let handles: Vec<HANDLE> = places
            .iter()
            .filter_map(|(path, inside)| {
                let events = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME;
                unsafe { FindFirstChangeNotificationW(&HSTRING::from(path.as_path()), *inside, events) }.ok()
            })
            .collect();
        if handles.is_empty() {
            return log::error!("cannot watch for installed apps");
        }
        wait_for_changes(&handles, quiet, later, changed);
        handles.into_iter().for_each(|handle| {
            let _ = unsafe { FindCloseChangeNotification(handle) };
        });
    })?;
    Ok(())
}

/// Returns only when Windows stops reporting changes.
fn wait_for_changes(handles: &[HANDLE], quiet: u32, later: u32, changed: impl Fn()) {
    // What to wait for next: a change, then quiet, then the later look.
    let mut wait = INFINITE;
    loop {
        let event = unsafe { WaitForMultipleObjects(handles, false, wait) };
        if event == WAIT_TIMEOUT {
            changed();
            wait = if wait == quiet { later } else { INFINITE };
            continue;
        }
        let Some(handle) = handles.get(event.0.wrapping_sub(WAIT_OBJECT_0.0) as usize) else {
            return log::error!(
                "stopped watching for installed apps: {}",
                windows::core::Error::from_thread()
            );
        };
        if let Err(error) = unsafe { FindNextChangeNotification(*handle) } {
            return log::error!("stopped watching for installed apps: {error}");
        }
        wait = quiet;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use cd_core::start::search::Index;
    use windows::Win32::UI::Shell::SHCreateItemFromParsingName;

    use super::*;

    /// Straight to the output, so the numbers are in the log of a passing test too.
    fn report(text: String) {
        let _ = writeln!(std::io::stderr(), "installed apps: {text}");
    }

    #[test]
    fn finds_apps_that_windows_can_open() {
        let started = Instant::now();
        let apps = list().unwrap();
        let first = started.elapsed();
        let started = Instant::now();
        list().unwrap();
        report(format!("{} found in {first:?}, again in {:?}", apps.len(), started.elapsed()));
        assert!(!apps.is_empty());

        let _com = Com::start();
        let index = Index::new(apps);
        let broken: Vec<_> = index
            .apps()
            .iter()
            .filter(|entry| {
                let target = HSTRING::from(entry.target());
                unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&target, None) }.is_err()
            })
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(broken.is_empty(), "Windows does not know {broken:?}");
    }

    #[test]
    fn the_start_menu_folders_exist() {
        for id in [&FOLDERID_Programs, &FOLDERID_CommonPrograms, &FOLDERID_LocalAppData] {
            assert!(known_folder(id).is_some_and(|path| path.is_dir()));
        }
    }

    #[test]
    fn hears_about_a_new_shortcut_and_looks_twice() {
        let folder = std::env::temp_dir().join(format!("cd-installed-{}", std::process::id()));
        let inside = folder.join("Some Company");
        std::fs::create_dir_all(&inside).unwrap();
        let (send, changes) = mpsc::channel();
        let places = vec![(folder.join("missing"), false), (folder.clone(), true)];
        watch_places(places, 100, 200, move || {
            let _ = send.send(());
        })
        .unwrap();

        // Nothing changed, so nothing is reported. This also gives the thread time to start.
        assert!(changes.recv_timeout(Duration::from_millis(500)).is_err());
        (0..5).for_each(|number| std::fs::write(inside.join(format!("{number}.lnk")), "").unwrap());
        let wait = Duration::from_secs(10);
        assert!(changes.recv_timeout(wait).is_ok());
        assert!(changes.recv_timeout(wait).is_ok());
        assert!(changes.recv_timeout(Duration::from_millis(600)).is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
