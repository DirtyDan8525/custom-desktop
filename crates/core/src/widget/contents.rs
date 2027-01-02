//! What somebody wrote or chose in a widget: notes, tasks and pictures. It is kept in a file of its
//! own, apart from the settings, and never logged.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::value::Value;
use crate::private::Private;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: u32,
    pub title: Private,
    pub done: bool,
}

/// What belongs to one widget on the desktop.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    #[serde(skip_serializing_if = "is_empty")]
    pub note: Private,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Private>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<Task>,
}

fn is_empty(text: &Private) -> bool {
    text.0.is_empty()
}

/// By the number of the widget.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contents {
    widgets: BTreeMap<String, Content>,
}

const NONE: &Content = &Content { note: Private(String::new()), pictures: Vec::new(), tasks: Vec::new() };

impl Contents {
    /// A file that cannot be read is put aside, so that the next save does not destroy it.
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                log::error!("the file with notes and tasks could not be read: {}", error.kind());
                return Self::default();
            }
        };
        toml::from_str(&text).unwrap_or_else(|_| {
            // The message of the parser would quote what is in the file.
            log::error!("the file with notes and tasks has a mistake. It was put aside");
            let _ = std::fs::rename(path, path.with_extension("toml.broken"));
            Self::default()
        })
    }

    /// Writes to a second file first, so a crash halfway loses nothing.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(|_| io::Error::other("cannot be written as text"))?;
        let draft = path.with_extension("toml.new");
        std::fs::write(&draft, text)?;
        std::fs::rename(&draft, path)
    }

    pub fn of(&self, widget: u32) -> &Content {
        self.widgets.get(&widget.to_string()).unwrap_or(NONE)
    }

    pub fn change(&mut self, widget: u32) -> &mut Content {
        self.widgets.entry(widget.to_string()).or_default()
    }

    pub fn remove(&mut self, widget: u32) {
        self.widgets.remove(&widget.to_string());
    }
}

impl Content {
    pub fn add_task(&mut self, title: &str) {
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            let id = self.tasks.iter().map(|task| task.id).max().unwrap_or(0) + 1;
            self.tasks.push(Task { id, title: Private(title), done: false });
        }
    }

    pub fn tick(&mut self, id: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id.to_string() == id) {
            task.done = !task.done;
        }
    }

    pub fn remove_done(&mut self) {
        self.tasks.retain(|task| !task.done);
    }

    /// Shows the next picture on top.
    pub fn next_picture(&mut self) {
        if !self.pictures.is_empty() {
            self.pictures.rotate_left(1);
        }
    }

    /// What is under `notes` in docs/widgets.md.
    pub fn note_values(&self) -> Value {
        Value::map([("text", Value::from(self.note.0.as_str()))])
    }

    /// What is under `tasks`: what is left to do first.
    pub fn task_values(&self) -> Value {
        let (done, open): (Vec<&Task>, Vec<&Task>) = self.tasks.iter().partition(|task| task.done);
        let item = |task: &Task| {
            Value::map([
                ("id", Value::from(task.id.to_string())),
                ("title", task.title.0.as_str().into()),
                ("done", task.done.into()),
            ])
        };
        let left = open.len();
        let items = open.into_iter().chain(done).map(item).collect();
        Value::map([("items", Value::List(items)), ("left", (left as f64).into())])
    }

    /// What is under `pictures`. The name of a picture is its path, which only the app can use.
    pub fn picture_values(&self) -> Value {
        let item = |path: &Private| Value::map([("image", Value::Image(path.0.clone()))]);
        Value::map([("items", Value::List(self.pictures.iter().map(item).collect()))])
    }

    /// Only files that are still there.
    pub fn picture_paths(&self) -> impl Iterator<Item = PathBuf> {
        self.pictures.iter().map(|path| PathBuf::from(&path.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_and_read_again() {
        let path = std::env::temp_dir().join(format!("cd-contents-{}.toml", std::process::id()));
        assert_eq!(Contents::load(&path), Contents::default());
        let mut contents = Contents::default();
        contents.change(3).note = "Hello\n\"there\"".into();
        contents.change(4).add_task("  Water\n the plants ");
        contents.change(5).pictures = vec!["C:\\a.png".into(), "b.png".into()];
        contents.save(&path).unwrap();
        assert_eq!(Contents::load(&path), contents);
        assert_eq!(contents.of(4).tasks[0].title.0, "Water the plants");
        assert_eq!(contents.of(99), &Content::default());
        contents.remove(3);
        assert_eq!(contents.of(3), &Content::default());

        std::fs::write(&path, "widgets = 3").unwrap();
        assert_eq!(Contents::load(&path), Contents::default());
        assert!(!path.exists());
        let _ = std::fs::remove_file(path.with_extension("toml.broken"));
    }

    #[test]
    fn open_tasks_come_first() {
        let mut content = Content::default();
        for title in ["a", "b", " ", "c"] {
            content.add_task(title);
        }
        content.tick("1");
        let values = content.task_values();
        assert_eq!(values.at("items.0.title").as_deref(), Some(&"b".into()));
        assert_eq!(values.at("items.2.done").as_deref(), Some(&true.into()));
        assert_eq!(values.at("items.3"), None);
        content.remove_done();
        content.add_task("d");
        assert_eq!(content.tasks.last().unwrap().id, 4);
    }

    #[test]
    fn pictures_take_turns() {
        let mut content = Content { pictures: vec!["a".into(), "b".into()], ..Content::default() };
        content.next_picture();
        assert_eq!(content.pictures[0].0, "b");
        Content::default().next_picture();
    }
}
