//! How big the notch is and where everything in it goes, for every state. The drawing side asks
//! for a layout when something changes, draws it, and animates from the old one to the new one.
//!
//! Everything is measured from the top left corner of the notch, in units that are `Layout::zoom`
//! pixels big at 100% scale. The notch itself belongs in the middle of the top edge of the screen.

use crate::alerts::Alert;
use crate::lists::Page;
use crate::notch::{Popup, View};
use crate::notch_style::{Item, NotchStyle};
use crate::timers;

const EDGE: f32 = 12.0;
const GAP: f32 = 8.0;
/// Resting icons, and the covers and toggles that go with them.
const ICON: f32 = 16.0;
const BUTTON: f32 = 28.0;
const COVER: f32 = 44.0;
const LINE: f32 = 18.0;
const BAR: f32 = 4.0;
const TOGGLE: f32 = 40.0;
/// The row with the clock and the date in the quick settings.
const HEAD: f32 = 28.0;
const GEAR: f32 = 28.0;
const BARS: f32 = 14.0;
const VOLUME_ROW: f32 = 30.0;
/// A long title is cut off instead of making the notch huge.
const LONGEST_RESTING_TITLE: f32 = 160.0;
const PLAYER_WIDTH: f32 = 340.0;
const PANEL_WIDTH: f32 = 320.0;
const POPUP_WIDTH: (f32, f32) = (200.0, 360.0);
const MOST_APPS: usize = 5;
/// One row of a list, and the most of a list that is visible at once.
const ROW: f32 = 40.0;
const LIST: f32 = 5.5 * ROW;
const MORE: f32 = 28.0;
const SWITCH: (f32, f32) = (38.0, 20.0);
/// The small symbols that lead to pages.
const TOOL: f32 = 30.0;
const CHIP: f32 = 28.0;
const CHIP_GAP: f32 = 5.0;
/// Where one line can be typed.
const FIELD: f32 = 32.0;
/// At the end of a row, to take it away.
const REMOVE: f32 = 28.0;
const VOLUME_POPUP: (f32, f32) = (210.0, 34.0);
/// The two buttons when a timer is over.
const ANSWER: (f32, f32) = (56.0, 28.0);
/// How big things are while open. This makes them match the dock: its icons are about as big as the
/// buttons and the cover.
const OPEN: f32 = 1.45;
/// The same while resting, as far as the height allows.
const RESTING: f32 = 1.3;
/// Everything still fits next to each other when there is this much room.
const NARROWEST: f32 = 240.0;

/// What the layout depends on. Text widths are measured by the drawing side, without any zoom.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    /// In pixels at 100% scale.
    pub screen: (f32, f32),
    pub clock_width: f32,
    pub date_width: f32,
    /// The title of the song. `None` if there is no song, playing or paused.
    pub song_width: Option<f32>,
    /// Whether music plays right now.
    pub playing: bool,
    /// The temperature, and how full the battery is. `None` if that is not known.
    pub weather_width: Option<f32>,
    pub battery_width: Option<f32>,
    /// The time that is left on a timer.
    pub timer_width: Option<f32>,
    /// How many files lie on the shelf, if there are any.
    pub files_width: Option<f32>,
    /// Whether the player says how far along the song is.
    pub has_progress: bool,
    /// The wider of the two lines of the pop-up.
    pub popup_width: f32,
    pub has_wifi: bool,
    pub has_bluetooth: bool,
    /// How many apps have a volume.
    pub apps: usize,
    /// Whether there is something that plays sound.
    pub has_speakers: bool,
    pub list: ListFacts,
}

/// The same for the list that is open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ListFacts {
    pub rows: usize,
    /// How many of them can be taken away.
    pub removable: usize,
    pub has_switch: bool,
    /// Whether there is a last line.
    pub has_more: bool,
    /// How far down it was scrolled.
    pub offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Clock,
    Date,
    Cover,
    SongTitle,
    SongArtist,
    /// The whole bar. Fill it with `Progress::fraction`.
    SongProgress,
    Previous,
    PlayPause,
    Next,
    /// An icon while resting, a button with a name in the quick settings.
    Wifi,
    Bluetooth,
    VolumeIcon,
    Weather,
    Temperature,
    MusicBars,
    Battery,
    BatteryLevel,
    Timer,
    TimerLeft,
    Files,
    FileCount,
    /// A symbol in the quick settings that leads to a page.
    Tool(Item),
    /// The name of the speakers, above the volumes.
    Speakers,
    /// Opens the settings of Windows.
    Settings,
    /// One app's volume, counted in the order `Volumes` gives them.
    AppVolume(usize),
    Back,
    ListTitle,
    ListSwitch,
    /// Says why a list is empty, in the place of its first row.
    Hint,
    Row(usize),
    /// Takes away the row with this number.
    Remove(usize),
    /// Starts one of `timers::PRESETS`.
    Chip(usize),
    /// The line to type a timer or a reminder in.
    Field,
    /// The page in the settings of Windows.
    More,
    /// The app a message came from.
    PopupIcon,
    /// Who a message is from.
    PopupTitle,
    PopupText,
    /// The whole bar.
    PopupVolume,
    Snooze,
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}

/// A radio in the quick settings: the round part switches it, and the rest opens its list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub switch: Rect,
    pub open: Rect,
}

impl Tile {
    pub fn new(place: &Rect) -> Self {
        let size = place.height;
        Self {
            switch: Rect { width: size, ..*place },
            open: Rect { x: place.x + size, width: (place.width - size).max(0.0), ..*place },
        }
    }
}

