//! The open Start menu: what is shown, what is chosen, and what a key or click does.
//!
//! The caller draws it, runs the search when asked to, and does what the returned `Effect` says.

use super::field::{Field, Step};
use super::place::{Around, Frame, Rect};
use super::search::{Entry, Index, Kind};
use super::usage::Usage;
use crate::settings::Start;

/// An app or setting as shown in the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub target: String,
    pub kind: Kind,
}

impl From<&Entry> for Item {
    fn from(entry: &Entry) -> Self {
        Self { id: entry.id.clone(), name: entry.name.clone(), target: entry.target(), kind: entry.kind }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Pinned,
    Recent,
    MostUsed,
}

/// What to show before anything is typed. Give a few rows of each, and the menu takes what fits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home {
    /// `None` when pins are switched off.
    pub pinned: Option<Vec<Item>>,
    pub recent: Vec<Item>,
    pub most_used: Vec<Item>,
}

impl Home {
    /// Pins of apps that are gone are left out.
    pub fn new(index: &Index, usage: &Usage, settings: &Start, now: u64) -> Self {
        // More than any menu is wide. An app that is both recent and used a lot is listed twice here.
        const ENOUGH: usize = 100;
        let items = |entries: Vec<&Entry>| entries.into_iter().map(Item::from).collect();
        let pins: &[String] = if settings.show_pinned { &settings.pinned } else { &[] };
        Self {
            pinned: settings.show_pinned.then(|| items(pins.iter().filter_map(|id| index.get(id)).collect())),
            recent: items(index.recent(usage, pins, ENOUGH)),
            most_used: items(index.most_used(usage, pins, now, ENOUGH)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// Rows of apps.
    Home,
    /// Nothing typed, and nothing pinned or opened yet. Say that typing finds apps.
    Welcome,
    /// A list, best first.
    Results,
    /// Something was typed, but nothing fits.
    NoResults,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    A,
    C,
    V,
    X,
}

/// Which keys are held down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
    /// Windows reports AltGr as Ctrl and Alt together, and that types letters.
    pub alt: bool,
}

/// What the caller has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Effect {
    Nothing,
    Redraw,
    /// The text changed. Search for `text()`, give it to `set_results`, then draw.
    Search,
    /// Open this, remember it in `Usage`, and close the menu.
    Open(Item),
    Close,
    /// Put this on the clipboard. When it was cut, the text changed too, so also search.
    Copy {
        text: String,
        cut: bool,
    },
    /// Read the clipboard and call `paste`.
    Paste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Only the drawing knows how wide letters are. It finds the letter and calls `click_text`.
    Search,
    Item(usize),
    /// An icon of the dock, which works as always.
    Dock,
    /// Empty space.
    Inside,
    Outside,
}

pub struct Panel {
    around: Around,
    frame: Frame,
    field: Field,
    home: Vec<Item>,
    /// Where each section starts in `home`, and how many it has.
    sections: Vec<(Section, usize, usize)>,
    results: Vec<Item>,
    chosen: Option<usize>,
    /// Which column Up and Down try to stay in.
    column: usize,
    scroll: i32,
}

impl Panel {
    pub fn new(around: Around, home: Home) -> Self {
        let mut panel = Self {
            around,
            frame: Frame::new(&around, |_| 0),
            field: Field::default(),
            home: Vec::new(),
            sections: Vec::new(),
            results: Vec::new(),
            chosen: None,
            column: 0,
            scroll: 0,
        };
        panel.set_home(home);
        panel
    }

    /// Also for when pins change while the menu is open.
    pub fn set_home(&mut self, home: Home) {
        self.home.clear();
        self.sections.clear();
        let columns = self.frame.columns;
        let pinned = home.pinned.unwrap_or_default();
        let rows = if pinned.is_empty() { 2 } else { 1 };
        let parts = [
            (Section::Pinned, pinned, usize::MAX),
            (Section::Recent, home.recent, columns),
            (Section::MostUsed, home.most_used, columns * rows),
        ];
        for (section, items, most) in parts {
            let start = self.home.len();
            for item in items {
                // An app is shown once, in the first section it belongs to.
                if self.home.len() - start < most && !self.home.iter().any(|shown| shown.id == item.id) {
                    self.home.push(item);
                }
            }
            let count = self.home.len() - start;
            if count > 0 {
                self.sections.push((section, start, count));
            }
        }
        self.place();
    }

