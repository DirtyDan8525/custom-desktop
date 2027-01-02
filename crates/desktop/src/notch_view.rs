//! What the notch looks like.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use cd_core::lists::{self, Icon, List, Page, Row, Speaker};
use cd_core::live::batteries::Battery;
use cd_core::notch::{Popup, View};
use cd_core::notch_layout::{Facts, Layout, ListFacts, Part, Rect, Scroller, Tile, VolumeRow};
use cd_win::bluetooth::Devices;
use cd_win::media::Playing;
use cd_win::radios::{Radios, Switch};
use cd_win::volume::{App, AppVolume};
use cd_win::wifi::Around;
use windows::UI::Composition::{CompositionDrawingSurface, ContainerVisual, SpriteVisual, Visual};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::core::{Interface, Result};
use windows_numerics::{Vector2, Vector3};

use crate::apps::{self, Picture};
use crate::clock;
use crate::glass::Glass;
use crate::pen::{DARK, Pen, Side, Style, gray, light};
use crate::studio::{self, Studio, white};

/// How long the notch takes to change its shape.
pub const FLOW: Duration = Duration::from_millis(340);
/// The text here is small, so the glass is a little darker than the dock's.
const DARKER: f32 = 0.35;

const WIFI: &str = "\u{E701}";
const BLUETOOTH: &str = "\u{E702}";
const SPEAKER: &str = "\u{E767}";
const SPEAKER_OFF: &str = "\u{E74F}";
const PREVIOUS: &str = "\u{E892}";
const NEXT: &str = "\u{E893}";
const PLAY: &str = "\u{E768}";
const PAUSE: &str = "\u{E769}";
const NOTE: &str = "\u{EC4F}";
const SPEECH: &str = "\u{E8BD}";
const GEAR: &str = "\u{E713}";
const CABLE: &str = "\u{E839}";
const LOCK: &str = "\u{E72E}";
const EMOJI_OF_WEATHER: [(&str, &str); 11] = [
    ("clear-day", "\u{2600}\u{FE0F}"),
    ("clear-night", "\u{1F319}"),
    ("partly-cloudy-day", "\u{26C5}"),
    ("partly-cloudy-night", "\u{2601}\u{FE0F}"),
    ("cloudy", "\u{2601}\u{FE0F}"),
    ("fog", "\u{1F32B}\u{FE0F}"),
    ("drizzle", "\u{1F326}\u{FE0F}"),
    ("rain", "\u{1F327}\u{FE0F}"),
    ("snow", "\u{1F328}\u{FE0F}"),
    ("sleet", "\u{1F328}\u{FE0F}"),
    ("thunder", "\u{26C8}\u{FE0F}"),
];
const ARROW: &str = "\u{E76C}";
const BACK: &str = "\u{E76B}";
/// More than this would not fit into a picture.
const MOST_ROWS: usize = 40;
const SCROLL: Duration = Duration::from_millis(160);

/// Everything the notch can show.
#[derive(Default)]
pub struct Data {
    pub clock: String,
    pub date: String,
    pub playing: Option<Playing>,
    pub cover: Option<Arc<Picture>>,
    pub radios: Radios,
    pub volumes: Vec<AppVolume>,
    /// The name of an icon from docs/widgets.md, and the temperature as text.
    pub weather: Option<(&'static str, String)>,
    /// Of the PC itself.
    pub battery: Option<Battery>,
    pub speakers: Vec<Speaker>,
    /// Only kept up to date while their lists are open.
    pub bluetooth: Devices,
    pub wifi: Around,
    /// How far down the open list is.
    pub offset: f32,
}

impl Data {
    /// Returns whether the text changed.
    pub fn read_clock(&mut self) -> bool {
        let (clock, date) = (clock::time(), clock::date());
        let changed = (&self.clock, &self.date) != (&clock, &date);
        (self.clock, self.date) = (clock, date);
        changed
    }