/// Where things go in the row of one app's volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeRow {
    pub icon: Rect,
    pub name: Rect,
    /// The bar itself. It can be grabbed above and below as well.
    pub slider: Rect,
    pub number: Rect,
}

impl VolumeRow {
    pub fn new(row: &Rect) -> Self {
        const PICTURE: f32 = 22.0;
        const NUMBER: f32 = 30.0;
        let middle = |height: f32| row.y + (row.height - height) / 2.0;
        let name = row.x + PICTURE + GAP;
        let slider = name + (row.width * 0.3).round() + GAP;
        let number = row.x + row.width - NUMBER;
        Self {
            icon: Rect::new(row.x, middle(PICTURE), PICTURE, PICTURE),
            name: Rect::new(name, middle(LINE), slider - GAP - name, LINE),
            slider: Rect::new(slider, middle(BAR), (number - GAP - slider).max(1.0), BAR),
            number: Rect::new(number, middle(LINE), NUMBER, LINE),
        }
    }

    /// What grabbing the slider here means, or `None` if this is next to it.
    pub fn grab(&self, x: f32) -> Option<f32> {
        let near = x >= self.slider.x - GAP / 2.0 && x < self.number.x;
        near.then(|| self.level(x))
    }

    /// From 0 to 1, also when the mouse went past an end while dragging.
    pub fn level(&self, x: f32) -> f32 {
        ((x - self.slider.x) / self.slider.width).clamp(0.0, 1.0)
    }
}

/// Zero and empty while the notch is hidden.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// How many pixels one unit is at 100% scale.
    pub zoom: f32,
    pub width: f32,
    pub height: f32,
    /// For the two bottom corners.
    pub radius: f32,
    pub parts: Vec<(Part, Rect)>,
    /// Everything between the title and the last line of a list.
    pub list: Option<Scroller>,
}

/// A part of the notch that can be longer than there is room for.
#[derive(Clone, Debug, PartialEq)]
pub struct Scroller {
    /// What is visible of it.
    pub area: Rect,
    /// All of it.
    pub height: f32,
    pub offset: f32,
    /// As if the top of the area was the top of the notch.
    pub parts: Vec<(Part, Rect)>,
}

impl Scroller {
    /// The furthest it can be scrolled.
    pub fn end(&self) -> f32 {
        (self.height - self.area.height).max(0.0)
    }

    /// Where to scroll so that all of this can be seen.
    pub fn reveal(&self, place: &Rect) -> f32 {
        let least = place.y + place.height - self.area.height;
        self.offset.max(least).min(place.y).clamp(0.0, self.end())
    }

    /// The little bar on the right, or `None` if everything is visible.
    pub fn thumb(&self) -> Option<Rect> {
        const WIDTH: f32 = 3.0;
        if self.end() <= 0.5 {
            return None;
        }
        let height = (self.area.height * self.area.height / self.height).max(4.0 * WIDTH);
        let y = self.area.y + (self.area.height - height) * self.offset / self.end();
        Some(Rect::new(self.area.x + self.area.width + (EDGE - WIDTH) / 2.0, y, WIDTH, height))
    }
}

/// What is under the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub part: Part,
    /// Counted from the top of the list if it is in there.
    pub place: Rect,
    pub in_list: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self { zoom: 1.0, width: 0.0, height: 0.0, radius: 0.0, parts: Vec::new(), list: None }
    }
}

impl Layout {
    pub fn at(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some(list) = &self.list
            && list.area.contains(x, y)
        {
            let y = y - list.area.y + list.offset;
            let found = list.parts.iter().find(|(_, place)| place.contains(x, y))?;
            return Some(Hit { part: found.0, place: found.1, in_list: true });
        }
        let found = self.parts.iter().find(|(_, place)| place.contains(x, y))?;
        Some(Hit { part: found.0, place: found.1, in_list: false })
    }

    pub fn find(&self, part: Part) -> Option<Hit> {
        let found = |parts: &[(Part, Rect)]| parts.iter().find(|(known, _)| *known == part).copied();
        if let Some((part, place)) = found(&self.parts) {
            return Some(Hit { part, place, in_list: false });
        }
        let (part, place) = self.list.as_ref().and_then(|list| found(&list.parts))?;
        Some(Hit { part, place, in_list: true })
    }

    /// The next thing for the arrow keys, in a list. Stops at both ends.
    pub fn step(&self, from: Option<Part>, down: bool) -> Option<Part> {
        let list = self.list.as_ref()?;
        let stops: Vec<Part> = [Part::Back, Part::ListSwitch]
            .into_iter()
            .chain((0..timers::PRESETS.len()).map(Part::Chip))
            .filter(|part| self.find(*part).is_some())
            .chain(list.parts.iter().map(|(part, _)| *part).filter(|part| is_stop(*part)))
            .chain([Part::More].into_iter().filter(|part| self.find(*part).is_some()))
            .collect();
        let Some(at) = from.and_then(|from| stops.iter().position(|stop| *stop == from)) else {
            // The first row, and from below the last line.
            return if down { list.parts.first().map(|(part, _)| *part) } else { stops.last().copied() };
        };
        let next = if down { (at + 1).min(stops.len() - 1) } else { at.saturating_sub(1) };
        Some(stops[next])
    }

    fn sized(width: f32, height: f32, style: &NotchStyle) -> Self {
        let radius = (style.corner_radius as f32).min(height).min(width / 2.0);
        Self { width, height, radius, ..Self::default() }
    }

    fn put(&mut self, part: Part, x: f32, y: f32, width: f32, height: f32) {
        self.parts.push((part, Rect::new(x, y, width, height)));
    }
}