    /// The dock, the screen or its scale changed. Call `set_home` after it, as more may fit now.
    pub fn resize(&mut self, around: Around) {
        self.around = around;
        self.place();
    }

    fn place(&mut self) {
        let sections = &self.sections;
        self.frame = Frame::new(&self.around, |frame| home_height(frame, sections));
        if self.is_home() {
            self.chosen = self.chosen.filter(|index| *index < self.home.len());
        }
        self.scroll_to(self.scroll);
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn field(&self) -> &Field {
        &self.field
    }

    pub fn text(&self) -> &str {
        self.field.text()
    }

    fn is_home(&self) -> bool {
        self.text().trim().is_empty()
    }

    pub fn view(&self) -> View {
        match (self.is_home(), self.items().is_empty()) {
            (true, false) => View::Home,
            (true, true) => View::Welcome,
            (false, false) => View::Results,
            (false, true) => View::NoResults,
        }
    }

    /// What is listed right now.
    pub fn items(&self) -> &[Item] {
        if self.is_home() { &self.home } else { &self.results }
    }

    /// The highlighted item. Enter opens it.
    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// The best result is chosen right away, so that typing and Enter is enough.
    pub fn set_results(&mut self, results: Vec<Item>) {
        self.results = results;
        self.scroll = 0;
        self.column = 0;
        self.chosen = if self.is_home() || self.results.is_empty() { None } else { Some(0) };
    }

    // Where things are, measured from the top left corner of the menu.

    /// Where an item is now. It can be partly or fully outside `frame().view`.
    pub fn item_rect(&self, index: usize) -> Rect {
        self.place_of(index).moved(0, self.frame.view.y - self.scroll)
    }

    /// The items that can be seen, with their places.
    pub fn visible(&self) -> impl Iterator<Item = (usize, &Item, Rect)> {
        let view = self.frame.view;
        self.items()
            .iter()
            .enumerate()
            .map(|(index, item)| (index, item, self.item_rect(index)))
            .filter(move |(.., rect)| rect.bottom() > view.y && rect.y < view.bottom())
    }

    /// The headings that belong above the rows of apps. None among results.
    pub fn titles(&self) -> impl Iterator<Item = (Section, Rect)> {
        let (frame, view) = (self.frame, self.frame.view);
        let mut top = view.y - self.scroll;
        let shown = if self.is_home() { &self.sections[..] } else { &[] };
        shown.iter().map(move |&(section, _, count)| {
            let rect = Rect::new(view.x, top, view.width, frame.title);
            top += section_height(&frame, count);
            (section, rect)
        })
    }

    /// The scroll bar's thumb as (distance from the top of the view, length), or `None` when
    /// everything fits.
    pub fn scroll_bar(&self) -> Option<(i32, i32)> {
        let (all, seen) = (self.height(), self.frame.view.height);
        if all <= seen || seen <= 0 {
            return None;
        }
        let length = (i64::from(seen) * i64::from(seen) / i64::from(all)).max(1) as i32;
        let top = i64::from(self.scroll) * i64::from(seen - length) / i64::from(all - seen);
        Some((top as i32, length))
    }

    /// As in `item_rect`, but measured from the top of the list.
    fn place_of(&self, index: usize) -> Rect {
        let frame = &self.frame;
        if !self.is_home() {
            return Rect::new(frame.view.x, frame.row * index as i32, frame.view.width, frame.row);
        }
        let mut top = 0;
        for &(_, start, count) in &self.sections {
            if index < start + count {
                let (row, column) = ((index - start) / frame.columns, (index - start) % frame.columns);
                return frame.tile_at(column, top + frame.title + frame.tile.1 * row as i32);
            }
            top += section_height(frame, count);
        }
        Rect::default()
    }

    /// How far the list is scrolled down.
    pub fn scroll(&self) -> i32 {
        self.scroll
    }

    /// Of everything listed, also what has to be scrolled to.
    pub fn height(&self) -> i32 {
        if self.is_home() {
            home_height(&self.frame, &self.sections)
        } else {
            self.frame.row * self.results.len() as i32
        }
    }

    fn scroll_to(&mut self, scroll: i32) {
        self.scroll = scroll.min(self.height() - self.frame.view.height).max(0);
    }

    fn choose(&mut self, index: Option<usize>) {
        self.chosen = index;
        let Some(index) = index else { return self.scroll_to(0) };
        let mut rect = self.place_of(index);
        // The first row brings its heading along.
        if self.is_home()
            && self.sections.iter().any(|(_, start, _)| row_has(self.frame.columns, *start, index))
        {
            rect.y -= self.frame.title;
            rect.height += self.frame.title;
        }
        let lowest = rect.bottom() - self.frame.view.height;
        self.scroll_to(self.scroll.max(lowest).min(rect.y));
    }

    // Keyboard.

    /// Takes the number in WM_CHAR.
    pub fn type_unit(&mut self, unit: u16) -> Effect {
        let changed = self.field.type_unit(unit);
        self.after_edit(changed)
    }

    pub fn paste(&mut self, text: &str) -> Effect {
        let changed = self.field.insert(text);
        self.after_edit(changed)
    }

    fn after_edit(&mut self, changed: bool) -> Effect {
        if !changed {
            return Effect::Redraw;
        }
        self.chosen = None;
        self.scroll = 0;
        Effect::Search
    }

    pub fn key(&mut self, key: Key, held: Held) -> Effect {
        let Held { shift, ctrl, alt } = held;
        let ctrl = ctrl && !alt;
        let word = |plain, whole| if ctrl { whole } else { plain };
        match key {
            Key::A | Key::C | Key::V | Key::X if !ctrl => return Effect::Nothing,
            Key::Escape if self.text().is_empty() => return Effect::Close,
            Key::Escape => {
                self.field.clear();
                return self.after_edit(true);
            }
            Key::Enter => {
                let chosen = self.chosen.and_then(|index| self.items().get(index));
                return chosen.map_or(Effect::Nothing, |item| Effect::Open(item.clone()));
            }
            Key::Backspace => {
                let changed = self.field.delete(word(Step::Left, Step::WordLeft));
                return self.after_edit(changed);
            }
            Key::Delete => {
                let changed = self.field.delete(word(Step::Right, Step::WordRight));
                return self.after_edit(changed);
            }
            Key::A => self.field.select_all(),
            Key::V => return Effect::Paste,
            Key::C | Key::X => {
                let text = self.field.selected().to_owned();
                if text.is_empty() {
                    return Effect::Nothing;
                }
                let cut = key == Key::X;
                if cut {
                    let changed = self.field.delete(Step::Left);
                    let _ = self.after_edit(changed);
                }
                return Effect::Copy { text, cut };
            }
            Key::Up => self.move_rows(-1),
            Key::Down => self.move_rows(1),
            Key::PageUp | Key::PageDown => {
                let height = if self.is_home() { self.frame.tile.1 } else { self.frame.row };
                let rows = (self.frame.view.height / height.max(1)).max(1);
                self.move_rows(if key == Key::PageUp { -rows } else { rows });
            }
            Key::Tab => self.move_one(if shift { -1 } else { 1 }),
            // With an app chosen among the rows, the arrows belong to the rows.
            Key::Left | Key::Right if self.is_home() && !shift && !ctrl && self.chosen.is_some() => {
                self.move_one(if key == Key::Left { -1 } else { 1 });
            }
            Key::Left => self.field.step(word(Step::Left, Step::WordLeft), shift),
            Key::Right => self.field.step(word(Step::Right, Step::WordRight), shift),
            Key::Home => self.field.step(Step::Start, shift),
            Key::End => self.field.step(Step::End, shift),
        }
        Effect::Redraw
    }

    /// The Windows key closes the menu, whatever was typed.
    pub fn windows_key(&self) -> Effect {
        Effect::Close
    }

    fn move_one(&mut self, by: isize) {
        let count = self.items().len();
        let next = match self.chosen {
            None if by > 0 => Some(0),
            None => None,
            // Before the first app is the search bar.
            Some(0) if by < 0 && self.is_home() => None,
            Some(index) => Some(index.saturating_add_signed(by)),
        };
        let next = next.filter(|_| count > 0).map(|index| index.min(count - 1));
        if let Some(index) = next {
            self.column = self.column_of(index);
        }
        self.choose(next);
    }

    fn move_rows(&mut self, by: i32) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let Some(chosen) = self.chosen else {
            if by > 0 {
                self.column = 0;
                self.choose(Some(0));
            }
            return;
        };
        let row = rows.iter().rposition(|(start, _)| *start <= chosen).unwrap_or(0) as i32 + by;
        if row < 0 && self.is_home() && by == -1 {
            return self.choose(None);
        }
        let (start, count) = rows[row.clamp(0, rows.len() as i32 - 1) as usize];
        // A short row does not make it forget the column.
        self.choose(Some(start + self.column.min(count - 1)));
    }

