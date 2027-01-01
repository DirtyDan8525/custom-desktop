//! A file that says "we hid the Windows taskbar, and this is how it was before".
//!
//! It is written before the taskbar is hidden and removed after it is back, so a crash or a
//! power cut in between always leaves enough behind to undo it.

use std::io;
use std::path::Path;

const PREFIX: &str = "appbar-state=";

pub fn write(path: &Path, original_state: u32) -> io::Result<()> {
    if path.exists() {
        // The first value is the real original. A second hide would only see our own change.
        return Ok(());
    }
    std::fs::write(path, format!("{PREFIX}{original_state}\n"))
}

/// `None` means the taskbar was not hidden by us. `Some(None)` means it was, but the saved
/// state cannot be read, so the caller should fall back to a visible taskbar.
pub fn read(path: &Path) -> Option<Option<u32>> {
    if !path.exists() {
        return None;
    }
    let text = std::fs::read_to_string(path).unwrap_or_default();
    Some(text.trim().strip_prefix(PREFIX).and_then(|value| value.parse().ok()))
}

pub fn clear(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("cd-marker-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn round_trip() {
        let path = temp("round-trip");
        assert_eq!(read(&path), None);
        write(&path, 2).unwrap();
        assert_eq!(read(&path), Some(Some(2)));
        clear(&path).unwrap();
        assert_eq!(read(&path), None);
        clear(&path).unwrap();
    }

    #[test]
    fn second_hide_keeps_the_first_state() {
        let path = temp("second-hide");
        write(&path, 2).unwrap();
        write(&path, 1).unwrap();
        assert_eq!(read(&path), Some(Some(2)));
        clear(&path).unwrap();
    }

    #[test]
    fn damaged_marker_still_means_hidden() {
        let path = temp("damaged");
        std::fs::write(&path, "???").unwrap();
        assert_eq!(read(&path), Some(None));
        clear(&path).unwrap();
    }
}
