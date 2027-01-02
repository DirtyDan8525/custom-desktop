//! Editing one line of text: cursor, selection, paste and whole words. No drawing in here.

/// Longer than any name, and it keeps a pasted book out of the search.
const LIMIT: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    text: String,
    /// Where typing goes, in bytes. Always between two visible characters.
    cursor: usize,
    /// The other end of the selection. The same as `cursor` when nothing is selected.
    anchor: usize,
    /// The first half of a character that Windows sends in two messages, such as an emoji.
    half: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

impl Field {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// In bytes, so `&text[..cursor]` is what comes before it.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// In bytes. Empty when nothing is selected.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Takes the number in WM_CHAR. Returns whether the text changed. Keys like Enter and Backspace
    /// arrive there too and are ignored, because they come as `Key`s already.
    pub fn type_unit(&mut self, unit: u16) -> bool {
        let units = self.half.take().into_iter().chain([unit]);
        // Without its second half, the first half is dropped.
        match char::decode_utf16(units).last() {
            Some(Ok(letter)) if !letter.is_control() => self.insert(letter.encode_utf8(&mut [0; 4])),
            Some(Err(_)) if (0xD800..0xDC00).contains(&unit) => {
                self.half = Some(unit);
                false
            }
            _ => false,
        }
    }

    /// Types or pastes over the selection. Returns whether the text changed.
    pub fn insert(&mut self, text: &str) -> bool {
        // Several lines become one.
        let mut new = String::new();
        for letter in text.chars() {
            match letter {
                '\n' | '\t' if !new.is_empty() => new.push(' '),
                letter if letter.is_control() => {}
                letter => new.push(letter),
            }
        }
        let selection = self.selection();
        let room = LIMIT.saturating_sub(self.text.len() - selection.len());
        // Cut where a whole character ends.
        let mut end = 0;
        while end < new.len() && next(&new, end) <= room {
            end = next(&new, end);
        }
        if end == 0 {
            return false;
        }
        self.text.replace_range(selection.clone(), &new[..end]);
        // What was typed can join the character after it, such as an accent.
        self.place(selection.start + end, false);
        true
    }

    /// `select` is for when Shift is held.
    pub fn step(&mut self, step: Step, select: bool) {
        let selection = self.selection();
        let to = match step {
            // Without Shift, the arrows first drop the selection at the side they point to.
            Step::Left if !select && !selection.is_empty() => selection.start,
            Step::Right if !select && !selection.is_empty() => selection.end,
            _ => self.target(step),
        };
        self.place(to, select);
    }