    /// The first item and the number of items of every row.
    fn rows(&self) -> Vec<(usize, usize)> {
        if !self.is_home() {
            return (0..self.results.len()).map(|index| (index, 1)).collect();
        }
        let columns = self.frame.columns;
        let of_section = |&(_, start, count): &(Section, usize, usize)| {
            (0..count).step_by(columns).map(move |at| (start + at, columns.min(count - at)))
        };
        self.sections.iter().flat_map(of_section).collect()
    }

    fn column_of(&self, index: usize) -> usize {
        self.rows().iter().rfind(|(start, _)| *start <= index).map_or(0, |(start, _)| index - start)
    }

    // Mouse. Positions are measured from the top left corner of the menu.

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        let frame = &self.frame;
        if !Rect::new(0, 0, frame.open.width, frame.open.height).contains(x, y) {
            Hit::Outside
        } else if frame.search.contains(x, y) {
            Hit::Search
        } else if frame.dock.contains(x, y) {
            Hit::Dock
        } else if frame.view.contains(x, y) {
            let item = self.visible().find(|(.., rect)| rect.contains(x, y));
            item.map_or(Hit::Inside, |(index, ..)| Hit::Item(index))
        } else {
            Hit::Inside
        }
    }

    /// Call it only when the mouse really moved. Windows also reports a mouse that lies still, and then
    /// it would take the choice away from the keyboard.
    pub fn mouse_move(&mut self, x: i32, y: i32) -> Effect {
        match self.hit(x, y) {
            Hit::Item(index) if self.chosen != Some(index) => {
                // Chosen without scrolling, or a half visible row would slip away under the mouse.
                self.chosen = Some(index);
                self.column = self.column_of(index);
                Effect::Redraw
            }
            _ => Effect::Nothing,
        }
    }