/// Del takes a row away, so the little cross does not need a stop of its own.
fn is_stop(part: Part) -> bool {
    !matches!(part, Part::Hint | Part::Remove(_))
}

pub fn solve(view: &View<'_>, style: &NotchStyle, facts: &Facts) -> Layout {
    let wanted = style.scale as f32 / 100.0;
    let (width, height) = facts.screen;
    let zoom = (OPEN * wanted).min(width / NARROWEST);
    let open = &Facts { screen: (width / zoom, height / zoom), ..*facts };
    let layout = match view {
        View::Hidden => return Layout::default(),
        View::Popup(popup) => Some(pop_up(popup, style, open)),
        View::Ring(_) => Some(ring(style, open)),
        View::Player => Some(player(style, open)),
        View::Expanded => quick_settings(style, open),
        View::List(page) => Some(list(*page, style, open)),
        View::Clock => None,
    };
    if let Some(layout) = layout {
        return Layout { zoom, ..layout };
    }
    let zoom = resting_zoom(style);
    let small = Facts { screen: (width / zoom, height / zoom), ..*facts };
    let pixels = |size: u32| size as f32 / zoom;
    let layout = resting(style, (pixels(style.width), pixels(style.height)), &small);
    // The corners are a fixed size here, like the height.
    let radius = pixels(style.corner_radius).min(layout.height).min(layout.width / 2.0);
    Layout { zoom, radius, ..layout }
}

/// How many pixels one unit is at 100% scale while the notch rests.
pub fn resting_zoom(style: &NotchStyle) -> f32 {
    (RESTING * style.scale as f32 / 100.0).min(style.height as f32 / (LINE + 2.0))
}

/// Everything in one row, centered. What does not fit on the screen is left out.
fn resting(style: &NotchStyle, (least, height): (f32, f32), facts: &Facts) -> Layout {
    let room = facts.screen.0 - 2.0 * EDGE;
    let mut row: Vec<(Part, f32)> = Vec::new();
    let mut used = 0.0;
    for item in style.resting.iter() {
        let parts: &[(Part, f32)] = match item {
            Item::Clock => &[(Part::Clock, facts.clock_width)],
            Item::Date => &[(Part::Date, facts.date_width)],
            Item::NowPlaying => match facts.song_width {
                Some(title) => {
                    &[(Part::Cover, ICON + 4.0), (Part::SongTitle, title.min(LONGEST_RESTING_TITLE))]
                }
                None => &[],
            },
            Item::Wifi if facts.has_wifi => &[(Part::Wifi, ICON)],
            Item::Bluetooth if facts.has_bluetooth => &[(Part::Bluetooth, ICON)],
            Item::Volume => &[(Part::VolumeIcon, ICON)],
            Item::Weather => match facts.weather_width {
                Some(width) => &[(Part::Weather, ICON + 2.0), (Part::Temperature, width)],
                None => &[],
            },
            Item::Timers => match facts.timer_width {
                Some(width) => &[(Part::Timer, ICON), (Part::TimerLeft, width)],
                None => &[],
            },
            Item::Files => match facts.files_width {
                Some(width) => &[(Part::Files, ICON), (Part::FileCount, width)],
                None => &[],
            },
            // The cover is there already if the title of the song is.
            Item::Music if facts.playing && style.resting.contains(Item::NowPlaying) => {
                &[(Part::MusicBars, BARS)]
            }
            Item::Music if facts.playing => &[(Part::Cover, ICON), (Part::MusicBars, BARS)],
            Item::Battery if !(facts.playing && style.resting.contains(Item::Music)) => {
                match facts.battery_width {
                    Some(width) => &[(Part::Battery, ICON + 4.0), (Part::BatteryLevel, width)],
                    None => &[],
                }
            }
            _ => &[],
        };
        let needs: f32 = parts.iter().map(|(_, width)| width + GAP).sum();
        // The very last gap is not really there.
        if used + needs - GAP <= room {
            used += needs;
            row.extend_from_slice(parts);
        }
    }
    let content = (used - GAP).max(0.0);
    // The clock is in the middle with the rest at both ends. Without a clock, everything stays
    // together.
    let clock = row.iter().position(|(part, _)| *part == Part::Clock).filter(|_| row.len() > 1);
    let wide = |row: &[(Part, f32)]| row.iter().map(|(_, width)| width + GAP).sum::<f32>();
    let mut needs = content;
    if let Some(at) = clock {
        // A little wider if that is all it takes.
        let middle = row[at].1 + 2.0 * wide(&row[..at]).max(wide(&row[at + 1..]));
        if middle - content < 4.0 * EDGE {
            needs = middle;
        }
    }
    let width = least.max(needs + 2.0 * EDGE).min(facts.screen.0);

    let mut layout = Layout::sized(width, height, style);
    let mut x = if clock.is_some() { EDGE } else { (width - content) / 2.0 };
    for (index, (part, size)) in row.iter().enumerate() {
        let (part, size) = (*part, *size);
        let after = wide(&row[index..]) - GAP;
        if Some(index) == clock {
            x = ((width - size) / 2.0).min(width - EDGE - after).max(x);
        } else if clock.is_some_and(|clock| index == clock + 1) {
            x = width - EDGE - after;
        }
        let text = matches!(
            part,
            Part::Clock
                | Part::Date
                | Part::SongTitle
                | Part::Temperature
                | Part::BatteryLevel
                | Part::TimerLeft
                | Part::FileCount
        );
        let tall = if text { LINE } else { size }.min(height);
        layout.put(part, x, (height - tall) / 2.0, size, tall);
        x += size + GAP;
    }
    layout
}

