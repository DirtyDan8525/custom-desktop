//! Finds apps and settings pages while someone types.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::App;
use super::settings_pages::PAGES;
use super::text::{Fit, Text, Typed, fold};
use super::usage::Usage;

/// An app with this many points is one somebody really uses. See `usage`.
const REALLY_USED: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Setting,
}

/// Something that can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    /// What `Usage` and pins remember it by.
    pub id: String,
    title: Text,
    /// Other things it is called: everyday words for a setting, the file name for an app.
    words: Vec<Text>,
    sort_name: String,
}

impl Entry {
    /// What to hand to ShellExecuteW.
    pub fn target(&self) -> String {
        match self.kind {
            Kind::App => format!("shell:AppsFolder\\{}", self.id),
            Kind::Setting => self.id.clone(),
        }
    }

    fn new(kind: Kind, name: String, id: String, words: Vec<Text>) -> Self {
        Self { kind, title: Text::new(&name), sort_name: fold(&name), name, id, words }
    }
}

/// "cmd" for Command Prompt and "regedit" for Registry Editor.
fn file_name(id: &str) -> Option<Text> {
    let (_, file) = id.rsplit_once('\\')?;
    let (stem, kind) = file.rsplit_once('.')?;
    ["exe", "msc"].iter().any(|known| kind.eq_ignore_ascii_case(known)).then(|| Text::new(stem))
}

/// How good a result is, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    group: u8,
    fit: Fit,
    /// See `standing`.
    standing: u8,
    /// Found by one of the other words instead of the name.
    by_word: bool,
}

impl Rank {
    /// Apps come before settings, unless what was typed is exactly a setting and not an app.
    fn new(kind: Kind, fit: Fit, points: f64, by_word: bool) -> Self {
        let (fit, standing) = standing(fit, points >= REALLY_USED);
        let group = match (kind, fit) {
            (Kind::App, Fit::Exact) => 0,
            (Kind::Setting, Fit::Exact) if !by_word => 1,
            (Kind::App, Fit::Prefix | Fit::WordStart | Fit::Words | Fit::Initials) => 2,
            (Kind::Setting, Fit::Exact) => 3,
            (Kind::App, _) => 4,
            (Kind::Setting, _) => 5,
        };
        Self { group, fit, standing, by_word }
    }
}

/// Someone who opens GitHub Desktop every day means that by "desk", even if an app they never open
/// starts with it. An app they do use that starts with it still goes first.
fn standing(fit: Fit, really_used: bool) -> (Fit, u8) {
    match (fit, really_used) {
        (Fit::Prefix, true) => (Fit::Prefix, 0),
        (Fit::WordStart, true) => (Fit::Prefix, 1),
        (Fit::Prefix, false) => (Fit::Prefix, 2),
        (other, _) => (other, 0),
    }
}

/// Everything that can be found. Build a new one when the installed apps change.
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// Apps from A to Z, then settings.
    entries: Vec<Entry>,
    apps: usize,
    by_id: HashMap<String, usize>,
}

impl Index {
    pub fn new(apps: Vec<App>) -> Self {
        let mut entries: Vec<_> = apps
            .into_iter()
            .map(|app| {
                let words = file_name(&app.id).into_iter().collect();
                Entry::new(Kind::App, app.name, app.id, words)
            })
            .collect();
        entries.sort_by(|a, b| a.sort_name.cmp(&b.sort_name).then_with(|| a.id.cmp(&b.id)));
        let apps = entries.len();
        entries.extend(PAGES.iter().map(|page| {
            let words = page.words.iter().map(|word| Text::new(word)).collect();
            Entry::new(Kind::Setting, page.name.into(), page.link.into(), words)
        }));
        let by_id = entries.iter().enumerate().map(|(at, entry)| (entry.id.clone(), at)).collect();
        Self { entries, apps, by_id }
    }

    /// Every app from A to Z.
    pub fn apps(&self) -> &[Entry] {
        &self.entries[..self.apps]
    }