    /// Call it when the button is released over what it was pressed on.
    pub fn click(&mut self, x: i32, y: i32) -> Effect {
        match self.hit(x, y) {
            Hit::Item(index) => Effect::Open(self.items()[index].clone()),
            Hit::Outside => Effect::Close,
            _ => Effect::Nothing,
        }
    }

    /// `at` is in bytes. `select` is for dragging or Shift.
    pub fn click_text(&mut self, at: usize, select: bool) -> Effect {
        self.field.place(at, select);
        Effect::Redraw
    }

    pub fn double_click_text(&mut self, at: usize) -> Effect {
        self.field.select_word(at);
        Effect::Redraw
    }

    /// Down is positive, in real pixels.
    pub fn wheel(&mut self, pixels: i32) -> Effect {
        let before = self.scroll;
        self.scroll_to(self.scroll.saturating_add(pixels));
        if self.scroll == before { Effect::Nothing } else { Effect::Redraw }
    }
}

fn section_height(frame: &Frame, count: usize) -> i32 {
    frame.title + frame.tile.1 * count.div_ceil(frame.columns) as i32
}

fn home_height(frame: &Frame, sections: &[(Section, usize, usize)]) -> i32 {
    sections.iter().map(|&(_, _, count)| section_height(frame, count)).sum()
}