fn pop_up(popup: &Popup, style: &NotchStyle, facts: &Facts) -> Layout {
    let icon = 2.0 * LINE;
    let (narrowest, widest) = POPUP_WIDTH;
    let wanted = (2.0 * EDGE + icon + GAP + facts.popup_width).clamp(narrowest, widest);
    let width = wanted.min(facts.screen.0);
    let (picture, title, text) = match popup {
        Popup::Alert(Alert::Volume { .. }) => return volume(style, facts),
        Popup::Message { .. } | Popup::Alert(_) => (Part::PopupIcon, Part::PopupTitle, Part::PopupText),
        Popup::Song(_) => (Part::Cover, Part::SongTitle, Part::SongArtist),
    };
    let mut layout = Layout::sized(width, icon + 2.0 * GAP, style);
    let x = EDGE + icon + GAP;
    let room = (width - x - EDGE).max(0.0);
    layout.put(picture, EDGE, GAP, icon, icon);
    layout.put(title, x, GAP, room, LINE);
    layout.put(text, x, GAP + LINE, room, LINE);
    layout
}

/// One slim line: a symbol, a bar and a number.
fn volume(style: &NotchStyle, facts: &Facts) -> Layout {
    const NUMBER: f32 = 24.0;
    let (width, height) = (VOLUME_POPUP.0.min(facts.screen.0), VOLUME_POPUP.1);
    let mut layout = Layout::sized(width, height, style);
    let bar = EDGE + ICON + GAP;
    let number = width - EDGE - NUMBER;
    layout.put(Part::PopupIcon, EDGE, (height - ICON) / 2.0, ICON, ICON);
    layout.put(Part::PopupVolume, bar, (height - BAR) / 2.0, number - GAP - bar, BAR);
    layout.put(Part::PopupText, number, (height - LINE) / 2.0, NUMBER, LINE);
    layout
}

fn ring(style: &NotchStyle, facts: &Facts) -> Layout {
    let icon = 2.0 * LINE;
    let (wide, tall) = ANSWER;
    let others = 2.0 * EDGE + icon + 2.0 * (GAP + wide) + GAP;
    let (narrowest, widest) = POPUP_WIDTH;
    let wanted = others + facts.popup_width.clamp(narrowest - 120.0, widest - 180.0);
    let width = wanted.min(facts.screen.0);
    let mut layout = Layout::sized(width, icon + 2.0 * GAP, style);
    let x = EDGE + icon + GAP;
    let room = (width - others).max(0.0);
    layout.put(Part::PopupIcon, EDGE, GAP, icon, icon);
    layout.put(Part::PopupTitle, x, GAP, room, LINE);
    layout.put(Part::PopupText, x, GAP + LINE, room, LINE);
    let y = GAP + (icon - tall) / 2.0;
    layout.put(Part::Snooze, width - EDGE - 2.0 * wide - GAP, y, wide, tall);
    layout.put(Part::Stop, width - EDGE - wide, y, wide, tall);
    layout
}

fn player(style: &NotchStyle, facts: &Facts) -> Layout {
    let width = PLAYER_WIDTH.min(facts.screen.0);
    let mut layout = Layout::sized(width, COVER + 2.0 * EDGE, style);
    song(&mut layout, EDGE, width - GEAR - GAP, facts);
    layout.put(Part::Settings, width - EDGE - GEAR, EDGE + (COVER - GEAR) / 2.0, GEAR, GEAR);
    layout
}

/// Cover, title, artist, progress and buttons in one strip as high as the cover.
fn song(layout: &mut Layout, y: f32, width: f32, facts: &Facts) {
    let buttons = width - EDGE - 3.0 * BUTTON;
    let x = EDGE + COVER + GAP;
    let room = (buttons - GAP - x).max(0.0);
    layout.put(Part::Cover, EDGE, y, COVER, COVER);
    // Without progress the two lines sit in the middle.
    let top = if facts.has_progress { y } else { y + (COVER - 2.0 * LINE) / 2.0 };
    layout.put(Part::SongTitle, x, top, room, LINE);
    layout.put(Part::SongArtist, x, top + LINE, room, LINE);
    if facts.has_progress {
        layout.put(Part::SongProgress, x, y + COVER - BAR, room, BAR);
    }
    for (index, button) in [Part::Previous, Part::PlayPause, Part::Next].into_iter().enumerate() {
        layout.put(button, buttons + index as f32 * BUTTON, y + (COVER - BUTTON) / 2.0, BUTTON, BUTTON);
    }
}

