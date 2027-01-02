//! The clipboard history: the last texts and pictures that were copied.
//!
//! It lives in memory only and is never written to disk, so nothing here can be saved on purpose.
//! See docs/notch-features.md for why. `cd_win::clipboard` listens to Windows.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

use crate::private::Private;

/// Set by password managers and others to say "do not keep this", whatever the value is.
pub const MARKERS: [&str; 2] = ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"];
/// Holds a number, and 0 means "do not keep this".
pub const MAY_KEEP: &str = "CanIncludeInClipboardHistory";

/// Whether the program that copied allows it to be kept. `may_keep` is the value of `MAY_KEEP`
/// when it is there; count one that cannot be read as 0.
pub fn allowed(has_marker: bool, may_keep: Option<u32>) -> bool {
    !has_marker && may_keep != Some(0)
}

/// Always a PNG, which is small and keeps transparency. Copies share the same memory.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub png: Arc<[u8]>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{} picture", self.width, self.height)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(Private),
    Picture(Picture),
}

impl Content {
    fn bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.0.len(),
            Self::Picture(picture) => picture.png.len(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub entries: usize,
    /// For everything together.
    pub bytes: usize,
    /// Anything bigger is not kept at all. Half a text would be worse than none.
    pub one: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { entries: 50, bytes: 32 << 20, one: 8 << 20 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Stays the same while it is in the list.
    pub id: u64,
    pub content: Content,
}

#[derive(Debug, Default)]
pub struct History {
    limits: Limits,
    last_id: u64,
    /// The newest first.
    entries: VecDeque<Entry>,
}

impl History {
    pub fn new(limits: Limits) -> Self {
        Self { limits, ..Self::default() }
    }

    /// The newest first.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn get(&self, id: u64) -> Option<&Content> {
        self.entries.iter().find(|entry| entry.id == id).map(|entry| &entry.content)
    }

    /// Something that is in the list already only moves to the front. Returns false when there is
    /// nothing worth keeping.
    pub fn add(&mut self, content: Content) -> bool {
        let empty = matches!(&content, Content::Text(text) if text.0.trim().is_empty());
        if empty || content.bytes() > self.limits.one.min(self.limits.bytes) || self.limits.entries == 0 {
            return false;
        }
        let known = self.entries.iter().position(|entry| entry.content == content);
        let entry = known.and_then(|index| self.entries.remove(index)).unwrap_or_else(|| {
            self.last_id += 1;
            Entry { id: self.last_id, content }
        });
        self.entries.push_front(entry);
        while self.entries.len() > self.limits.entries || self.bytes() > self.limits.bytes {
            self.entries.pop_back();
        }
        true
    }

    fn bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.content.bytes()).sum()
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|entry| entry.id != id);
    }

    /// Also call this when the history is turned off.
    pub fn clear(&mut self) {
        self.entries = VecDeque::new();
    }
}

impl Picture {
    /// Takes the PNG out of memory that may be bigger than it, as Windows hands it over. `None`
    /// when it is not a whole PNG.
    pub fn new(bytes: &[u8]) -> Option<Self> {
        let number = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.get(12..16)? != b"IHDR" {
            return None;
        }
        let (width, height) = (number(16)?, number(20)?);
        // Every part has its length, its name, that many bytes and a check sum.
        let mut at = 8usize;
        loop {
            let last = bytes.get(at + 4..at + 8)? == b"IEND";
            at = at.checked_add(12)?.checked_add(number(at)? as usize)?;
            if last {
                let png = bytes.get(..at)?.into();
                return (width > 0 && height > 0).then_some(Self { width, height, png });
            }
        }
    }
}

/// A picture the old way, for programs that cannot paste a PNG. `bgra` has the top row first.
pub fn bitmap(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let stride = width as usize * 4;
    let mut out = Vec::with_capacity(40 + bgra.len());
    out.extend(40u32.to_le_bytes());
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    // Not compressed, and the sizes that may stay empty.
    out.extend([0; 24]);
    // A bitmap starts at the bottom.
    bgra.chunks_exact(stride.max(1)).rev().for_each(|row| out.extend(row));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Content {
        Content::Text(text.into())
    }

    fn picture(bytes: usize) -> Content {
        Content::Picture(Picture { width: 2, height: 1, png: vec![bytes as u8; bytes].into() })
    }

    fn texts(history: &History) -> Vec<&str> {
        let each = history.entries().map(|entry| match &entry.content {
            Content::Text(text) => text.0.as_str(),
            Content::Picture(_) => "picture",
        });
        each.collect()
    }

    #[test]
    fn respects_what_password_managers_ask_for() {
        assert!(allowed(false, None));
        assert!(allowed(false, Some(1)));
        assert!(!allowed(false, Some(0)));
        assert!(!allowed(true, None));
        assert!(!allowed(true, Some(1)));
    }

    #[test]
    fn copying_again_moves_to_the_front() {
        let mut history = History::default();
        for copied in ["one", "two", " \r\n", "", "one"] {
            history.add(text(copied));
        }
        assert_eq!(texts(&history), ["one", "two"]);
        assert_eq!(history.get(1), Some(&text("one")));
        history.remove(1);
        history.add(text("one"));
        assert_eq!((history.get(1), history.get(3)), (None, Some(&text("one"))));
        history.clear();
        assert_eq!(history.entries().len(), 0);
    }

    #[test]
    fn stays_small() {
        let mut history = History::new(Limits { entries: 3, bytes: 100, one: 60 });
        assert!(!history.add(picture(61)));
        for copied in ["a", "b", "c", "d"] {
            history.add(text(copied));
        }
        assert_eq!(texts(&history), ["d", "c", "b"]);
        history.add(picture(50));
        assert_eq!(texts(&history), ["picture", "d", "c"]);
        // Together over the limit, so the oldest go until it fits.
        history.add(picture(51));
        assert_eq!(texts(&history), ["picture"]);
    }

    #[test]
    fn nothing_personal_in_a_log() {
        let mut history = History::default();
        history.add(text("hunter2"));
        history.add(picture(5));
        let log = format!("{history:?}");
        assert!(!log.contains("hunter2") && log.contains("2x1 picture"), "{log}");
    }

    #[test]
    fn finds_the_end_of_a_png() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        for (name, data) in [(b"IHDR", &[0, 0, 0, 7, 0, 0, 0, 9][..]), (b"IDAT", &[1, 2, 3]), (b"IEND", &[])]
        {
            png.extend((data.len() as u32).to_be_bytes());
            png.extend(name);
            png.extend(data);
            png.extend([0; 4]);
        }
        let padded = [&png[..], &[0; 30]].concat();
        let picture = Picture::new(&padded).unwrap();
        assert_eq!((picture.width, picture.height, &picture.png[..]), (7, 9, &png[..]));
        assert!((0..png.len()).all(|length| Picture::new(&png[..length]).is_none()));
        assert!(Picture::new(b"GIF89a").is_none());
    }

    #[test]
    fn an_old_style_picture() {
        let two_rows = [1, 1, 1, 255, 2, 2, 2, 255];
        let bitmap = bitmap(1, 2, &two_rows);
        assert_eq!(bitmap.len(), 48);
        assert_eq!(bitmap[..16], [40, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 32, 0]);
        assert_eq!(bitmap[40..], [2, 2, 2, 255, 1, 1, 1, 255]);
    }
}