/// Whether `index` is in the row that begins at `start`.
fn row_has(columns: usize, start: usize, index: usize) -> bool {
    (start..start + columns).contains(&index)
}

#[cfg(test)]
mod tests {
    use super::super::App;
    use super::*;

    const PLAIN: Held = Held { shift: false, ctrl: false, alt: false };
    const CTRL: Held = Held { ctrl: true, ..PLAIN };
    const ALT_GR: Held = Held { alt: true, ..CTRL };

    fn items(name: &str, count: usize) -> Vec<Item> {
        (0..count)
            .map(|number| Item {
                id: format!("{name}{number}"),
                name: format!("{name} {number}"),
                target: format!("shell:AppsFolder\\{name}{number}"),
                kind: Kind::App,
            })
            .collect()
    }

    fn around(width: i32, height: i32) -> Around {
        let dock = Rect::new((width - 200) / 2, height - 72, 200, 60);
        Around { dock, screen: Rect::new(0, 0, width, height), icon: 32, scale: 1.0 }
    }

    /// 8 pins, 6 recent and 4 most used, in 6 columns: rows of 6, 2, 6 and 4.
    fn panel() -> Panel {
        let home =
            Home { pinned: Some(items("pin", 8)), recent: items("recent", 20), most_used: items("used", 4) };
        let panel = Panel::new(around(1920, 1080), home);
        assert_eq!(panel.frame().columns, 6);
        panel
    }

    fn type_text(panel: &mut Panel, text: &str, results: usize) {
        for unit in text.encode_utf16() {
            assert_eq!(panel.type_unit(unit), Effect::Search);
            panel.set_results(items("found", results));
        }
    }

    fn press(panel: &mut Panel, keys: &[Key]) {
        for key in keys {
            assert_eq!(panel.key(*key, PLAIN), Effect::Redraw, "{key:?}");
        }
    }

