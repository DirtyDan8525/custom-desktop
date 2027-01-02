//! Changes single values in the settings file and leaves the rest of it alone: comments, the order,
//! and settings this version does not know. The file always wins. It is read again before every
//! change, because people edit it by hand and the app itself writes to it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cd_core::settings::Settings;
use toml_edit::{DocumentMut, Item, Table, Value};

use crate::rows::{PAGES, Page};

/// Changes to one setting this close together are undone together.
const SAME_CHANGE: Duration = Duration::from_millis(700);
const MOST_STEPS: usize = 200;
const MARK: char = '\u{feff}';

pub struct Store {
    path: PathBuf,
    /// The file as last read.
    text: String,
    settings: Settings,
    problem: Option<String>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    last: Option<Instant>,
}

/// What one action changed. `None` is a setting that is not in the file.
type Step = Vec<Change>;

#[derive(Clone)]
struct Change {
    key: String,
    from: Option<Value>,
    to: Option<Value>,
}

impl Store {
    pub fn open(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            text: String::new(),
            settings: Settings::default(),
            problem: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
        };
        let text = store.read();
        store.take(text);
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The last settings that could be read.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Why the file cannot be used right now. Nothing is written until it is fixed.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Looks whether the file changed. Returns whether there is something new to show.
    pub fn refresh(&mut self) -> bool {
        let text = self.read();
        let same = matches!(&text, Ok(text) if *text == self.text && self.problem.is_none());
        if same {
            return false;
        }
        let before = (self.text.clone(), self.problem.clone());
        self.take(text);
        before != (self.text.clone(), self.problem.clone())
    }

    /// `more` means the same movement is still going on, so it stays one step to undo.
    pub fn set(&mut self, key: &str, value: Value, more: bool) -> bool {
        self.set_with(key, |_| value.clone(), more)
    }

    /// For lists: keeps what this version does not know.
    pub fn set_items(&mut self, key: &str, names: &[&str], known: &[&str]) -> bool {
        let fill = |old: Option<&Value>| {
            let strange = old.and_then(Value::as_array).into_iter().flat_map(|array| array.iter());
            let strange = strange.filter(|entry| !entry.as_str().is_some_and(|name| known.contains(&name)));
            let strange = strange.cloned().map(|mut entry| {
                entry.decor_mut().clear();
                entry
            });
            names.iter().map(|name| Value::from(*name)).chain(strange).collect::<Value>()
        };
        self.set_with(key, fill, false)
    }

    fn set_with(&mut self, key: &str, value: impl Fn(Option<&Value>) -> Value, more: bool) -> bool {
        let Some(change) = self.write(|doc| {
            let from = find(doc, key).cloned();
            let to = value(from.as_ref());
            vec![Change { key: key.into(), from, to: Some(to) }]
        }) else {
            return false;
        };
        let joins = self.last.is_some_and(|last| last.elapsed() < SAME_CHANGE) && self.redo.is_empty();
        match self.undo.last_mut().map(Vec::as_mut_slice) {
            Some([before]) if joins && before.key == key => before.to = change[0].to.clone(),
            _ => self.remember(change),
        }
        self.redo.clear();
        // A pause in the middle of a drag does not end it.
        self.last = Some(Instant::now() + if more { Duration::from_secs(600) } else { Duration::ZERO });
        true
    }

    /// Ends joining, for choices that should each be undone alone.
    pub fn separate(&mut self) {
        self.last = None;
    }

