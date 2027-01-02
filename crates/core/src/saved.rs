//! Small files that a feature writes for itself and reads back after a restart.

use std::io;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Starts empty without a file. A file that cannot be read is kept next to it as `.broken`, so
/// the next save does not destroy it. The log never gets what is inside.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return T::default(),
        Err(error) => {
            log::error!("cannot read {}: {error}", name(path));
            return T::default();
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|error| {
        log::error!("{} is damaged at line {}, starting empty", name(path), error.line());
        let _ = std::fs::rename(path, path.with_extension("broken"));
        T::default()
    })
}

/// Written next to the old file first, so losing power halfway never loses both.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let draft = path.with_extension("new");
    std::fs::write(&draft, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&draft, path)
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_damaged_file() {
        let folder = std::env::temp_dir().join(format!("cd-saved-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("list.json");
        assert_eq!(load::<Vec<u32>>(&path).len(), 0);
        save(&path, &vec![1, 2]).unwrap();
        assert_eq!(load::<Vec<u32>>(&path), [1, 2]);
        std::fs::write(&path, "[1, 2").unwrap();
        assert_eq!(load::<Vec<u32>>(&path).len(), 0);
        assert_eq!(std::fs::read_to_string(folder.join("list.broken")).unwrap(), "[1, 2");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