    fn opened(effect: Effect) -> String {
        match effect {
            Effect::Open(item) => item.id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sections_take_what_fits_and_show_an_app_once() {
        let mut shared = items("recent", 20);
        shared.extend(items("used", 20));
        let home = Home { pinned: Some(items("pin", 2)), recent: items("recent", 20), most_used: shared };
        let sections = |panel: &Panel| panel.sections.iter().map(|part| (part.0, part.2)).collect::<Vec<_>>();
        let panel = Panel::new(around(1920, 1080), home.clone());
        assert_eq!(sections(&panel), [(Section::Pinned, 2), (Section::Recent, 6), (Section::MostUsed, 6)]);
        assert_eq!(panel.titles().count(), 3);
        let panel = Panel::new(around(1920, 1080), Home { pinned: None, ..home });
        assert_eq!(sections(&panel), [(Section::Recent, 6), (Section::MostUsed, 12)]);
    }

    #[test]
    fn the_four_views() {
        let mut panel = Panel::new(around(1920, 1080), Home::default());
        assert_eq!(panel.view(), View::Welcome);
        press(&mut panel, &[Key::Down, Key::Up, Key::Tab, Key::PageDown]);
        assert_eq!(panel.key(Key::Enter, PLAIN), Effect::Nothing);
        type_text(&mut panel, "q", 0);
        assert_eq!(panel.view(), View::NoResults);
        press(&mut panel, &[Key::Down, Key::Up, Key::Tab, Key::PageDown]);
        assert_eq!(panel.key(Key::Enter, PLAIN), Effect::Nothing);
        type_text(&mut panel, "x", 3);
        assert_eq!(panel.view(), View::Results);
        assert_eq!(self::panel().view(), View::Home);
    }

    #[test]
    fn type_and_enter_opens_the_best_result() {
        let mut panel = panel();
        press(&mut panel, &[Key::Down, Key::Right]);
        type_text(&mut panel, "ste", 5);
        assert_eq!((panel.text(), panel.chosen()), ("ste", Some(0)));
        assert_eq!(opened(panel.key(Key::Enter, PLAIN)), "found0");
        press(&mut panel, &[Key::Down, Key::Down, Key::Up]);
        assert_eq!(opened(panel.key(Key::Enter, PLAIN)), "found1");
    }

    #[test]
    fn enter_before_the_new_results_opens_nothing_old() {
        let mut panel = panel();
        type_text(&mut panel, "s", 5);
        assert_eq!(panel.type_unit(b't'.into()), Effect::Search);
        assert_eq!(panel.key(Key::Enter, PLAIN), Effect::Nothing);
    }

    #[test]
    fn arrows_cross_the_rows() {
        let mut panel = panel();
        assert_eq!(panel.chosen(), None);
        let mut go = |key, to| {
            press(&mut panel, &[key]);
            assert_eq!(panel.chosen(), to, "{key:?}");
        };
        go(Key::Up, None);
        go(Key::Down, Some(0));
        for index in 1..=4 {
            go(Key::Right, Some(index));
        }
        // The second row has only two apps, and the column comes back after it.
        go(Key::Down, Some(7));
        go(Key::Down, Some(12));
        go(Key::Down, Some(17));
        go(Key::Down, Some(17));
        go(Key::Right, Some(17));
        go(Key::Up, Some(11));
        go(Key::Up, Some(7));
        go(Key::Left, Some(6));
        go(Key::Left, Some(5));
        go(Key::Up, None);
    }

    #[test]
    fn left_and_right_edit_the_text_among_results() {
        let mut panel = panel();
        type_text(&mut panel, "stam", 3);
        press(&mut panel, &[Key::Left, Key::Left]);
        type_text(&mut panel, "e", 3);
        assert_eq!(panel.text(), "steam");
    }

    #[test]
    fn escape_clears_then_closes() {
        let mut panel = panel();
        type_text(&mut panel, "abc", 1);
        assert_eq!(panel.windows_key(), Effect::Close);
        assert_eq!(panel.key(Key::Escape, PLAIN), Effect::Search);
        panel.set_results(Vec::new());
        assert_eq!((panel.view(), panel.chosen()), (View::Home, None));
        assert_eq!(panel.key(Key::Escape, PLAIN), Effect::Close);
    }

    #[test]
    fn clipboard() {
        let mut panel = panel();
        assert_eq!(panel.key(Key::C, CTRL), Effect::Nothing);
        assert_eq!(panel.key(Key::V, CTRL), Effect::Paste);
        assert_eq!(panel.paste("visual studio"), Effect::Search);
        assert_eq!(panel.key(Key::A, CTRL), Effect::Redraw);
        assert_eq!(panel.key(Key::C, CTRL), Effect::Copy { text: "visual studio".into(), cut: false });
        assert_eq!(panel.key(Key::X, CTRL), Effect::Copy { text: "visual studio".into(), cut: true });
        assert_eq!(panel.text(), "");
        assert_eq!(panel.key(Key::X, PLAIN), Effect::Nothing);
        let _ = panel.paste("visual studio");
        assert_eq!(panel.key(Key::Backspace, CTRL), Effect::Search);
        assert_eq!(panel.text(), "visual ");
    }

    #[test]
    fn alt_gr_types_letters() {
        let mut panel = panel();
        type_text(&mut panel, "zaj", 1);
        for key in [Key::A, Key::C, Key::V, Key::X] {
            assert_eq!(panel.key(key, ALT_GR), Effect::Nothing);
        }
        type_text(&mut panel, "ą", 1);
        assert_eq!(panel.text(), "zają");
    }

    #[test]
    fn home_follows_the_settings() {
        let app = |name: &str| App { name: name.into(), id: format!("{name}!App") };
        let index = Index::new(["Steam", "Spotify", "Excel"].map(app).into());
        let mut usage = Usage::default();
        usage.opened("Spotify!App", 1000);
        usage.opened("Steam!App", 2000);
        let names = |items: &[Item]| items.iter().map(|item| item.name.clone()).collect::<Vec<_>>();

        let pinned = vec!["Gone!App".into(), "Steam!App".into()];
        let mut settings = Start { pinned, ..Start::default() };
        let home = Home::new(&index, &usage, &settings, 3000);
        assert_eq!(names(&home.pinned.unwrap()), ["Steam"]);
        assert_eq!(names(&home.recent), ["Spotify"]);

        settings.show_pinned = false;
        let home = Home::new(&index, &usage, &settings, 3000);
        assert_eq!((home.pinned, names(&home.recent)), (None, vec!["Steam".into(), "Spotify".into()]));
        assert_eq!(home.most_used.len(), 2);
    }

    #[test]
    fn a_small_screen_scrolls_to_the_choice() {
        let mut panel =
            Panel::new(around(1024, 600), Home { pinned: Some(items("pin", 60)), ..Home::default() });
        let view = panel.frame().view;
        assert!(panel.frame().open.y >= 0 && panel.scroll_bar().is_some());
        for _ in 0..12 {
            press(&mut panel, &[Key::Down]);
            let rect = panel.item_rect(panel.chosen().unwrap());
            assert!(rect.y >= view.y && rect.bottom() <= view.bottom(), "{rect:?} in {view:?}");
        }
        assert_eq!(panel.chosen(), Some(54));
        let (top, length) = panel.scroll_bar().unwrap();
        assert_eq!(top + length, view.height);
        assert!(panel.visible().count() < 60);
        press(&mut panel, &[Key::PageUp; 9]);
        // The heading is back as well.
        assert_eq!((panel.chosen(), panel.scroll), (Some(0), 0));
        assert_eq!(panel.wheel(-50), Effect::Nothing);
        assert_eq!(panel.wheel(1_000_000), Effect::Redraw);
        assert_eq!(panel.scroll, panel.height() - view.height);
    }

    #[test]
    fn every_place_can_be_clicked() {
        let mut panel = panel();
        let frame = *panel.frame();
        for index in 0..panel.items().len() {
            let rect = panel.item_rect(index);
            let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
            assert_eq!(panel.hit(x, y), Hit::Item(index));
            let _ = panel.mouse_move(x, y);
            assert_eq!(panel.chosen(), Some(index));
            assert_eq!(panel.mouse_move(x, y), Effect::Nothing);
            let id = panel.items()[index].id.clone();
            assert_eq!(opened(panel.click(x, y)), id);
        }
        let (_, title) = panel.titles().next().unwrap();
        assert_eq!(panel.hit(title.x + 1, title.y + 1), Hit::Inside);
        assert_eq!(panel.hit(frame.search.x + 5, frame.search.y + 5), Hit::Search);
        assert_eq!(panel.hit(frame.dock.x + 5, frame.dock.y + 5), Hit::Dock);
        assert_eq!(panel.hit(0, 0), Hit::Inside);
        assert_eq!(panel.click(-1, 20), Effect::Close);
        assert_eq!(panel.click(frame.search.x, frame.search.y), Effect::Nothing);
    }

    #[test]
    fn nothing_scrolled_under_the_search_bar_can_be_clicked() {
        let mut panel =
            Panel::new(around(1024, 600), Home { pinned: Some(items("pin", 60)), ..Home::default() });
        let _ = panel.wheel(150);
        let view = panel.frame().view;
        assert!(panel.item_rect(0).y < view.y);
        assert!(!matches!(panel.hit(view.x + 10, view.y - 1), Hit::Item(_)));
        assert!(!matches!(panel.hit(view.x + 10, view.bottom()), Hit::Item(_)));
    }

    #[test]
    fn keeps_its_size_while_typing() {
        let mut panel = panel();
        let before = *panel.frame();
        type_text(&mut panel, "a", 40);
        assert_eq!(*panel.frame(), before);
        assert!(panel.scroll_bar().is_some());
    }

    #[test]
    fn survives_changes_while_open() {
        let mut panel = panel();
        press(&mut panel, &[Key::Down, Key::PageDown]);
        panel.resize(around(800, 500));
        panel.set_home(Home { recent: items("recent", 1), ..Home::default() });
        assert_eq!(panel.chosen(), None);
        press(&mut panel, &[Key::Down]);
        assert_eq!(opened(panel.key(Key::Enter, PLAIN)), "recent0");
    }
}