/// A title, rows that scroll, and a last line that leads to Windows.
fn list(page: Page, style: &NotchStyle, facts: &Facts) -> Layout {
    let width = PANEL_WIDTH.min(facts.screen.0);
    let full = width - 2.0 * EDGE;
    let apps = if page == Page::Sound { facts.apps } else { 0 };
    let mut parts = Vec::new();
    let mut height = 0.0;
    for row in 0..facts.list.rows {
        let remove = if row < facts.list.removable { REMOVE } else { 0.0 };
        parts.push((Part::Row(row), Rect::new(EDGE, height, full - remove, ROW)));
        if remove > 0.0 {
            let place = Rect::new(EDGE + full - remove, height + (ROW - remove) / 2.0, remove, remove);
            parts.push((Part::Remove(row), place));
        }
        height += ROW;
    }
    if apps > 0 {
        height += if facts.list.rows > 0 { GAP } else { 0.0 };
        for app in 0..apps {
            parts.push((Part::AppVolume(app), Rect::new(EDGE, height, full, VOLUME_ROW)));
            height += VOLUME_ROW;
        }
    }
    if parts.is_empty() {
        parts.push((Part::Hint, Rect::new(EDGE, 0.0, full, ROW)));
        height = ROW;
    }
    let entry = EDGE + HEAD + GAP;
    let top = if page == Page::Timers { entry + CHIP + GAP + FIELD + GAP } else { entry };
    let last = if facts.list.has_more { GAP + MORE + GAP } else { EDGE };
    let others = top + last;
    let visible = height.min(LIST).min((facts.screen.1 - others).max(0.0));

    let mut layout = Layout::sized(width, others + visible, style);
    layout.put(Part::Back, EDGE, EDGE, HEAD, HEAD);
    let right = if facts.list.has_switch { SWITCH.0 + GAP } else { 0.0 };
    let title = EDGE + HEAD + GAP;
    layout.put(Part::ListTitle, title, EDGE, (width - EDGE - right - title).max(0.0), HEAD);
    if facts.list.has_switch {
        let (wide, tall) = SWITCH;
        layout.put(Part::ListSwitch, width - EDGE - wide, EDGE + (HEAD - tall) / 2.0, wide, tall);
    }
    if page == Page::Timers {
        let count = timers::PRESETS.len() as f32;
        let chip = (full - CHIP_GAP * (count - 1.0)) / count;
        for index in 0..timers::PRESETS.len() {
            let x = EDGE + index as f32 * (chip + CHIP_GAP);
            layout.put(Part::Chip(index), x, entry, chip, CHIP);
        }
        layout.put(Part::Field, EDGE, entry + CHIP + GAP, full, FIELD);
    }
    if facts.list.has_more {
        layout.put(Part::More, EDGE, top + visible + GAP, full, MORE);
    }
    let mut list =
        Scroller { area: Rect::new(EDGE, top, full, visible), height, offset: facts.list.offset, parts };
    list.offset = list.offset.clamp(0.0, list.end());
    layout.list = Some(list);
    layout
}

/// One block per item, top to bottom. Two small ones after each other share a row. What does not
/// fit on the screen is left out.
fn quick_settings(style: &NotchStyle, facts: &Facts) -> Option<Layout> {
    let width = PANEL_WIDTH.min(facts.screen.0);
    let full = width - 2.0 * EDGE;
    let mut layout = Layout::sized(width, 0.0, style);
    let mut bottom = EDGE;
    // The row that still has room for a second small block: its number in `parts`, and its height.
    let mut half: Option<(usize, f32)> = None;
    let tools: Vec<Item> = style.expanded.iter().filter(|item| is_tool(*item)).collect();
    let mut tools_done = false;

    for item in style.expanded.iter() {
        let height = match item {
            Item::Clock | Item::Date => HEAD,
            Item::Wifi if facts.has_wifi => TOGGLE,
            Item::Bluetooth if facts.has_bluetooth => TOGGLE,
            Item::NowPlaying if facts.song_width.is_some() => COVER,
            _ if is_tool(item) && !tools_done => TOOL,
            Item::Volume if facts.apps > 0 || facts.has_speakers => {
                (facts.apps.min(MOST_APPS) + usize::from(facts.has_speakers)) as f32 * VOLUME_ROW
            }
            _ => continue,
        };
        let small = match item {
            Item::Clock => Some(Part::Clock),
            Item::Date => Some(Part::Date),
            Item::Wifi => Some(Part::Wifi),
            Item::Bluetooth => Some(Part::Bluetooth),
            _ => None,
        };
        // Only blocks of the same height look right next to each other.
        if let (Some(part), Some((first, beside))) = (small, half)
            && beside == height
        {
            let place = &mut layout.parts[first].1;
            place.width = (full - GAP) / 2.0;
            let (x, y, width) = (place.x + place.width + GAP, place.y, place.width);
            layout.put(part, x, y, width, height);
            half = None;
            continue;
        }
        let y = if layout.parts.is_empty() { bottom } else { bottom + GAP };
        if y + height + EDGE > facts.screen.1 {
            continue;
        }
        half = small.map(|_| (layout.parts.len(), height));
        match (small, item) {
            (Some(part), _) => layout.put(part, EDGE, y, full, height),
            (None, Item::NowPlaying) => song(&mut layout, y, width, facts),
            // All of them share one row, where the first of them is.
            _ if is_tool(item) => {
                tools_done = true;
                let count = tools.len() as f32;
                let wide = (full - GAP * (count - 1.0)) / count;
                for (index, tool) in tools.iter().enumerate() {
                    let x = EDGE + index as f32 * (wide + GAP);
                    layout.put(Part::Tool(*tool), x, y, wide, TOOL);
                }
            }
            _ => {
                let mut y = y;
                if facts.has_speakers {
                    layout.put(Part::Speakers, EDGE, y, full, VOLUME_ROW);
                    y += VOLUME_ROW;
                }
                for app in 0..facts.apps.min(MOST_APPS) {
                    layout.put(Part::AppVolume(app), EDGE, y + app as f32 * VOLUME_ROW, full, VOLUME_ROW);
                }
            }
        }
        bottom = y + height;
    }
    if layout.parts.is_empty() {
        // Everything was taken out, so there is nothing to open.
        return None;
    }
    if add_gear(&mut layout.parts, width, bottom + EDGE, facts) {
        bottom += GEAR + GAP;
    }
    Some(Layout { parts: layout.parts, ..Layout::sized(width, bottom + EDGE, style) })
}