    /// For pins, which are saved by id. `None` when it is no longer installed.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.by_id.get(id).map(|&at| &self.entries[at])
    }

    /// The apps opened most, without the pinned ones.
    pub fn most_used(&self, usage: &Usage, pinned: &[String], now: u64, limit: usize) -> Vec<&Entry> {
        let is_app = |id: &str| self.get(id).is_some_and(|entry| entry.kind == Kind::App);
        let keep = |id: &str| is_app(id) && !pinned.iter().any(|pin| pin == id);
        usage.most_used(now, limit, keep).into_iter().filter_map(|id| self.get(id)).collect()
    }

    /// The apps opened last, without the pinned ones.
    pub fn recent(&self, usage: &Usage, pinned: &[String], limit: usize) -> Vec<&Entry> {
        let keep = |id: &str| {
            self.get(id).is_some_and(|entry| entry.kind == Kind::App) && !pinned.iter().any(|pin| pin == id)
        };
        usage.recent(limit, keep).into_iter().filter_map(|id| self.get(id)).collect()
    }

    /// The best results first. Nothing typed finds nothing.
    ///
    /// The same text always gives the same order, and equal matches are ordered by things that do
    /// not depend on the text, so results do not trade places while someone types on.
    pub fn search(&self, typed: &str, usage: &Usage, now: u64, limit: usize) -> Vec<&Entry> {
        let for_apps = Typed::new(typed);
        if for_apps.is_empty() {
            return Vec::new();
        }
        let for_settings = Typed::new(without_settings_word(typed));
        let for_settings = if for_settings.is_empty() { for_apps.clone() } else { for_settings };
        let query = |entry: &Entry| if entry.kind == Kind::App { &for_apps } else { &for_settings };

        let mut found: Vec<_> = self
            .entries
            .iter()
            .filter_map(|entry| {
                let (fit, by_word) = best_fit(query(entry), entry)?;
                let points = usage.points(&entry.id, now);
                Some((Rank::new(entry.kind, fit, points, by_word), points, entry))
            })
            .collect();

        // Guessing at typos next to good results would only be noise.
        if !found.iter().any(|(rank, ..)| rank.fit <= Fit::Initials) {
            for entry in &self.entries {
                let typed = query(entry);
                let in_name = typed.is_typo_of(&entry.title);
                let in_words =
                    || entry.kind == Kind::Setting && entry.words.iter().any(|w| typed.is_typo_of(w));
                if (in_name || in_words()) && best_fit(typed, entry).is_none() {
                    let points = usage.points(&entry.id, now);
                    found.push((Rank::new(entry.kind, Fit::Typo, points, !in_name), points, entry));
                }
            }
        }

        found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then_with(|| steady(a.2, b.2)));
        found.into_iter().take(limit).map(|(_, _, entry)| entry).collect()
    }
}

/// Shorter names first, because more of them has been typed already.
fn steady(a: &Entry, b: &Entry) -> Ordering {
    let length = a.title.len().cmp(&b.title.len());
    length.then_with(|| a.sort_name.cmp(&b.sort_name)).then_with(|| a.id.cmp(&b.id))
}

/// Also returns whether it was one of the other words that fits.
fn best_fit(typed: &Typed, entry: &Entry) -> Option<(Fit, bool)> {
    let (name, words) = match entry.kind {
        Kind::App => (typed.fit(&entry.title), Fit::Prefix),
        Kind::Setting => (typed.fit_setting(&entry.title), Fit::Words),
    };
    let name = name.map(|fit| (fit, false));
    let other = entry.words.iter().filter_map(|word| typed.fit_plain(word)).filter(|fit| *fit <= words).min();
    name.into_iter().chain(other.map(|fit| (fit, true))).min()
}