    /// Whether any of these differ from how the app comes.
    pub fn changed<'a>(&self, keys: impl IntoIterator<Item = &'a str>) -> bool {
        let normal = Settings::default();
        keys.into_iter().any(|key| lookup(&self.settings, key) != lookup(&normal, key))
    }

    pub fn reset(&mut self, keys: &[&str]) -> bool {
        let normal = Settings::default();
        let Some(step) = self.write(|doc| {
            let changes = keys.iter().filter_map(|key| {
                let from = find(doc, key)?.clone();
                let to = to_edit(&lookup(&normal, key)?)?;
                (!same(Some(&from), Some(&to))).then(|| Change {
                    key: (*key).into(),
                    from: Some(from),
                    to: Some(to),
                })
            });
            changes.collect()
        }) else {
            return false;
        };
        self.separate();
        if !step.is_empty() {
            self.remember(step);
            self.redo.clear();
        }
        true
    }

    pub fn undo(&mut self) -> bool {
        self.separate();
        while let Some(step) = self.undo.pop() {
            let back: Step = step
                .into_iter()
                .map(|change| Change { key: change.key, from: change.to, to: change.from })
                .collect();
            match self.replay(back) {
                Some(done) if done.is_empty() => {}
                Some(done) => {
                    self.redo.push(done);
                    return true;
                }
                None => return false,
            }
        }
        false
    }

    pub fn redo(&mut self) -> bool {
        self.separate();
        while let Some(step) = self.redo.pop() {
            let again: Step = step
                .into_iter()
                .map(|change| Change { key: change.key, from: change.to, to: change.from })
                .collect();
            match self.replay(again) {
                Some(done) if done.is_empty() => {}
                Some(done) => {
                    self.undo.push(done);
                    return true;
                }
                None => return false,
            }
        }
        false
    }

    /// Leaves out what someone else has changed in the meantime.
    fn replay(&mut self, step: Step) -> Option<Step> {
        self.write(|doc| {
            let untouched = step.iter().filter(|change| same(find(doc, &change.key), change.from.as_ref()));
            untouched.cloned().collect()
        })
    }

    fn remember(&mut self, step: Step) {
        self.undo.push(step);
        if self.undo.len() > MOST_STEPS {
            self.undo.remove(0);
        }
    }

    /// Asks what to change in the newest version of the file, and does that. `None` if the file is
    /// broken or could not be written, and then it is as it was.
    fn write(&mut self, plan: impl Fn(&DocumentMut) -> Step) -> Option<Step> {
        for _ in 0..5 {
            let before = self.read();
            self.take(before);
            if self.problem.is_some() {
                return None;
            }
            let (mark, body) = match self.text.strip_prefix(MARK) {
                Some(body) => (true, body),
                None => (false, self.text.as_str()),
            };
            let mut doc: DocumentMut = body.parse().ok()?;
            self.modernize(&mut doc);
            let step = plan(&doc);
            if step.is_empty() {
                return Some(step);
            }
            for change in &step {
                put(&mut doc, change)?;
            }
            let mut text = doc.to_string();
            if body.contains("\r\n") {
                text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            }
            if mark {
                text.insert(0, MARK);
            }
            // Never write something the app would then refuse.
            if let Err(error) = Settings::parse(&text) {
                self.problem = Some(error);
                return None;
            }
            match self.replace_file(&text) {
                Ok(true) => {
                    self.take(Ok(text));
                    return Some(step);
                }
                // Someone else was faster, so look at what they wrote first.
                Ok(false) => {}
                Err(error) => {
                    log::error!("could not save the settings: {error}");
                    self.problem = Some(format!("Could not save: {error}"));
                    return None;
                }
            }
        }
        None
    }

    /// The app replaces old defaults in files from its first version when it starts, which could
    /// undo what is chosen here before that. So what it would do is written down as well.
    fn modernize(&self, doc: &mut DocumentMut) {
        let written = doc.get("version").and_then(Item::as_integer).unwrap_or(0);
        if written >= i64::from(self.settings.version) || !self.settings.dock.pins_imported {
            return;
        }
        for key in PAGES.iter().flat_map(Page::rows).map(|row| row.key) {
            let from = find(doc, key).cloned();
            let to = lookup(&self.settings, key).as_ref().and_then(to_edit);
            // Lists can have entries that this version does not know.
            let simple = to.as_ref().is_some_and(|to| !to.is_array());
            if from.is_some() && simple && !same(from.as_ref(), to.as_ref()) {
                put(doc, &Change { key: key.into(), from, to });
            }
        }
        doc["version"] = toml_edit::value(i64::from(self.settings.version));
    }

    /// Puts a finished file in place of the old one, so nobody ever sees half of it. Returns false
    /// if the old one is not the one we started from.
    fn replace_file(&self, text: &str) -> io::Result<bool> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let draft = self.path.with_extension(format!("toml.{}", std::process::id()));
        std::fs::write(&draft, text)?;
        if self.read()? != self.text {
            let _ = std::fs::remove_file(&draft);
            return Ok(false);
        }
        let mut result = Ok(());
        for _ in 0..10 {
            // Windows refuses this for the moment that another program has the file open.
            result = std::fs::rename(&draft, &self.path);
            if result.is_ok() {
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let _ = std::fs::remove_file(&draft);
        result.map(|()| true)
    }

    /// No file is the same as an empty one: everything is as it comes.
    fn read(&self) -> io::Result<String> {
        match std::fs::read_to_string(&self.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            other => other,
        }
    }

    fn take(&mut self, text: io::Result<String>) {
        let parsed = match text {
            Ok(text) => {
                let parsed = Settings::parse(text.trim_start_matches(MARK));
                self.text = text;
                parsed
            }
            Err(error) => Err(error.to_string()),
        };
        match parsed {
            Ok(settings) => {
                self.settings = settings;
                self.problem = None;
            }
            Err(error) => self.problem = Some(error),
        }
    }
}