    pub fn list(&self, page: Page) -> List {
        let on = |switch| match switch {
            Some(Switch::On) => Some(true),
            Some(Switch::Off) => Some(false),
            _ => None,
        };
        let mut list = match page {
            Page::Bluetooth => lists::bluetooth(
                on(self.radios.bluetooth),
                self.bluetooth.all.as_deref(),
                self.bluetooth.attempt.as_ref(),
            ),
            Page::Wifi => lists::wifi(
                on(self.radios.wifi),
                &self.wifi.networks,
                self.radios.network.as_ref(),
                self.wifi.attempt.as_ref(),
            ),
            Page::Sound => lists::sound(&self.speakers, self.volumes.len()),
        };
        list.rows.truncate(MOST_ROWS);
        list
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Hidden,
    Resting,
    Popup,
    Player,
    Expanded,
    List(Page),
}

/// Found pictures of programs, and their size. `None` if a program has none.
type Icons = HashMap<(PathBuf, i32), Option<Rc<Picture>>>;

struct Glow {
    place: Rect,
    in_list: bool,
    block: SpriteVisual,
}

/// What is on the glass for one kind of view.
struct Content {
    root: ContainerVisual,
    surface: CompositionDrawingSurface,
    size: (u32, u32),
    /// Behind the button under the mouse.
    glow: Option<Glow>,
    bar: Option<SpriteVisual>,
    list: Option<Moving>,
    /// The bars that move with the music, and where.
    bars: Option<(Rect, ContainerVisual)>,
}

/// The part of a list that scrolls.
struct Moving {
    window: ContainerVisual,
    inside: ContainerVisual,
    surface: CompositionDrawingSurface,
    /// Of what is visible and of all of it, in real pixels.
    sizes: (u32, u32),
    thumb: Option<Visual>,
}

pub struct NotchView {
    glass: Glass,
    studio: Rc<Studio>,
    kind: Kind,
    shape: (i32, i32, f32),
    scale: f32,
    content: Option<Content>,
    /// Still fading away.
    old: Vec<ContainerVisual>,
    /// App icons for the volume list.
    icons: RefCell<Icons>,
}

impl NotchView {
    pub fn new(window: HWND) -> Result<Self> {
        let studio = studio::get()?;
        let glass = Glass::new(studio.clone(), window, true)?;
        glass.rim(&[(0.0, 14), (0.55, 26), (1.0, 84)])?;
        glass.color(DARKER)?;
        Ok(Self {
            glass,
            studio,
            kind: Kind::Hidden,
            shape: (0, 0, 0.0),
            scale: 1.0,
            content: None,
            old: Vec::new(),
            icons: RefCell::default(),
        })
    }

    pub fn color(&self) {
        if let Err(error) = self.glass.color(DARKER) {
            log::error!("could not color the notch: {error}");
        }
    }

    pub fn set_up_glass_again(&self) {
        self.glass.set_up_again();
        self.color();
    }

    /// Measures everything the layout depends on.
    pub fn facts(&self, data: &Data, view: &View<'_>, screen: (f32, f32)) -> Facts {
        let width = |text: &str, style| self.studio.fonts.width(text, style);
        Facts {
            screen,
            clock_width: width(&data.clock, Style::Clock),
            date_width: width(&data.date, Style::Normal),
            song_width: data.playing.as_ref().map(|playing| width(&playing.song.title.0, Style::Normal)),
            playing: data.playing.as_ref().is_some_and(|playing| playing.playing),
            weather_width: data.weather.as_ref().map(|(_, degrees)| width(degrees, Style::Normal)),
            battery_width: data.battery.as_ref().map(|battery| width(&percent(battery), Style::Normal)),
            has_progress: data.playing.as_ref().is_some_and(|playing| playing.progress.is_some()),
            popup_width: match view {
                View::Popup(Popup::Song(song)) => {
                    width(&song.title.0, Style::Strong).max(width(&song.artist.0, Style::Small))
                }
                View::Popup(Popup::Message { message, .. }) => {
                    width(&message.chat.0, Style::Strong).max(width(&message.text.0, Style::Small))
                }
                _ => 0.0,
            },
            has_wifi: data.radios.wifi.is_some() || data.radios.cable,
            has_bluetooth: data.radios.bluetooth.is_some(),
            apps: data.volumes.len().min(MOST_ROWS),
            has_speakers: !data.speakers.is_empty(),
            list: match view {
                View::List(page) => {
                    let list = data.list(*page);
                    ListFacts {
                        rows: list.rows.len(),
                        has_switch: list.switch.is_some(),
                        offset: data.offset,
                    }
                }
                _ => ListFacts::default(),
            },
        }
    }

    /// Moves all of it up or down, to slide in from behind the edge of the screen.
    pub fn slide(&self, from: Option<f32>, to: f32) {
        if let Err(error) = self.glass.slide(from, to, FLOW) {
            log::error!("could not move the notch: {error}");
        }
    }

