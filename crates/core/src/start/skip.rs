//! Installers put more than apps in the Start menu. This spots the extras nobody searches for.

use super::App;
use super::text::fold;

/// Help files, web pages and other things that open in some other app.
const DOCUMENTS: &[&str] = &[
    "chm", "css", "doc", "docx", "gif", "hlp", "htm", "html", "ini", "jpg", "log", "md", "mht", "pdf", "png",
    "rtf", "txt", "url", "website", "xml", "xps",
];

/// "Uninstall" in the languages installers use most.
const UNINSTALL: &[&str] =
    &["uninstall", "uninst", "deinstallieren", "desinstaller", "desinstalar", "disinstalla", "verwijderen"];

pub fn is_extra(app: &App) -> bool {
    let name = fold(&app.name);
    let id = fold(&app.id);
    let file = id.rsplit(['\\', '/']).next().unwrap_or_default();

    // A name that starts like this is a text Windows failed to look up.
    name.trim().is_empty()
        || id.is_empty()
        || name.starts_with("ms-resource:")
        || id.starts_with("http:")
        || id.starts_with("https:")
        || is_document(&id, file)
        || is_uninstaller(&name, file)
        || is_notes(&name)
}

/// Only for real paths. A Store id can end in something that looks like a file type.
fn is_document(id: &str, file: &str) -> bool {
    id.contains('\\') && file.rsplit_once('.').is_some_and(|(_, kind)| DOCUMENTS.contains(&kind))
}

/// "Uninstall Foo" and "Foo Uninstall", but not apps such as "Revo Uninstaller".
fn is_uninstaller(name: &str, file: &str) -> bool {
    let mut words = name.split_whitespace();
    let first = words.next().unwrap_or_default();
    let last = words.next_back().unwrap_or(first);
    UNINSTALL.contains(&first)
        || UNINSTALL.contains(&last)
        || (file.starts_with("unins") && file.ends_with(".exe"))
}

fn is_notes(name: &str) -> bool {
    let joined: String = name.chars().filter(|letter| letter.is_alphanumeric()).collect();
    ["readme", "releasenotes", "changelog"].iter().any(|notes| joined.contains(notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(name: &str, id: &str) -> bool {
        is_extra(&App { name: name.into(), id: id.into() })
    }

    #[test]
    fn apps_stay() {
        for (name, id) in [
            ("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            ("Command Prompt", "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\cmd.exe"),
            ("Google Chrome", "Chrome"),
            ("Revo Uninstaller", "{6D809377-6AF0-444B-8957-A3773F02200E}\\VS Revo Group\\RevoUnin.exe"),
            ("Geek Uninstaller", "C:\\Tools\\geek.exe"),
            ("Half-Life 2", "steam://rungameid/220"),
            ("Event Viewer", "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\eventvwr.msc"),
            ("Notes", "Some.Company.Notes.md"),
        ] {
            assert!(!extra(name, id), "{name}");
        }
    }

    #[test]
    fn extras_go() {
        for (name, id) in [
            ("Uninstall Git", "{6D809377-6AF0-444B-8957-A3773F02200E}\\Git\\unins000.exe"),
            ("Remove It", "C:\\Games\\It\\unins001.exe"),
            ("WinRAR uninstall", "C:\\x\\setup.exe"),
            ("Désinstaller VLC", "C:\\x\\setup.exe"),
            ("Uninstall", "C:\\x\\setup.exe"),
            ("Foo Read Me", "C:\\Foo\\notes.exe"),
            ("Release Notes", "VideoLAN.Notes"),
            ("Node.js website", "https://nodejs.org/"),
            ("Python Manuals", "C:\\Python\\Doc\\index.html"),
            ("7-Zip Help", "{6D809377-6AF0-444B-8957-A3773F02200E}\\7-Zip\\7-zip.chm"),
            ("Visit us", "C:\\Foo\\Foo.URL"),
            ("ms-resource:AppName", "Foo!App"),
            (" ", "Foo"),
        ] {
            assert!(extra(name, id), "{name}");
        }
    }
}