/// What the app uses for this setting, also when it is not in the file.
pub fn lookup(settings: &Settings, key: &str) -> Option<toml::Value> {
    let all = toml::Value::try_from(settings).ok()?;
    key.split('.').try_fold(all, |value, part| value.get(part).cloned())
}

fn to_edit(value: &toml::Value) -> Option<Value> {
    Some(match value {
        toml::Value::Boolean(on) => (*on).into(),
        toml::Value::Integer(number) => (*number).into(),
        toml::Value::String(text) => text.as_str().into(),
        toml::Value::Array(entries) => {
            entries.iter().map(to_edit).collect::<Option<Vec<_>>>()?.into_iter().collect()
        }
        _ => return None,
    })
}

fn find<'a>(doc: &'a DocumentMut, key: &str) -> Option<&'a Value> {
    let (section, name) = key.split_once('.')?;
    doc.get(section)?.as_table_like()?.get(name)?.as_value()
}

fn put(doc: &mut DocumentMut, change: &Change) -> Option<()> {
    let (section, name) = change.key.split_once('.')?;
    let section = doc.entry(section).or_insert(Item::Table(Table::new())).as_table_like_mut()?;
    match (&change.to, section.get_mut(name).and_then(Item::as_value_mut)) {
        (Some(new), Some(old)) => {
            // Spaces and a comment behind the value belong to the line, not to the value.
            let around = old.decor().clone();
            *old = new.clone();
            *old.decor_mut() = around;
        }
        (Some(new), None) => {
            section.insert(name, Item::Value(new.clone().decorated(" ", "")));
        }
        (None, _) => {
            section.remove(name);
        }
    }
    Some(())
}

