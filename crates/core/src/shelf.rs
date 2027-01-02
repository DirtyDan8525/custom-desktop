//! The file shelf: a place to put files down and pick them up again later.
//!
//! The shelf only remembers where files are. It never copies, moves or deletes them. Each file
//! also has a number from its drive that stays the same when it is renamed or moved on that
//! drive, which is how a moved file is found again. `cd_win::shelf` asks Windows.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Older ones have to be taken off by hand first, so nothing disappears by surprise.
pub const MOST: usize = 200;

/// The number of the drive and the number of the file on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub drive: u64,
    pub file: [u8; 16],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    /// Some drives, such as network drives, give none.
    pub mark: Option<Mark>,
    #[serde(skip)]
    pub state: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Here,
    /// Its drive is not there, such as an unplugged USB stick. It may come back.
    Away,
    /// Deleted, in the recycle bin, or moved to another drive.
    Gone,
}

/// What Windows says about one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Something is at the path.
    Here(Option<Mark>),
    /// Nothing is at the path, but its mark is somewhere else.
    Moved(PathBuf),
    NoDrive,
    Nothing,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    items: Vec<Item>,
}

impl Shelf {
    /// In the order they were put down.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Returns how many were new. What is on the shelf already stays where it is.
    pub fn add(&mut self, files: impl IntoIterator<Item = (PathBuf, Option<Mark>)>) -> usize {
        let before = self.items.len();
        for (path, mark) in files {
            if self.items.len() < MOST && !self.items.iter().any(|item| same(&item.path, &path)) {
                self.items.push(Item { path, mark, state: State::Here });
            }
        }
        self.items.len() - before
    }

    pub fn remove(&mut self, path: &Path) {
        self.items.retain(|item| item.path != path);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Looks where everything is now. Call it when the shelf opens and before dragging out, and
    /// not in between. Returns true when something changed.
    pub fn check(&mut self, look: impl Fn(&Item) -> Found) -> bool {
        let before = self.items.clone();
        for item in &mut self.items {
            match look(item) {
                // Many programs save by replacing the file, so what is at the path counts, even
                // with another mark.
                Found::Here(mark) => (item.mark, item.state) = (mark.or(item.mark), State::Here),
                Found::Moved(path) if in_recycle_bin(&path) => item.state = State::Gone,
                Found::Moved(path) => (item.path, item.state) = (path, State::Here),
                Found::NoDrive => item.state = State::Away,
                Found::Nothing => item.state = State::Gone,
            }
        }
        // A file can move to where another one on the shelf was.
        let mut kept: Vec<Item> = Vec::with_capacity(self.items.len());
        for item in self.items.drain(..) {
            if !kept.iter().any(|other| same(&other.path, &item.path)) {
                kept.push(item);
            }
        }
        self.items = kept;
        self.items != before
    }

    /// What can be dragged out right now.
    pub fn ready(&self) -> impl Iterator<Item = &Path> {
        self.items.iter().filter(|item| item.state == State::Here).map(|item| item.path.as_path())
    }
}

/// Windows does not care about upper and lower case in names.
fn same(a: &Path, b: &Path) -> bool {
    a == b || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// A deleted file really moves into this folder, and keeps its mark there.
fn in_recycle_bin(path: &Path) -> bool {
    path.to_string_lossy().split(['\\', '/']).any(|part| part.eq_ignore_ascii_case("$Recycle.Bin"))
}

/// The answers a drop can give, with the numbers that Windows uses.
pub const NO_DROP: u32 = 0;
pub const COPY: u32 = 1;
pub const LINK: u32 = 4;

/// What to answer to a program that allows these. Never "move": the other program could then
/// delete its file, and the shelf would hold nothing.
pub fn answer(allowed: u32) -> u32 {
    [LINK, COPY].into_iter().find(|answer| allowed & answer != 0).unwrap_or(NO_DROP)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(file: u8) -> Option<Mark> {
        Some(Mark { drive: 7, file: [file; 16] })
    }

    fn shelf() -> Shelf {
        let mut shelf = Shelf::default();
        let files = [(r"C:\a.txt", 1), (r"C:\b.txt", 2), (r"E:\c.txt", 3)];
        assert_eq!(shelf.add(files.map(|(path, file)| (path.into(), mark(file)))), 3);
        shelf
    }

    fn paths(shelf: &Shelf) -> Vec<&str> {
        shelf.ready().map(|path| path.to_str().unwrap()).collect()
    }

    #[test]
    fn the_same_file_is_only_there_once() {
        let mut shelf = shelf();
        assert_eq!(shelf.add([(r"c:\A.TXT".into(), None), (r"C:\new".into(), None)]), 1);
        assert_eq!(shelf.items().len(), 4);
        shelf.remove(Path::new(r"C:\new"));
        assert_eq!(shelf.add((0..500).map(|n| (format!("{n}").into(), None))), MOST - 3);
        shelf.clear();
        assert_eq!(shelf, Shelf::default());
    }

    #[test]
    fn follows_moved_files_and_keeps_missing_ones() {
        let mut shelf = shelf();
        let look = |item: &Item| match item.mark.unwrap().file[0] {
            1 => Found::Moved(r"C:\Sorted\a.txt".into()),
            2 => Found::Moved(r"C:\$RECYCLE.BIN\S-1-5\$R1.txt".into()),
            _ => Found::NoDrive,
        };
        assert!(shelf.check(look));
        assert!(!shelf.check(look));
        assert_eq!(paths(&shelf), [r"C:\Sorted\a.txt"]);
        let states: Vec<_> = shelf.items().iter().map(|item| item.state).collect();
        assert_eq!(states, [State::Here, State::Gone, State::Away]);
        // Everything came back. The old name is still known.
        assert!(shelf.check(|item| Found::Here(item.mark)));
        assert_eq!(paths(&shelf), [r"C:\Sorted\a.txt", r"C:\b.txt", r"E:\c.txt"]);
    }

    #[test]
    fn a_replaced_file_is_followed_from_then_on() {
        let mut shelf = shelf();
        shelf.check(|_| Found::Here(mark(9)));
        assert_eq!(shelf.items()[0].mark, mark(9));
        shelf.check(|_| Found::Here(None));
        assert_eq!(shelf.items()[0].mark, mark(9));
    }

    #[test]
    fn two_that_end_up_in_one_place_become_one() {
        let mut shelf = shelf();
        shelf.check(|item| match item.mark == mark(1) {
            true => Found::Moved(r"C:\B.txt".into()),
            false => Found::Here(item.mark),
        });
        assert_eq!(paths(&shelf), [r"C:\B.txt", r"E:\c.txt"]);
    }

    #[test]
    fn survives_a_restart() {
        let shelf = shelf();
        let text = serde_json::to_string(&shelf).unwrap();
        assert_eq!(serde_json::from_str::<Shelf>(&text).unwrap(), shelf);
    }

    #[test]
    fn never_lets_the_other_side_delete_its_file() {
        const MOVE: u32 = 2;
        assert_eq!(answer(COPY | MOVE | LINK), LINK);
        assert_eq!(answer(COPY | MOVE), COPY);
        assert_eq!(answer(MOVE), NO_DROP);
    }
}