    /// Draws the view, and lets the glass flow into its shape. Returns its size in real pixels.
    pub fn show(&mut self, view: &View<'_>, layout: &Layout, data: &Data, scale: f32) -> Result<(i32, i32)> {
        let kind = match view {
            View::Hidden => Kind::Hidden,
            View::Clock => Kind::Resting,
            View::Popup(_) => Kind::Popup,
            View::Player => Kind::Player,
            View::Expanded => Kind::Expanded,
            View::List(page) => Kind::List(*page),
        };
        let scale = scale * layout.zoom;
        self.scale = scale;
        // An even width has a middle that is a whole pixel, so text stays sharp while it moves.
        let width = ((layout.width * scale).round() as i32 + 1) & !1;
        let height = (layout.height * scale).round() as i32;
        if kind == Kind::Hidden {
            self.forget();
        } else {
            self.draw(kind, view, layout, data, (width as u32, height as u32))?;
            self.draw_list(view, layout, data)?;
            self.show_bars(layout.find(Part::MusicBars).map(|hit| hit.place))?;
        }
        let shape = (width, height, layout.radius * scale);
        if shape != self.shape {
            self.shape = shape;
            // Coming back after a game, it is simply there again.
            let time = if self.kind == Kind::Hidden { Duration::ZERO } else { FLOW };
            self.glass.flow(width as f32, height as f32, shape.2, time)?;
        }
        self.kind = kind;
        Ok((width, height))
    }

