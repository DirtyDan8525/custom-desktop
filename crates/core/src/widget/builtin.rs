//! The widgets that come with the app. They are inside the program, and are written to a folder on
//! the first start, where they also serve as examples.

use std::io;
use std::path::Path;

macro_rules! files {
    ($($folder:literal: $($name:literal)*;)*) => {
        &[$($((
            $folder,
            concat!($name, ".toml"),
            include_str!(concat!("../../../../widgets/", $folder, "/", $name, ".toml")),
        ),)*)*]
    };
}

const FILES: &[(&str, &str, &str)] = files! {
    "batteries": "widget" "list" "tiles";
    "calendar": "widget" "month" "upcoming";
    "clock": "widget" "dial" "large";
    "notes": "widget" "glass" "paper";
    "now-playing": "widget" "bar" "cover";
    "pc-stats": "widget" "bars" "numbers";
    "pictures": "widget" "bubble" "pile";
    "to-do": "widget" "list";
    "visualizer": "widget" "bars" "wave";
    "weather": "widget" "days" "picture" "simple";
};

/// Writes the files that are missing or from another version.
pub fn unpack(to: &Path) -> io::Result<()> {
    for (folder, name, text) in FILES {
        let folder = to.join(folder);
        let path = folder.join(name);
        if std::fs::read_to_string(&path).is_ok_and(|old| old == *text) {
            continue;
        }
        std::fs::create_dir_all(&folder)?;
        std::fs::write(path, text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::manifest::load_all;
    use super::*;

    #[test]
    fn nothing_is_left_out() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../widgets");
        let files = |folder: &Path| std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path());
        let all =
            files(&source).filter(|path| path.is_dir()).flat_map(|folder| files(&folder).collect::<Vec<_>>());
        assert_eq!(all.count(), FILES.len());
    }

    #[test]
    fn they_work_after_unpacking() {
        let to = std::env::temp_dir().join(format!("cd-builtin-{}", std::process::id()));
        unpack(&to).unwrap();
        std::fs::write(to.join("clock/dial.toml"), "old").unwrap();
        unpack(&to).unwrap();
        let widgets = load_all(&to);
        assert_eq!(widgets.len(), 10);
        assert!(widgets.iter().all(Result::is_ok));
        let _ = std::fs::remove_dir_all(&to);
    }
}