    /// Backspace is `Left`, and with Ctrl `WordLeft`. Delete is `Right` and `WordRight`. A selection
    /// goes first. Returns whether the text changed.
    pub fn delete(&mut self, step: Step) -> bool {
        if self.selection().is_empty() {
            self.cursor = self.target(step);
        }
        let selection = self.selection();
        self.text.replace_range(selection.clone(), "");
        self.place(selection.start, false);
        !selection.is_empty()
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// For a click. `at` is in bytes, and `select` is for dragging or Shift.
    pub fn place(&mut self, at: usize, select: bool) {
        let at = at.min(self.text.len());
        self.cursor = stops(&self.text).take_while(|stop| *stop <= at).last().unwrap_or(0);
        if !select {
            self.anchor = self.cursor;
        }
    }

    /// For a double click.
    pub fn select_word(&mut self, at: usize) {
        self.place(at, false);
        let after = self.target(Step::WordRight);
        self.cursor = after;
        self.anchor = self.target(Step::WordLeft);
        let word = self.text[self.anchor..self.cursor].trim_end().len();
        self.cursor = self.anchor + word;
    }

    fn target(&self, step: Step) -> usize {
        match step {
            Step::Left => previous(&self.text, self.cursor),
            Step::Right => next(&self.text, self.cursor),
            Step::Start => 0,
            Step::End => self.text.len(),
            // Like Windows: past the spaces, then past the word.
            Step::WordLeft => {
                let before = self.text[..self.cursor].trim_end();
                let Some(last) = before.chars().next_back() else { return 0 };
                before.trim_end_matches(|letter| same_kind(letter, last)).len()
            }
            Step::WordRight => {
                let after = &self.text[self.cursor..];
                let Some(first) = after.chars().next() else { return self.cursor };
                let rest = after.trim_start_matches(|letter: char| same_kind(letter, first)).trim_start();
                self.text.len() - rest.len()
            }
        }
    }
}

/// Words, punctuation and spaces each stop the other.
fn same_kind(a: char, b: char) -> bool {
    let kind = |letter: char| {
        if letter.is_whitespace() {
            0
        } else if letter.is_alphanumeric() || letter == '_' || joins(letter) {
            1
        } else {
            2
        }
    };
    kind(a) == kind(b)
}

/// Belongs to the character before it: accents, and the pieces some emoji are made of.
fn joins(letter: char) -> bool {
    matches!(letter, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// Every place the cursor may be.
fn stops(text: &str) -> impl Iterator<Item = usize> {
    let mut before = ' ';
    text.char_indices()
        .filter(move |&(at, letter)| {
            let inside = at > 0 && (joins(letter) || before == '\u{200d}');
            before = letter;
            !inside
        })
        .map(|(at, _)| at)
        .chain([text.len()])
}

fn next(text: &str, at: usize) -> usize {
    stops(text).find(|stop| *stop > at).unwrap_or(text.len())
}

fn previous(text: &str, at: usize) -> usize {
    stops(text).take_while(|stop| *stop < at).last().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> Field {
        let mut field = Field::default();
        field.insert(text);
        field
    }

    #[test]
    fn typing_goes_to_the_cursor() {
        let mut f = field("stam");
        f.step(Step::Left, false);
        f.step(Step::Left, false);
        assert!(f.insert("e"));
        assert_eq!((f.text(), f.cursor()), ("steam", 3));
    }

    #[test]
    fn a_selection_is_replaced_or_deleted() {
        let mut f = field("visual studio");
        f.step(Step::WordLeft, true);
        assert_eq!(f.selected(), "studio");
        f.insert("code");
        assert_eq!(f.text(), "visual code");
        f.select_all();
        assert!(f.delete(Step::Left));
        assert_eq!(f.text(), "");
        assert!(!f.delete(Step::Left));
    }

    #[test]
    fn arrows_drop_the_selection_at_their_own_side() {
        let mut f = field("steam");
        f.select_all();
        f.step(Step::Left, false);
        assert_eq!(f.cursor(), 0);
        f.select_all();
        f.step(Step::Right, false);
        assert_eq!((f.cursor(), f.selection().is_empty()), (5, true));
    }

    #[test]
    fn whole_words() {
        let mut f = field("visual  studio code");
        f.delete(Step::WordLeft);
        assert_eq!(f.text(), "visual  studio ");
        f.delete(Step::WordLeft);
        assert_eq!(f.text(), "visual  ");
        f.step(Step::Start, false);
        f.step(Step::WordRight, false);
        assert_eq!(f.cursor(), 8);
        f.step(Step::Start, false);
        f.delete(Step::WordRight);
        assert_eq!(f.text(), "");
        let mut f = field("notepad++");
        f.delete(Step::WordLeft);
        assert_eq!(f.text(), "notepad");
    }

    #[test]
    fn double_click_selects_a_word() {
        let mut f = field("visual studio code");
        for at in [7, 9, 12] {
            f.select_word(at);
            assert_eq!(f.selected(), "studio", "at {at}");
        }
        f.select_word(18);
        assert_eq!(f.selected(), "code");
        let mut empty = field("");
        empty.select_word(3);
        assert_eq!(empty.selected(), "");
    }

    #[test]
    fn a_visible_character_is_never_split() {
        let family = "👨\u{200d}👩\u{200d}👧";
        for letter in ["é", "e\u{301}", "👍🏽", "❤\u{fe0f}", family] {
            let mut f = field(&format!("a{letter}"));
            f.step(Step::Left, false);
            assert_eq!(f.cursor(), 1, "{letter}");
            f.place(2, false);
            assert!([1, f.text().len()].contains(&f.cursor()), "{letter}");
            f.step(Step::End, false);
            f.delete(Step::Left);
            assert_eq!(f.text(), "a", "{letter}");
        }
    }

    #[test]
    fn pasting_is_tidied() {
        assert_eq!(field("\r\nvisual\r\nstudio\u{7}").text(), "visual studio");
        let mut long = field(&"é".repeat(5000));
        assert_eq!(long.text().len(), LIMIT);
        assert!(!long.insert("x"));
        long.select_all();
        assert!(long.insert("x"));
        assert!(!field("a").insert("\u{1b}"));
    }

    #[test]
    fn windows_messages() {
        let mut f = Field::default();
        for unit in "a👍b".encode_utf16() {
            f.type_unit(unit);
        }
        // Backspace, Enter, Escape and Ctrl+Backspace are keys, not text.
        for unit in [8, 13, 27, 127] {
            assert!(!f.type_unit(unit));
        }
        assert_eq!(f.text(), "a👍b");
        assert!(!f.type_unit(0xD83D));
        assert!(f.type_unit(u16::from(b'c')));
        assert_eq!(f.text(), "a👍bc");
    }
}