    fn draw(
        &mut self,
        kind: Kind,
        view: &View<'_>,
        layout: &Layout,
        data: &Data,
        size: (u32, u32),
    ) -> Result<()> {
        let same = self.content.as_ref().filter(|content| self.kind == kind && content.size == size);
        if let Some(content) = same {
            return self.studio.paint(&content.surface, self.scale, |pen| {
                self.paint(pen, view, layout, &layout.parts, data)
            });
        }
        let studio = &self.studio;
        let surface = studio.surface(size.0, size.1)?;
        studio.paint(&surface, self.scale, |pen| self.paint(pen, view, layout, &layout.parts, data))?;
        let (width, height) = (size.0 as f32, size.1 as f32);
        let root = studio.compositor.CreateContainerVisual()?;
        root.SetSize(Vector2 { x: width, y: height })?;
        root.SetAnchorPoint(Vector2 { x: 0.5, y: 0.0 })?;
        root.SetRelativeOffsetAdjustment(Vector3 { x: 0.5, y: 0.0, z: 0.0 })?;
        let picture = studio.compositor.CreateSpriteVisual()?;
        picture.SetSize(Vector2 { x: width, y: height })?;
        picture.SetBrush(&studio.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        root.Children()?.InsertAtTop(&picture)?;
        self.glass.inside.Children()?.InsertAtTop(&root)?;

        let fade = self.kind != kind;
        if let Some(old) = self.content.take() {
            if fade {
                studio.fade(&old.root.cast()?, 0.0, Duration::ZERO, Duration::from_millis(90))?;
                self.old.push(old.root);
            } else {
                self.glass.inside.Children()?.Remove(&old.root)?;
            }
        }
        if fade {
            root.SetOpacity(0.0)?;
            let (wait, time) = (Duration::from_millis(70), Duration::from_millis(180));
            studio.fade(&root.cast()?, 1.0, wait, time)?;
        }
        // A list comes from the right, where its arrow is, and goes back there.
        let from = match (self.kind, kind) {
            (Kind::Expanded, Kind::List(_)) => Some(1.0),
            (Kind::List(_), Kind::Expanded) => Some(-1.0),
            _ => None,
        };
        if let Some(side) = from {
            let far = (side * 28.0 * self.scale).round();
            studio.slide(&root.cast()?, "Offset.X", Some(far), 0.0, FLOW)?;
        }
        self.content = Some(Content { root, surface, size, glow: None, bar: None, list: None, bars: None });
        Ok(())
    }

    fn draw_list(&mut self, view: &View<'_>, layout: &Layout, data: &Data) -> Result<()> {
        let Some(list) = &layout.list else { return Ok(()) };
        let Some(content) = &self.content else { return Ok(()) };
        let pixels = |size: f32| (size * self.scale).round();
        let sizes = (pixels(list.area.height) as u32, (pixels(list.height) as u32).max(1));
        let paint = |surface: &CompositionDrawingSurface| {
            self.studio.paint(surface, self.scale, |pen| self.paint(pen, view, layout, &list.parts, data))
        };
        if let Some(known) = content.list.as_ref().filter(|known| known.sizes == sizes) {
            paint(&known.surface)?;
            return self.scroll(list);
        }
        let width = content.size.0;
        let studio = &self.studio;
        let surface = studio.surface(width, sizes.1)?;
        paint(&surface)?;
        let window = studio.compositor.CreateContainerVisual()?;
        window.SetOffset(Vector3 { x: 0.0, y: pixels(list.area.y), z: 0.0 })?;
        window.SetSize(Vector2 { x: width as f32, y: sizes.0 as f32 })?;
        window.SetClip(&studio.compositor.CreateInsetClip()?)?;
        let inside = studio.compositor.CreateContainerVisual()?;
        inside.SetSize(Vector2 { x: width as f32, y: sizes.1 as f32 })?;
        inside.SetOffset(Vector3 { x: 0.0, y: -pixels(list.offset), z: 0.0 })?;
        let picture = studio.compositor.CreateSpriteVisual()?;
        picture.SetSize(Vector2 { x: width as f32, y: sizes.1 as f32 })?;
        picture.SetBrush(&studio.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        inside.Children()?.InsertAtTop(&picture)?;
        window.Children()?.InsertAtTop(&inside)?;
        let children = content.root.Children()?;
        children.InsertAtTop(&window)?;
        let thumb = match list.thumb() {
            Some(place) => {
                let thumb: Visual = self.block(&place, place.width, place.width / 2.0, 90)?.cast()?;
                children.InsertAtTop(&thumb)?;
                Some(thumb)
            }
            None => None,
        };
        let new = Moving { window, inside, surface, sizes, thumb };
        if let Some(content) = &mut self.content
            && let Some(old) = content.list.replace(new)
        {
            children.Remove(&old.window)?;
            if let Some(thumb) = old.thumb {
                children.Remove(&thumb)?;
            }
            // It may have been lighting up something in there.
            content.glow = content.glow.take().filter(|glow| !glow.in_list);
        }
        Ok(())
    }

    /// They only look like the music: Windows moves them by itself, which costs us nothing. They
    /// are gone as soon as nothing plays or something else is open.
    fn show_bars(&mut self, place: Option<Rect>) -> Result<()> {
        const BARS: usize = 4;
        let Some(content) = &mut self.content else { return Ok(()) };
        if content.bars.as_ref().map(|(known, _)| *known) == place {
            return Ok(());
        }
        if let Some((_, old)) = content.bars.take() {
            content.root.Children()?.Remove(&old)?;
        }
        let Some(place) = place else { return Ok(()) };
        let pixels = |size: f32| (size * self.scale).round();
        let all = self.studio.compositor.CreateContainerVisual()?;
        let (width, height) = (pixels(2.0).max(2.0), pixels(place.height - 2.0));
        let step = (pixels(place.width) - width) / (BARS - 1) as f32;
        all.SetOffset(Vector3 { x: pixels(place.x), y: pixels(place.y + 1.0), z: 0.0 })?;
        for index in 0..BARS {
            let bar: Visual = self.studio.shape(width, height, width / 2.0, white(235))?.cast()?;
            bar.SetOffset(Vector3 { x: (index as f32 * step).round(), y: 0.0, z: 0.0 })?;
            bar.SetCenterPoint(Vector3 { x: 0.0, y: height / 2.0, z: 0.0 })?;
            self.studio.dance(&bar, index)?;
            all.Children()?.InsertAtTop(&bar)?;
        }
        content.root.Children()?.InsertAtTop(&all)?;
        content.bars = Some((place, all));
        Ok(())
    }

    /// Glides to where the list is now.
    pub fn scroll(&self, list: &Scroller) -> Result<()> {
        let Some(moving) = self.content.as_ref().and_then(|content| content.list.as_ref()) else {
            return Ok(());
        };
        let pixels = |size: f32| (size * self.scale).round();
        self.studio.slide(&moving.inside.cast()?, "Offset.Y", None, -pixels(list.offset), SCROLL)?;
        if let (Some(thumb), Some(place)) = (&moving.thumb, list.thumb()) {
            self.studio.slide(thumb, "Offset.Y", None, pixels(place.y), SCROLL)?;
        }
        Ok(())
    }

    /// Call when nothing moves any more.
    pub fn settled(&mut self) {
        if let Ok(children) = self.glass.inside.Children() {
            for old in self.old.drain(..) {
                let _ = children.Remove(&old);
            }
        }
    }

    fn forget(&mut self) {
        self.settled();
        if let (Some(content), Ok(children)) = (self.content.take(), self.glass.inside.Children()) {
            let _ = children.Remove(&content.root);
        }
    }

    fn block(&self, place: &Rect, width: f32, radius: f32, strength: u8) -> Result<SpriteVisual> {
        let scale = self.scale;
        let (x, y) = ((place.x * scale).round(), (place.y * scale).round());
        let height = (place.height * scale).round();
        self.studio.block(x, y, (width * scale).round(), height, radius * scale, white(strength))
    }

    /// Lights up the button under the mouse: where it is, how round, and whether it scrolls.
    pub fn glow(&mut self, place: Option<(Rect, f32, bool)>) -> Result<()> {
        let Some(content) = &mut self.content else { return Ok(()) };
        let same = |glow: &Glow| place.is_some_and(|new| (new.0, new.2) == (glow.place, glow.in_list));
        if content.glow.as_ref().map_or(place.is_none(), same) {
            return Ok(());
        }
        if let Some(old) = content.glow.take() {
            old.block.Parent()?.Children()?.Remove(&old.block)?;
        }
        let Some((place, radius, in_list)) = place else { return Ok(()) };
        let block = self.block(&place, place.width, radius, 30)?;
        let Some(content) = &mut self.content else { return Ok(()) };
        let parent = match &content.list {
            Some(list) if in_list => &list.inside,
            _ => &content.root,
        };
        parent.Children()?.InsertAtBottom(&block)?;
        content.glow = Some(Glow { place, in_list, block });
        Ok(())
    }

    /// Fills the progress bar up to here, from 0 to 1.
    pub fn progress(&mut self, place: &Rect, fraction: f32) -> Result<()> {
        // At least a dot, so the round ends look right.
        let width = (place.width * fraction).max(place.height);
        let bar = self.block(place, width, place.height / 2.0, 235)?;
        let Some(content) = &mut self.content else { return Ok(()) };
        let children = content.root.Children()?;
        children.InsertAtTop(&bar)?;
        if let Some(old) = content.bar.replace(bar) {
            children.Remove(&old)?;
        }
        Ok(())
    }

    fn paint(
        &self,
        pen: &Pen<'_>,
        view: &View<'_>,
        layout: &Layout,
        parts: &[(Part, Rect)],
        data: &Data,
    ) -> Result<()> {
        let open = *view == View::Expanded;
        let list = match view {
            View::List(page) => Some(data.list(*page)),
            _ => None,
        };
        let playing = data.playing.as_ref();
        let (previous, next) =
            playing.map_or((false, false), |playing| (playing.can_go_previous, playing.can_go_next));
        for (part, place) in parts {
            // While resting everything is in the middle. In the quick settings it lines up with
            // the edges.
            let side = match open {
                false => Side::Middle,
                true if place.x > layout.width / 2.0 => Side::Right,
                true => Side::Left,
            };
            match part {
                Part::Clock => pen.text(&data.clock, Style::Clock, side, place, light(0.96))?,
                Part::Date => pen.text(&data.date, Style::Normal, side, place, light(0.78))?,
                Part::Cover => cover(pen, data.cover.as_deref(), place)?,
                Part::SongTitle | Part::SongArtist => {
                    let song = match view {
                        View::Popup(Popup::Song(song)) => Some(song),
                        _ => playing.map(|playing| &playing.song),
                    };
                    let Some(song) = song else { continue };
                    if *part == Part::SongArtist {
                        pen.text(&song.artist.0, Style::Small, Side::Left, place, light(0.7))?;
                    } else {
                        let style = if *view == View::Clock { Style::Normal } else { Style::Strong };
                        pen.text(&song.title.0, style, Side::Left, place, light(0.96))?;
                    }
                }
                Part::SongProgress => pen.fill(place, place.height / 2.0, light(0.2)),
                Part::Previous => button(pen, PREVIOUS, 17, previous, place)?,
                Part::Next => button(pen, NEXT, 17, next, place)?,
                Part::PlayPause => {
                    let icon = if playing.is_some_and(|playing| playing.playing) { PAUSE } else { PLAY };
                    button(pen, icon, 21, true, place)?;
                }
                Part::Wifi => {
                    let network = data.radios.network.as_ref().map(|name| name.0.as_str());
                    let cable = data.radios.cable;
                    if data.radios.wifi.is_none() {
                        let about = Some("Connected");
                        radio(pen, open, (CABLE, "Cable"), Some(Switch::On), about, place)?;
                    } else {
                        let about = network.or(cable.then_some("Using the cable"));
                        radio(pen, open, (WIFI, "Wi-Fi"), data.radios.wifi, about, place)?;
                    }
                }
                Part::Bluetooth => {
                    radio(pen, open, (BLUETOOTH, "Bluetooth"), data.radios.bluetooth, None, place)?;
                }
                Part::VolumeIcon => pen.text(SPEAKER, Style::Icon(14), Side::Middle, place, light(0.9))?,
                Part::Settings => pen.text(GEAR, Style::Icon(17), Side::Middle, place, light(0.72))?,
                Part::AppVolume(index) => {
                    if let Some(app) = data.volumes.get(*index) {
                        self.volume(pen, app, &VolumeRow::new(place))?;
                    }
                }
                Part::Weather => {
                    let icon = data.weather.as_ref().map(|(icon, _)| *icon);
                    let known = EMOJI_OF_WEATHER.iter().find(|(name, _)| Some(*name) == icon);
                    let icon = known.map_or("", |(_, emoji)| *emoji);
                    pen.text(icon, Style::Emoji(13), Side::Middle, place, light(1.0))?;
                }
                Part::Temperature => {
                    let degrees = data.weather.as_ref().map_or("", |(_, degrees)| degrees.as_str());
                    pen.text(degrees, Style::Normal, side, place, light(0.9))?;
                }
                // Drawn by `show_bars`.
                Part::MusicBars => {}
                Part::Battery => {
                    if let Some(battery) = &data.battery {
                        pen.text(&battery_icon(battery), Style::Icon(18), Side::Middle, place, light(0.9))?;
                    }
                }
                Part::BatteryLevel => {
                    if let Some(battery) = &data.battery {
                        pen.text(&percent(battery), Style::Normal, side, place, light(0.9))?;
                    }
                }
                Part::Speakers => {
                    let Some(speaker) =
                        data.speakers.iter().find(|speaker| speaker.chosen).or(data.speakers.first())
                    else {
                        continue;
                    };
                    let row = VolumeRow::new(place);
                    let icon = icon_of(speaker.kind);
                    pen.text(icon, Style::Icon(17), Side::Middle, &row.icon, light(0.9))?;
                    let name = Rect { width: row.number.x - row.name.x, ..row.name };
                    pen.text(speaker.names().0, Style::Strong, Side::Left, &name, light(0.96))?;
                    pen.text(ARROW, Style::Icon(10), Side::Middle, &arrow(place), light(0.6))?;
                }
                Part::Back => pen.text(BACK, Style::Icon(13), Side::Middle, place, light(0.9))?,
                Part::ListTitle => {
                    let title = list.as_ref().map_or("", |list| list.title);
                    pen.text(title, Style::Strong, Side::Left, place, light(0.96))?;
                }
                Part::ListSwitch => {
                    toggle(pen, list.as_ref().is_some_and(|list| list.switch == Some(true)), place);
                }
                Part::More => {
                    let text = list.as_ref().map_or("", |list| list.more);
                    let inner = Rect { x: place.x + 8.0, width: place.width - 16.0, ..*place };
                    pen.text(text, Style::Normal, Side::Left, &inner, light(0.78))?;
                }
                Part::Hint => {
                    let text = list.as_ref().and_then(|list| list.hint).unwrap_or_default();
                    pen.text(text, Style::Normal, Side::Middle, place, light(0.7))?;
                }
                Part::Row(index) => {
                    if let Some(row) = list.as_ref().and_then(|list| list.rows.get(*index)) {
                        list_row(pen, row, place)?;
                    }
                }
                Part::PopupIcon => {
                    pen.fill(place, 8.0, light(0.12));
                    pen.text(SPEECH, Style::Icon(16), Side::Middle, place, light(0.9))?;
                }
                Part::PopupTitle | Part::PopupText => {
                    let View::Popup(Popup::Message { message, .. }) = view else { continue };
                    if *part == Part::PopupTitle {
                        pen.text(&message.chat.0, Style::Strong, Side::Left, place, light(0.96))?;
                    } else {
                        pen.text(&message.text.0, Style::Small, Side::Left, place, light(0.7))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn icon(&self, app: &App) -> Option<Rc<Picture>> {
        let App::Program(path) = app else { return None };
        let size = (22.0 * self.scale).round() as i32;
        let find = || apps::icon(&path.to_string_lossy(), size).map(Rc::new);
        self.icons.borrow_mut().entry((path.clone(), size)).or_insert_with(find).clone()
    }

    fn volume(&self, pen: &Pen<'_>, app: &AppVolume, row: &VolumeRow) -> Result<()> {
        let strength = if app.muted { 0.4 } else { 1.0 };
        match self.icon(&app.app) {
            Some(icon) => pen.picture(&icon, &row.icon, 0.0, strength)?,
            None => pen.text(SPEAKER, Style::Icon(18), Side::Middle, &row.icon, light(0.9 * strength))?,
        }
        let name = app.app.name().unwrap_or_else(|| "System sounds".into());
        let mut letters = name.chars();
        let name: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
        pen.text(&name, Style::Normal, Side::Left, &row.name, light(0.92 * strength))?;

        const KNOB: f32 = 10.0;
        let bar = &row.slider;
        let filled = bar.width * app.level;
        pen.fill(bar, bar.height / 2.0, light(0.2));
        pen.fill(&Rect { width: filled, ..*bar }, bar.height / 2.0, light(0.92 * strength));
        let x = bar.x + (filled - KNOB / 2.0).clamp(0.0, (bar.width - KNOB).max(0.0));
        let knob = Rect::new(x, bar.y + (bar.height - KNOB) / 2.0, KNOB, KNOB);
        // Solid, or the bar would shine through.
        pen.fill(&knob, KNOB / 2.0, if app.muted { gray(0.55) } else { light(1.0) });

        if app.muted {
            return pen.text(SPEAKER_OFF, Style::Icon(14), Side::Right, &row.number, light(0.7));
        }
        let number = (app.level * 100.0).round().to_string();
        pen.text(&number, Style::Small, Side::Right, &row.number, light(0.7))
    }
}

fn cover(pen: &Pen<'_>, picture: Option<&Picture>, place: &Rect) -> Result<()> {
    let radius = (place.width / 6.0).clamp(4.0, 8.0);
    if let Some(picture) = picture {
        return pen.picture(picture, place, radius, 1.0);
    }
    pen.fill(place, radius, light(0.12));
    pen.text(NOTE, Style::Icon((place.width * 0.42) as u8), Side::Middle, place, light(0.75))
}

fn button(pen: &Pen<'_>, icon: &str, size: u8, works: bool, place: &Rect) -> Result<()> {
    pen.text(icon, Style::Icon(size), Side::Middle, place, light(if works { 0.96 } else { 0.3 }))
}

/// An icon while resting, and a button with a name in the quick settings.
fn radio(
    pen: &Pen<'_>,
    open: bool,
    (icon, name): (&str, &str),
    state: Option<Switch>,
    network: Option<&str>,
    place: &Rect,
) -> Result<()> {
    let on = state == Some(Switch::On);
    if !open {
        return pen.text(icon, Style::Icon(14), Side::Middle, place, light(if on { 0.9 } else { 0.35 }));
    }
    pen.fill(place, 10.0, light(0.09));
    let Tile { switch, open } = Tile::new(place);
    badge(pen, icon, on, &switch)?;
    let about = match state {
        Some(Switch::On) => network.unwrap_or("On"),
        Some(Switch::Off) => "Off",
        _ => "Not available",
    };
    let end = arrow(place);
    two_lines(pen, name, about, &Rect { width: (end.x - open.x).max(0.0), ..open })?;
    pen.text(ARROW, Style::Icon(10), Side::Middle, &end, light(0.6))
}

/// An icon in a circle, which is white for what is on.
fn badge(pen: &Pen<'_>, icon: &str, on: bool, place: &Rect) -> Result<()> {
    let (circle, color) = circle(pen, on, place);
    pen.text(icon, Style::Icon(15), Side::Middle, &circle, color)
}

/// Returns where the icon goes and its color.
fn circle(pen: &Pen<'_>, on: bool, place: &Rect) -> (Rect, D2D1_COLOR_F) {
    let circle = Rect::new(place.x + 6.0, place.y + 6.0, place.height - 12.0, place.height - 12.0);
    pen.fill(&circle, circle.height / 2.0, light(if on { 0.95 } else { 0.14 }));
    (circle, if on { DARK } else { light(0.85) })
}

fn percent(battery: &Battery) -> String {
    format!("{}%", battery.percent)
}

/// Windows has one symbol for every ten percent, and the same again with a little bolt.
fn battery_icon(battery: &Battery) -> String {
    let tens = (u32::from(battery.percent.min(100)) + 5) / 10;
    let symbol = match (tens, battery.charging) {
        (10, false) => 0xE83F,
        (_, false) => 0xE850 + tens,
        (10, true) => 0xEA93,
        (9, true) => 0xE83E,
        (_, true) => 0xE85A + tens,
    };
    char::from_u32(symbol).unwrap_or_default().into()
}

/// A name and what there is to say about it. Without the second line, the name is in the middle.
fn two_lines(pen: &Pen<'_>, name: &str, about: &str, place: &Rect) -> Result<()> {
    let line = |y: f32| Rect::new(place.x + 2.0, place.y + y, (place.width - 4.0).max(0.0), 16.0);
    if about.is_empty() {
        return pen.text(name, Style::Strong, Side::Left, &line((place.height - 16.0) / 2.0), light(0.96));
    }
    pen.text(name, Style::Strong, Side::Left, &line(4.0), light(0.96))?;
    pen.text(about, Style::Small, Side::Left, &line(20.0), light(0.68))
}

/// Where the little arrow goes on something that opens a list.
fn arrow(place: &Rect) -> Rect {
    Rect { x: place.x + place.width - 20.0, width: 14.0, ..*place }
}

fn toggle(pen: &Pen<'_>, on: bool, place: &Rect) {
    pen.fill(place, place.height / 2.0, light(if on { 0.95 } else { 0.22 }));
    let size = place.height - 6.0;
    let x = if on { place.x + place.width - size - 3.0 } else { place.x + 3.0 };
    pen.fill(&Rect::new(x, place.y + 3.0, size, size), size / 2.0, if on { DARK } else { light(0.95) });
}

fn icon_of(kind: &str) -> &'static str {
    match kind {
        "headphones" => "\u{E7F6}",
        "speaker" => "\u{E7F5}",
        "screen" => "\u{E7F4}",
        "mouse" => "\u{E962}",
        "keyboard" => "\u{E765}",
        "controller" => "\u{E7FC}",
        "phone" => "\u{E8EA}",
        "laptop" => "\u{E7F8}",
        _ => BLUETOOTH,
    }
}

fn list_row(pen: &Pen<'_>, row: &Row, place: &Rect) -> Result<()> {
    let Tile { switch, open } = Tile::new(place);
    match row.icon {
        Icon::Wifi(bars) => {
            let strong = match bars {
                0 | 1 => "\u{E872}",
                2 => "\u{E873}",
                _ => WIFI,
            };
            // The bars that are missing stay visible, but dim.
            let (circle, color) = circle(pen, row.on, &switch);
            let dim = D2D1_COLOR_F { a: 0.3, ..color };
            pen.text(WIFI, Style::Icon(15), Side::Middle, &circle, dim)?;
            pen.text(strong, Style::Icon(15), Side::Middle, &circle, color)?;
        }
        Icon::Kind(kind) => badge(pen, icon_of(kind), row.on, &switch)?,
        Icon::Add => badge(pen, "\u{E710}", false, &switch)?,
        Icon::Info => badge(pen, "\u{E946}", false, &switch)?,
    }
    let mut end = place.x + place.width - 8.0;
    if row.locked {
        end -= 14.0;
        let lock = Rect { x: end, width: 14.0, ..*place };
        pen.text(LOCK, Style::Icon(11), Side::Middle, &lock, light(0.6))?;
    }
    if let Some(percent) = row.percent {
        end -= 36.0;
        let number = Rect { x: end, width: 36.0, ..*place };
        pen.text(&format!("{percent}%"), Style::Small, Side::Right, &number, light(0.78))?;
    }
    two_lines(pen, &row.title.0, &row.note.0, &Rect { width: (end - open.x).max(0.0), ..open })
}