fn is_tool(item: Item) -> bool {
    matches!(item, Item::Timers | Item::Files)
}

/// Goes in the top right corner, next to the clock or the date. If neither is up there, everything
/// else moves down. Returns whether it did.
fn add_gear(parts: &mut Vec<(Part, Rect)>, width: f32, height: f32, facts: &Facts) -> bool {
    let gear = Rect::new(width - EDGE - GEAR, EDGE, GEAR, GEAR);
    let room = gear.x - GAP - EDGE;
    let first = parts.iter().filter(|(_, place)| place.y == EDGE).count();
    let text = matches!(parts[0].0, Part::Clock | Part::Date);
    let down = !text && height + GEAR + GAP <= facts.screen.1;
    if text {
        let each = (room - GAP * (first - 1) as f32) / first as f32;
        for (index, (_, place)) in parts[..first].iter_mut().enumerate() {
            (place.x, place.width) = (EDGE + index as f32 * (each + GAP), each);
        }
        // The date is long, and the clock can do with less than half.
        let clock = parts[..first].iter().position(|(part, _)| *part == Part::Clock);
        if let (Some(clock), 2) = (clock, first) {
            let spare = (each - facts.clock_width).max(0.0);
            parts[clock].1.width -= spare;
            parts[1 - clock].1.width += spare;
            parts[1].1.x += if clock == 0 { -spare } else { spare };
        }
    } else if down {
        parts.iter_mut().for_each(|(_, place)| place.y += GEAR + GAP);
    }
    if text || down {
        parts.push((Part::Settings, gear));
    }
    down
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clocks::{Kind, Ring};
    use crate::notch::Song;
    use crate::notch_style::Items;

    fn facts() -> Facts {
        Facts {
            screen: (1920.0, 1080.0),
            clock_width: 40.0,
            date_width: 90.0,
            song_width: Some(500.0),
            playing: true,
            weather_width: None,
            battery_width: Some(30.0),
            timer_width: None,
            files_width: None,
            has_progress: true,
            popup_width: 150.0,
            has_wifi: true,
            has_bluetooth: true,
            apps: 3,
            has_speakers: true,
            list: ListFacts { rows: 3, removable: 0, has_switch: true, has_more: true, offset: 0.0 },
        }
    }

    fn with(resting: &[Item], expanded: &[Item]) -> NotchStyle {
        NotchStyle {
            resting: Items::new(resting.iter().copied()),
            expanded: Items::new(expanded.iter().copied()),
            ..Default::default()
        }
    }

    fn song_popup() -> Popup {
        Popup::Song(Song { title: "title".into(), artist: "artist".into() })
    }

    fn parts(layout: &Layout) -> Vec<Part> {
        layout.parts.iter().map(|(part, _)| *part).collect()
    }

    /// Nothing may stick out of the notch or lie on top of something else.
    fn check(layout: &Layout) {
        if let Some(list) = &layout.list {
            let (area, rows) = (list.area, list.parts.clone());
            check(&Layout { width: layout.width, height: list.height, parts: rows, ..Default::default() });
            check(&Layout {
                parts: [vec![(Part::Hint, area)], layout.parts.clone()].concat(),
                list: None,
                ..layout.clone()
            });
        }
        for (index, (part, a)) in layout.parts.iter().enumerate() {
            let inside = a.x >= 0.0
                && a.y >= 0.0
                && a.x + a.width <= layout.width + 0.01
                && a.y + a.height <= layout.height + 0.01;
            assert!(inside && a.width >= 0.0, "{part:?} sticks out: {a:?} of {layout:?}");
            for (other, b) in &layout.parts[index + 1..] {
                let apart = a.x + a.width <= b.x + 0.01
                    || b.x + b.width <= a.x + 0.01
                    || a.y + a.height <= b.y + 0.01
                    || b.y + b.height <= a.y + 0.01;
                assert!(apart, "{part:?} lies on {other:?}");
            }
        }
    }

    #[test]
    fn resting_is_just_a_clock_in_the_middle() {
        let quiet = Facts { playing: false, battery_width: None, ..facts() };
        let layout = solve(&View::Clock, &NotchStyle::default(), &quiet);
        let pixels = [layout.width, layout.height, layout.radius].map(|size| (size * layout.zoom).round());
        assert_eq!(pixels, [200.0, 32.0, 14.0]);
        let clock = layout.parts[0].1;
        assert_eq!((clock.width, clock.height), (40.0, 18.0));
        assert!((clock.x * 2.0 + clock.width - layout.width).abs() < 0.01);
    }

    #[test]
    fn open_it_is_as_big_as_the_dock() {
        let dock = crate::settings::Dock::default().icon_size as f32;
        let style = NotchStyle::default();
        let layout = solve(&View::Player, &style, &facts());
        let size = |wanted| {
            layout.parts.iter().find(|(part, _)| *part == wanted).unwrap().1.height * layout.zoom / dock
        };
        assert!((1.0..1.3).contains(&size(Part::PlayPause)), "{}", size(Part::PlayPause));
        assert!((1.3..1.9).contains(&size(Part::Cover)), "{}", size(Part::Cover));
        let bigger = solve(&View::Player, &NotchStyle { scale: 120, ..style }, &facts());
        assert!((bigger.zoom / layout.zoom - 1.2).abs() < 0.001);
        assert_eq!(bigger.parts, layout.parts);
    }

    #[test]
    fn resting_it_never_gets_taller() {
        for scale in [50, 100, 200] {
            let layout = solve(&View::Clock, &NotchStyle { scale, ..Default::default() }, &facts());
            assert!((layout.height * layout.zoom - 32.0).abs() < 0.01);
            assert!(layout.parts.iter().all(|(_, place)| place.height <= layout.height));
        }
    }

    #[test]
    fn more_things_make_it_wider_and_keep_their_order() {
        let style = with(&[Item::Wifi, Item::Clock, Item::NowPlaying], &[]);
        let layout = solve(&View::Clock, &style, &facts());
        assert_eq!(parts(&layout), [Part::Wifi, Part::Clock, Part::Cover, Part::SongTitle]);
        assert!((layout.width - (24.0 + 16.0 + 40.0 + 20.0 + 160.0 + 3.0 * 8.0)).abs() < 0.01);
        check(&layout);
    }

    #[test]
    fn missing_things_take_no_room() {
        let none = Facts {
            song_width: None,
            playing: false,
            battery_width: None,
            has_wifi: false,
            has_bluetooth: false,
            ..facts()
        };
        let layout = solve(&View::Clock, &with(&Item::ALL, &[]), &none);
        assert_eq!(parts(&layout), [Part::Clock, Part::Date, Part::VolumeIcon]);
    }

    #[test]
    fn the_clock_stays_in_the_middle_between_weather_and_music() {
        let style = NotchStyle::default();
        let with_weather = Facts { weather_width: Some(24.0), ..facts() };
        for facts in [with_weather, Facts { playing: false, ..with_weather }, facts()] {
            let layout = solve(&View::Clock, &style, &facts);
            check(&layout);
            let clock = layout.find(Part::Clock).unwrap().place;
            assert!((clock.x * 2.0 + clock.width - layout.width).abs() < 0.01, "{layout:?}");
            let last = layout.parts.last().unwrap();
            assert!((last.1.x + last.1.width + EDGE - layout.width).abs() < 0.01);
            assert_eq!(last.0, if facts.playing { Part::MusicBars } else { Part::BatteryLevel });
        }
        // Each one can be turned off.
        let layout = solve(&View::Clock, &with(&[Item::Clock, Item::Battery], &[]), &with_weather);
        assert_eq!(parts(&layout), [Part::Clock, Part::Battery, Part::BatteryLevel]);
    }

    #[test]
    fn an_empty_notch_keeps_its_size() {
        let layout = solve(&View::Clock, &with(&[], &[]), &facts());
        assert_eq!(((layout.width * layout.zoom).round(), layout.parts.len()), (200.0, 0));
        let opened = solve(&View::Expanded, &with(&[], &[]), &facts());
        assert_eq!(opened, layout);
    }

    #[test]
    fn the_player_is_small_and_complete() {
        let layout = solve(&View::Player, &NotchStyle::default(), &facts());
        assert_eq!((layout.width, layout.height), (340.0, 68.0));
        let expected = [
            Part::Cover,
            Part::SongTitle,
            Part::SongArtist,
            Part::SongProgress,
            Part::Previous,
            Part::PlayPause,
            Part::Next,
            Part::Settings,
        ];
        assert_eq!(parts(&layout), expected);
        check(&layout);
    }

    #[test]
    fn a_player_without_progress_has_no_bar() {
        let unknown = Facts { has_progress: false, ..facts() };
        let layout = solve(&View::Player, &NotchStyle::default(), &unknown);
        assert!(!parts(&layout).contains(&Part::SongProgress));
        assert_eq!(layout.height, 68.0);
        check(&layout);
    }

    #[test]
    fn small_blocks_share_a_row() {
        let layout = solve(&View::Expanded, &with(&[], &[Item::Wifi, Item::Bluetooth]), &facts());
        assert_eq!(layout.height, 100.0);
        assert_eq!(layout.parts[0].1.width, 144.0);
        check(&layout);
        let alone = solve(&View::Expanded, &with(&[], &[Item::Wifi, Item::Volume]), &facts());
        assert_eq!(alone.parts[0].1.width, 296.0);
        check(&alone);
    }

    #[test]
    fn the_symbols_share_one_row_wherever_they_are_in_the_list() {
        let items = [Item::Files, Item::Wifi, Item::Timers];
        let layout = solve(&View::Expanded, &with(&[], &items), &facts());
        let all = [Part::Tool(Item::Files), Part::Tool(Item::Timers), Part::Wifi, Part::Settings];
        assert_eq!(parts(&layout), all);
        assert_eq!(layout.parts[0].1.y, layout.parts[1].1.y);
        check(&layout);
    }

    #[test]
    fn the_settings_are_always_in_the_top_right_corner() {
        let gear = |items: &[Item]| {
            let layout = solve(&View::Expanded, &with(&[], items), &facts());
            check(&layout);
            layout.parts.into_iter().find(|(part, _)| *part == Part::Settings).unwrap().1
        };
        let corner = Rect::new(280.0, 12.0, 28.0, 28.0);
        for items in [&[Item::Clock][..], &[Item::Date, Item::Clock, Item::Volume], &[Item::Volume]] {
            assert_eq!(gear(items), corner);
        }
        assert!(!parts(&solve(&View::Clock, &with(&Item::ALL, &[]), &facts())).contains(&Part::Settings));
    }

    #[test]
    fn finds_what_was_clicked() {
        let layout = solve(&View::Player, &NotchStyle::default(), &facts());
        let next = layout.parts[6].1;
        assert_eq!(layout.at(next.x + 1.0, next.y + 1.0).unwrap().part, Part::Next);
        assert_eq!(layout.at(1.0, 1.0), None);
    }

    #[test]
    fn a_volume_can_be_dragged_to_both_ends() {
        let row = VolumeRow::new(&Rect::new(12.0, 100.0, 296.0, 28.0));
        let places = [row.icon, row.name, row.slider, row.number];
        assert!(places.windows(2).all(|pair| pair[0].x + pair[0].width <= pair[1].x));
        assert!(places.iter().all(|place| place.y >= 100.0 && place.y + place.height <= 128.0));
        assert_eq!(row.number.x + row.number.width, 308.0);
        assert_eq!((row.grab(row.slider.x - 1.0), row.grab(row.icon.x)), (Some(0.0), None));
        assert_eq!(row.level(row.slider.x + row.slider.width / 2.0), 0.5);
        assert_eq!(row.level(9_000.0), 1.0);
    }

    #[test]
    fn a_long_list_scrolls_and_keeps_its_first_and_last_line() {
        let with = |rows, offset| Facts { list: ListFacts { rows, offset, ..facts().list }, ..facts() };
        let solve =
            |rows, offset| solve(&View::List(Page::Wifi), &NotchStyle::default(), &with(rows, offset));
        let (short, long) = (solve(2, 0.0), solve(30, 99_999.0));
        check(&short);
        check(&long);
        assert!(short.height < long.height && solve(31, 0.0).height == long.height);
        assert!(short.list.as_ref().unwrap().thumb().is_none());
        let list = long.list.as_ref().unwrap();
        assert_eq!(list.offset, list.end());
        let thumb = list.thumb().unwrap();
        assert!((thumb.y + thumb.height - list.area.y - list.area.height).abs() < 0.01);
        let hit = long.at(50.0, list.area.y + list.area.height - 1.0).unwrap();
        assert_eq!((hit.part, hit.in_list), (Part::Row(29), true));
        let first = long.find(Part::Row(0)).unwrap().place;
        assert_eq!(list.reveal(&first), 0.0);
        assert_eq!(list.reveal(&long.find(Part::Row(29)).unwrap().place), list.offset);
        // What is scrolled away cannot be clicked.
        assert_eq!(long.at(50.0, long.height - 15.0).unwrap().part, Part::More);
    }

    #[test]
    fn the_arrow_keys_reach_everything_in_a_list() {
        let layout = solve(&View::List(Page::Wifi), &NotchStyle::default(), &facts());
        assert_eq!(layout.step(None, true), Some(Part::Row(0)));
        let mut at = Some(Part::Back);
        let mut seen = vec![Part::Back];
        while let Some(next) = layout.step(at, true).filter(|next| Some(*next) != at) {
            seen.push(next);
            at = Some(next);
        }
        let all = [Part::Back, Part::ListSwitch, Part::Row(0), Part::Row(1), Part::Row(2), Part::More];
        assert_eq!(seen, all);
        assert_eq!(layout.step(Some(Part::Back), false), Some(Part::Back));
        let list = ListFacts { rows: 2, removable: 2, has_switch: false, has_more: false, offset: 0.0 };
        let timers = solve(&View::List(Page::Timers), &NotchStyle::default(), &Facts { list, ..facts() });
        assert_eq!(timers.step(Some(Part::Chip(5)), true), Some(Part::Row(0)));
        assert_eq!(
            (timers.step(Some(Part::Row(0)), true), timers.step(None, false)),
            (Some(Part::Row(1)), Some(Part::Row(1)))
        );
        assert_eq!(solve(&View::Expanded, &NotchStyle::default(), &facts()).step(None, true), None);
    }

    #[test]
    fn hidden_is_nothing() {
        assert_eq!(solve(&View::Hidden, &NotchStyle::default(), &facts()), Layout::default());
    }

    #[test]
    fn corners_are_never_rounder_than_the_notch() {
        let style = NotchStyle { height: 20, corner_radius: 40, ..Default::default() };
        assert_eq!(solve(&View::Clock, &style, &facts()).radius, 20.0);
    }

    /// Every order of every item, in every state, on normal and tiny screens.
    #[test]
    fn nothing_ever_overlaps_or_sticks_out() {
        let popup = song_popup();
        let ring = Ring { kind: Kind::Timer, text: "tea".into(), late: Default::default() };
        for start in 0..Item::ALL.len() {
            for count in 0..=Item::ALL.len() {
                let items: Vec<_> = Item::ALL.into_iter().cycle().skip(start).take(count).collect();
                let reversed: Vec<_> = items.iter().rev().copied().collect();
                for items in [items, reversed] {
                    for (screen, height) in
                        [((3840.0, 2160.0), 64), ((800.0, 600.0), 32), ((240.0, 200.0), 20)]
                    {
                        let style = NotchStyle { height, ..with(&items, &items) };
                        let list = ListFacts { rows: 9, removable: 8, has_more: false, ..facts().list };
                        let (timer_width, files_width) = (Some(40.0), Some(8.0));
                        let facts = Facts { screen, apps: 40, list, timer_width, files_width, ..facts() };
                        let volume = Popup::Alert(Alert::Volume { level: 0.5, muted: false });
                        let views = [
                            View::Clock,
                            View::Popup(&popup),
                            View::Popup(&volume),
                            View::Ring(&ring),
                            View::Player,
                            View::Expanded,
                            View::List(Page::Sound),
                            View::List(Page::Timers),
                            View::List(Page::Files),
                        ];
                        for view in views {
                            let layout = solve(&view, &style, &facts);
                            check(&layout);
                            let fits = |size: f32, room: f32| size * layout.zoom <= room + 0.01;
                            assert!(fits(layout.width, screen.0) && fits(layout.height, screen.1));
                        }
                    }
                }
            }
        }
    }
}