/// "display settings" means Display.
fn without_settings_word(typed: &str) -> &str {
    let typed = typed.trim();
    match typed.rsplit_once(char::is_whitespace) {
        Some((rest, last)) if ["settings", "setting"].iter().any(|w| last.eq_ignore_ascii_case(w)) => rest,
        _ => typed,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const NOW: u64 = 1_800_000_000;
    const SYSTEM: &str = "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}";

    fn index() -> Index {
        let names = "Adobe Photoshop 2026|Audacity|Autodesk Fusion|Battle.net|Bambu Studio|Blender|BlueStacks 5|\
            Calculator|Calendar|Camera|Chrome Remote Desktop|Clock|Discord|DisplayFusion|DS4Windows|\
            Epic Games Launcher|Excel|File Explorer|Firefox|GIMP 2.10|Git Bash|GitHub Desktop|Google Chrome|\
            Google Drive|HandBrake|iTunes|KeePassXC|LibreOffice Calc|Microsoft Edge|Microsoft Store|\
            Microsoft Teams|Mouse Without Borders|Notepad|Notepad++|OBS Studio|Outlook|Paint|Paint.NET|\
            Pokémon TCG Live|PowerPoint|PuTTY|Resource Monitor|Settings|Snipping Tool|Spotify|Steam|\
            Stream Deck|TeamViewer|Visual Studio 2026|Visual Studio Code|Visual Studio Installer|\
            VLC media player|WhatsApp|Windows PowerShell|WinRAR|Word|WordPad|Xbox";
        let mut apps: Vec<_> =
            names.split('|').map(|name| App { name: name.into(), id: format!("{name}!App") }).collect();
        for (name, file) in [("Command Prompt", "cmd.exe"), ("Registry Editor", "regedit.exe")] {
            apps.push(App { name: name.into(), id: format!("{SYSTEM}\\{file}") });
        }
        Index::new(apps)
    }

    fn names<'a>(index: &'a Index, typed: &str, usage: &Usage) -> Vec<&'a str> {
        index.search(typed, usage, NOW, 8).iter().map(|entry| entry.name.as_str()).collect()
    }

    fn first(typed: &str) -> String {
        let index = index();
        names(&index, typed, &Usage::default()).first().copied().unwrap_or("nothing").to_owned()
    }

    fn used(names: &[(&str, usize)]) -> Usage {
        let mut usage = Usage::default();
        for (name, times) in names {
            (0..*times).for_each(|_| usage.opened(&format!("{name}!App"), NOW));
        }
        usage
    }

    #[test]
    fn what_people_type_finds_the_app() {
        for (typed, name) in [
            ("ste", "Steam"),
            ("vsc", "Visual Studio Code"),
            ("vscode", "Visual Studio Code"),
            ("vs code", "Visual Studio Code"),
            ("chrome", "Google Chrome"),
            ("edge", "Microsoft Edge"),
            ("photoshop", "Adobe Photoshop 2026"),
            ("obs", "OBS Studio"),
            ("notepad++", "Notepad++"),
            ("notepad", "Notepad"),
            ("word", "Word"),
            ("calc", "Calculator"),
            ("cmd", "Command Prompt"),
            ("regedit", "Registry Editor"),
            ("pokemon", "Pokémon TCG Live"),
            ("battlenet", "Battle.net"),
            ("egs", "nothing"),
            ("egl", "Epic Games Launcher"),
            ("powershell", "Windows PowerShell"),
            ("media player", "VLC media player"),
            ("spotfy", "Spotify"),
            ("dicsord", "Discord"),
            ("exel", "Excel"),
            ("bleh", "nothing"),
            ("", "nothing"),
            ("  ", "nothing"),
        ] {
            assert_eq!(first(typed), name, "typed {typed:?}");
        }
    }

    #[test]
    fn everyday_words_find_settings() {
        for (typed, name) in [
            ("second screen", "Display"),
            ("display", "Display"),
            ("display settings", "Display"),
            ("- settings", "Settings"),
            ("wifi", "Wi-Fi"),
            ("bluetoth", "Bluetooth"),
            ("dark mode", "Colors"),
            ("wallpaper", "Background"),
            ("uninstall", "Installed apps"),
            ("default browser", "Default apps"),
            ("printer", "Printers & scanners"),
            ("check for updates", "Windows Update"),
        ] {
            assert_eq!(first(typed), name, "typed {typed:?}");
        }
    }

    #[test]
    fn apps_come_before_settings() {
        // Both the Camera app and the camera settings fit, and the app wins.
        for (typed, name) in [
            ("camera", "Camera"),
            ("clock", "Clock"),
            ("blu", "BlueStacks 5"),
            ("disp", "DisplayFusion"),
            ("mous", "Mouse Without Borders"),
            ("monitor", "Resource Monitor"),
        ] {
            assert_eq!(first(typed), name, "typed {typed:?}");
        }
        let index = index();
        for typed in ["s", "st", "sto", "p", "pa", "no", "win", "d", "c", "co", "de"] {
            let results = index.search(typed, &Usage::default(), NOW, 200);
            let kinds: Vec<_> = results.iter().map(|entry| entry.kind).collect();
            assert_eq!(kinds[0], Kind::App, "typed {typed:?}");
        }
    }

    #[test]
    fn exactly_a_setting_wins_over_an_app_that_only_starts_like_it() {
        let index = index();
        assert_eq!(names(&index, "mouse", &Usage::default())[..2], ["Mouse", "Mouse Without Borders"]);
    }

    #[test]
    fn what_you_open_most_wins_a_tie() {
        let index = index();
        assert_eq!(names(&index, "pa", &Usage::default())[0], "Paint");
        assert_eq!(names(&index, "pa", &used(&[("Paint.NET", 1)]))[0], "Paint.NET");
        assert_eq!(names(&index, "pa", &used(&[("Paint.NET", 1), ("Paint", 4)]))[0], "Paint");
    }

    #[test]
    fn a_favourite_can_be_found_by_its_second_word() {
        let index = index();
        assert_eq!(names(&index, "stu", &Usage::default())[0], "OBS Studio");
        assert_eq!(names(&index, "de", &used(&[("GitHub Desktop", 9)]))[0], "GitHub Desktop");
        // But not over an app that starts like it and is used as well, or over the exact name.
        assert_eq!(names(&index, "s", &used(&[("Visual Studio Code", 30), ("Steam", 3)]))[0], "Steam");
        assert_eq!(names(&index, "word", &used(&[("WordPad", 50)]))[0], "Word");
    }

    #[test]
    fn results_do_not_jump_while_typing() {
        let index = index();
        let usage = used(&[("Visual Studio Code", 30), ("Steam", 12), ("Spotify", 7)]);
        for name in index.apps().iter().map(|entry| entry.name.to_lowercase()) {
            let mut before: Vec<&str> = Vec::new();
            for end in name.char_indices().map(|(at, letter)| at + letter.len_utf8()) {
                let results = index.search(&name[..end], &usage, NOW, 200);
                // Typing a name or a word in full may lift it. Otherwise whatever still fits equally
                // well keeps its order.
                let now: Vec<_> = results
                    .iter()
                    .filter(|entry| {
                        let (fit, by_word) =
                            best_fit(&Typed::new(&name[..end]), entry).unwrap_or((Fit::Typo, false));
                        entry.kind == Kind::App && fit == Fit::Prefix && !by_word
                    })
                    .map(|entry| entry.id.as_str())
                    .collect();
                let kept: Vec<_> = before.iter().copied().filter(|id| now.contains(id)).collect();
                let same: Vec<_> = now.iter().copied().filter(|id| kept.contains(id)).collect();
                assert_eq!(kept, same, "typed {:?}", &name[..end]);
                before = now;
            }
        }
    }

    #[test]
    fn a_favourite_stays_on_top_while_typing_it() {
        let index = index();
        let usage = used(&[("Visual Studio Code", 30), ("Steam", 12)]);
        for name in ["Visual Studio Code", "Steam"] {
            for end in 1..=name.len() {
                assert_eq!(names(&index, &name[..end], &usage)[0], name, "typed {:?}", &name[..end]);
            }
        }
    }

    #[test]
    fn lists_for_the_menu() {
        let index = index();
        assert_eq!(index.apps()[0].name, "Adobe Photoshop 2026");
        assert!(index.apps().iter().all(|entry| entry.kind == Kind::App));
        let mut usage = used(&[("Steam", 5), ("Spotify", 3), ("Excel", 1), ("Removed", 9)]);
        usage.opened("ms-settings:display", NOW);
        let top = index.most_used(&usage, &["Steam!App".into()], NOW, 5);
        assert_eq!(top.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["Spotify", "Excel"]);
        let recent = index.recent(&usage, &[], 2);
        assert_eq!(recent.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["Excel", "Spotify"]);
        assert!(index.get("Removed!App").is_none());
    }

    #[test]
    fn what_to_open() {
        let index = index();
        assert_eq!(index.get("Steam!App").unwrap().target(), "shell:AppsFolder\\Steam!App");
        assert_eq!(index.get("ms-settings:display").unwrap().target(), "ms-settings:display");
    }

    #[test]
    fn two_thousand_apps_are_instant() {
        let some = index();
        let apps: Vec<_> = (0..2000)
            .map(|number| {
                let base = &some.apps()[number % some.apps().len()].name;
                App { name: format!("{base} {number}"), id: format!("{SYSTEM}\\Folder\\app{number}.exe") }
            })
            .collect();
        let started = Instant::now();
        let index = Index::new(apps);
        let built = started.elapsed();
        let usage = Usage::default();
        let mut slowest = Duration::ZERO;
        for typed in ["s", "st", "visual studio c", "vsc", "spotfy", "nothing like it", "second screen"] {
            // The quickest of a few tries, so that a busy machine does not fail the test.
            let time = (0..10)
                .map(|_| {
                    let started = Instant::now();
                    std::hint::black_box(index.search(typed, &usage, NOW, 8));
                    started.elapsed()
                })
                .min()
                .unwrap();
            println!("{typed:?}: {time:?}");
            slowest = slowest.max(time);
        }
        println!("2,000 apps: built in {built:?}, slowest search {slowest:?}");
        let allowed = if cfg!(debug_assertions) { 60 } else { 2 };
        assert!(slowest < Duration::from_millis(allowed), "a search took {slowest:?}");
    }
}