/// Ignores how it is written, such as spaces.
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    let plain = |value: &Value| {
        let text = format!("it = {}", value.clone().decorated("", ""));
        toml::from_str::<toml::Table>(&text).ok()
    };
    a.map(plain) == b.map(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BY_HAND: &str =
        "# mine\nfrom_the_future = 1\n\n[dock]\ngap = 20 # just right\nsecret = 'x'\n\n[other]\na = 1\n";

    fn store(name: &str, text: &str) -> Store {
        let folder = std::env::temp_dir().join(format!("cd-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.toml");
        std::fs::write(&path, text).unwrap();
        Store::open(path)
    }

    fn on_disk(store: &Store) -> String {
        std::fs::read_to_string(store.path()).unwrap()
    }

    #[test]
    fn only_the_value_changes() {
        let mut store = store("only", BY_HAND);
        assert!(store.set("dock.gap", 30.into(), false));
        assert_eq!(on_disk(&store), BY_HAND.replace("20", "30"));
        assert_eq!(store.settings().dock.gap, 30);
        let files = std::fs::read_dir(store.path().parent().unwrap()).unwrap().count();
        assert_eq!(files, 1, "a draft was left behind");
    }

    #[test]
    fn windows_line_endings_and_the_mark_of_notepad_stay() {
        let text = format!("{MARK}{}", BY_HAND.replace('\n', "\r\n"));
        let mut store = store("endings", &text);
        assert_eq!(store.problem(), None);
        store.set("notch.width", 200.into(), false);
        let new = on_disk(&store);
        assert!(new.starts_with(&text) && new.ends_with("[notch]\r\nwidth = 200\r\n"), "{new:?}");
    }

    #[test]
    fn a_missing_file_is_created() {
        let mut store = store("missing", "");
        std::fs::remove_dir_all(store.path().parent().unwrap()).unwrap();
        store.refresh();
        assert!(store.set("dock.enabled", false.into(), false));
        assert_eq!(on_disk(&store), "[dock]\nenabled = false\n");
    }

    #[test]
    fn tables_on_one_line_work_too() {
        let mut store = store("inline", "dock = { gap = 3 }\nnotch.width = 99\n");
        store.set("dock.gap", 4.into(), false);
        store.set("dock.icon_size", 40.into(), false);
        store.set("notch.width", 120.into(), false);
        let settings = Settings::parse(&on_disk(&store)).unwrap();
        assert_eq!((settings.dock.gap, settings.dock.icon_size, settings.notch.width), (4, 40, 120));
    }

    #[test]
    fn changes_from_elsewhere_are_kept_and_noticed() {
        let mut store = store("elsewhere", BY_HAND);
        assert!(!store.refresh());
        std::fs::write(store.path(), BY_HAND.replace("a = 1", "a = 2")).unwrap();
        store.set("dock.gap", 30.into(), false);
        assert!(on_disk(&store).contains("a = 2"));
        std::fs::write(store.path(), "[dock]\ngap = 5\n").unwrap();
        assert!(store.refresh());
        assert_eq!(store.settings().dock.gap, 5);
    }

    #[test]
    fn a_broken_file_is_never_touched() {
        let mut store = store("broken", "gap = = oops");
        assert!(store.problem().is_some());
        assert!(!store.set("dock.gap", 1.into(), false) && !store.reset(&["dock.gap"]));
        assert_eq!(on_disk(&store), "gap = = oops");
        std::fs::write(store.path(), BY_HAND).unwrap();
        assert!(store.refresh());
        assert_eq!(store.problem(), None);
    }

    #[test]
    fn breaking_the_file_keeps_the_last_good_settings() {
        let mut store = store("breaking", BY_HAND);
        std::fs::write(store.path(), "[dock]\ngap = 'wide'\n").unwrap();
        assert!(store.refresh() && store.problem().is_some());
        assert!(!store.refresh(), "the same mistake is not news");
        assert_eq!(store.settings().dock.gap, 20);
    }

    #[test]
    fn a_drag_is_one_step_to_undo() {
        let mut store = store("drag", BY_HAND);
        for gap in [21, 22, 23] {
            store.set("dock.gap", gap.into(), true);
        }
        store.set("dock.gap", 24.into(), false);
        store.separate();
        store.set("dock.icon_size", 40.into(), false);
        assert!(store.undo());
        assert_eq!(store.settings().dock.gap, 24);
        assert!(store.undo() && !store.can_undo());
        assert_eq!(on_disk(&store), BY_HAND);
        assert!(store.redo() && store.redo() && !store.can_redo());
        assert_eq!((store.settings().dock.gap, store.settings().dock.icon_size), (24, 40));
        store.undo();
        store.set("dock.gap", 1.into(), false);
        assert!(!store.can_redo());
    }

    #[test]
    fn undo_does_not_overwrite_what_was_changed_by_hand() {
        let mut store = store("by-hand", BY_HAND);
        store.set("dock.gap", 30.into(), false);
        std::fs::write(store.path(), BY_HAND.replace("20", "44")).unwrap();
        assert!(!store.undo());
        assert_eq!(store.settings().dock.gap, 44);
    }

    #[test]
    fn reset_is_one_step_and_leaves_other_settings() {
        let text = "[dock]\ngap = 20 # just right\nicon_size = 50\npinned = ['a']\n";
        let mut store = store("reset", text);
        assert!(store.changed(["dock.gap"]) && !store.changed(["dock.enabled"]));
        assert!(store.reset(&["dock.gap", "dock.icon_size", "dock.enabled"]));
        assert_eq!(on_disk(&store), "[dock]\ngap = 12 # just right\nicon_size = 44\npinned = ['a']\n");
        assert!(!store.changed(["dock.gap", "dock.icon_size", "dock.enabled"]));
        store.undo();
        assert_eq!(on_disk(&store), text);
    }

    #[test]
    fn a_choice_in_a_file_from_the_first_version_is_not_replaced() {
        let text = "[dock]\nicon_size = 32\ncorner_radius = 16 # old\npins_imported = true\nsecret = 1\n";
        let mut store = store("first-version", text);
        store.set("dock.icon_size", 32.into(), false);
        let dock = Settings::load(store.path()).unwrap().dock;
        assert_eq!((dock.icon_size, dock.corner_radius), (32, 22));
        assert!(on_disk(&store).contains("corner_radius = 22 # old") && on_disk(&store).contains("secret"));
    }

    #[test]
    fn items_from_a_newer_version_stay() {
        let mut store = store("items", "[notch]\nresting = ['clock', 'teleporter']\n");
        store.set_items("notch.resting", &["wifi", "clock"], &["wifi", "clock"]);
        assert_eq!(on_disk(&store), "[notch]\nresting = [\"wifi\", \"clock\", 'teleporter']\n");
        store.undo();
        assert_eq!(on_disk(&store), "[notch]\nresting = ['clock', 'teleporter']\n");
    }
}
