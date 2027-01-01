//! Reads the files of a widget. They must sit right inside its folder and must not be too large.

use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_TEXT: u64 = 256 * 1024;
const MAX_IMAGE: u64 = 8 * 1024 * 1024;

/// Only a plain file name: no folders, no drive, no second stream, no `..`.
fn plain_name(name: &str) -> bool {
    let letters = name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    // Windows treats these names as devices, whatever the ending.
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt"));
    !name.is_empty() && letters && !device && !name.starts_with('.') && !name.ends_with('.')
}

fn check(folder: &Path, name: &str, endings: &[&str], max: u64) -> Result<PathBuf, String> {
    if !plain_name(name) {
        return Err(format!("\"{name}\" must be the name of a file in the widget's own folder"));
    }
    if !endings.iter().any(|ending| name.to_ascii_lowercase().ends_with(ending)) {
        return Err(format!("\"{name}\" must end with one of: {}", endings.join(", ")));
    }
    let path = folder.join(name);
    // This looks at the file itself, so a link that leads out of the folder is refused.
    let meta = std::fs::symlink_metadata(&path).map_err(|_| format!("there is no file \"{name}\""))?;
    if !meta.is_file() {
        return Err(format!("\"{name}\" is not a normal file"));
    }
    if meta.len() > max {
        return Err(format!("\"{name}\" is too large. The limit is {} KB", max / 1024));
    }
    Ok(path)
}

pub fn read_text(folder: &Path, name: &str) -> Result<String, String> {
    let path = check(folder, name, &[".toml"], MAX_TEXT)?;
    let file = std::fs::File::open(path).map_err(|_| format!("\"{name}\" could not be opened"))?;
    let mut text = String::new();
    file.take(MAX_TEXT)
        .read_to_string(&mut text)
        .map_err(|_| format!("\"{name}\" could not be read as text"))?;
    // Some editors add an invisible mark at the start.
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

pub fn image(folder: &Path, name: &str) -> Result<PathBuf, String> {
    check(folder, name, &[".png", ".jpg", ".jpeg", ".webp"], MAX_IMAGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names() {
        for good in ["large.toml", "a-b_2.png"] {
            assert!(plain_name(good), "{good}");
        }
        let bad = ["", ".", "..", "../a.toml", "a/b.toml", "a\\b.toml", "/a.toml", "C:a.toml", "a.toml:x"];
        for bad in bad.into_iter().chain(["nul.toml", "COM1.png", ".hidden.toml", "a.toml.", "a b.toml"]) {
            assert!(!plain_name(bad), "{bad}");
        }
    }
}
