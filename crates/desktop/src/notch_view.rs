//! What the notch looks like.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use cd_core::notch::{Popup, View};
use cd_core::notch_layout::{Facts, Layout, Part, Rect, VolumeRow};
use cd_win::media::Playing;
use cd_win::radios::{Radios, Switch};
use cd_win::volume::{App, AppVolume};
use windows::UI::Composition::{CompositionDrawingSurface, ContainerVisual, SpriteVisual};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, Interface, Result};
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

/// Everything the notch can show.
#[derive(Default)]
pub struct Data {
    pub clock: String,
    pub date: String,
    pub playing: Option<Playing>,
    pub cover: Option<Arc<Picture>>,
    pub radios: Radios,
    pub volumes: Vec<AppVolume>,
}

impl Data {
    /// Returns whether the text changed.
    pub fn read_clock(&mut self) -> bool {
        let (clock, date) = (clock::time(), clock::date());
        let changed = (&self.clock, &self.date) != (&clock, &date);
        (self.clock, self.date) = (clock, date);
        changed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Hidden,
    Resting,
    Popup,
    Player,
    Expanded,
}

/// What is on the glass for one kind of view.
struct Content {
    root: ContainerVisual,
    surface: CompositionDrawingSurface,
    size: (u32, u32),
    /// Behind the button under the mouse.
    glow: Option<(Rect, SpriteVisual)>,
    bar: Option<SpriteVisual>,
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
    icons: RefCell<HashMap<PathBuf, Option<Rc<Picture>>>>,
}

impl NotchView {
    pub fn new(window: HWND) -> Result<Self> {
        let studio = studio::get()?;
        let glass = Glass::new(studio.clone(), window, true)?;
        glass.rim()?;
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
            clock_width: width(&data.clock, Style::Strong),
            date_width: width(&data.date, Style::Normal),
            song_width: data.playing.as_ref().map(|playing| width(&playing.song.title.0, Style::Normal)),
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
            has_wifi: data.radios.wifi.is_some(),
            has_bluetooth: data.radios.bluetooth.is_some(),
            apps: data.volumes.len(),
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
        };
        if self.scale != scale {
            self.scale = scale;
            self.icons.borrow_mut().clear();
        }
        // An even width has a middle that is a whole pixel, so text stays sharp while it moves.
        let width = ((layout.width * scale).round() as i32 + 1) & !1;
        let height = (layout.height * scale).round() as i32;
        if kind == Kind::Hidden {
            self.forget();
        } else {
            self.draw(kind, view, layout, data, (width as u32, height as u32))?;
        }
        let shape = (width, height, layout.radius * scale);
        if shape != self.shape {
            self.shape = shape;
            // Coming back after a game, it is simply there again.
            let time = if self.kind == Kind::Hidden { Duration::ZERO } else { self.time(FLOW) };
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
            return self
                .studio
                .paint(&content.surface, self.scale, |pen| self.paint(pen, view, layout, data));
        }
        let studio = &self.studio;
        let surface = studio.surface(size.0, size.1)?;
        studio.paint(&surface, self.scale, |pen| self.paint(pen, view, layout, data))?;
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
                studio.fade(&old.root.cast()?, 0.0, Duration::ZERO, self.time(Duration::from_millis(90)))?;
                self.old.push(old.root);
            } else {
                self.glass.inside.Children()?.Remove(&old.root)?;
            }
        }
        if fade {
            root.SetOpacity(0.0)?;
            let (wait, time) = (Duration::from_millis(70), Duration::from_millis(180));
            studio.fade(&root.cast()?, 1.0, self.time(wait), self.time(time))?;
        }
        self.content = Some(Content { root, surface, size, glow: None, bar: None });
        Ok(())
    }

    /// Nothing moves if animations are switched off in Windows.
    fn time(&self, time: Duration) -> Duration {
        let mut on = BOOL::from(true);
        let place = Some((&raw mut on).cast());
        let flags = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, place, flags) };
        if on.as_bool() { time } else { Duration::ZERO }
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

    /// Lights up the button under the mouse.
    pub fn glow(&mut self, place: Option<(Rect, f32)>) -> Result<()> {
        let Some(content) = &self.content else { return Ok(()) };
        if content.glow.as_ref().map(|(rect, _)| *rect) == place.map(|(rect, _)| rect) {
            return Ok(());
        }
        let children = content.root.Children()?;
        let glow = match place {
            Some((rect, radius)) => Some((rect, self.block(&rect, rect.width, radius, 30)?)),
            None => None,
        };
        if let Some((_, new)) = &glow {
            children.InsertAtBottom(new)?;
        }
        if let Some(content) = &mut self.content
            && let Some((_, old)) = std::mem::replace(&mut content.glow, glow)
        {
            children.Remove(&old)?;
        }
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

    fn paint(&self, pen: &Pen<'_>, view: &View<'_>, layout: &Layout, data: &Data) -> Result<()> {
        let open = *view == View::Expanded;
        let playing = data.playing.as_ref();
        let (previous, next) =
            playing.map_or((false, false), |playing| (playing.can_go_previous, playing.can_go_next));
        for (part, place) in &layout.parts {
            // While resting everything is in the middle. In the quick settings it lines up with
            // the edges.
            let side = match open {
                false => Side::Middle,
                true if place.x > layout.width / 2.0 => Side::Right,
                true => Side::Left,
            };
            match part {
                Part::Clock => pen.text(&data.clock, Style::Strong, side, place, light(0.96))?,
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
                Part::Previous => button(pen, PREVIOUS, 14, previous, place)?,
                Part::Next => button(pen, NEXT, 14, next, place)?,
                Part::PlayPause => {
                    let icon = if playing.is_some_and(|playing| playing.playing) { PAUSE } else { PLAY };
                    button(pen, icon, 17, true, place)?;
                }
                Part::Wifi => {
                    let network = data.radios.network.as_ref().map(|name| name.0.as_str());
                    radio(pen, open, (WIFI, "Wi-Fi"), data.radios.wifi, network, place)?;
                }
                Part::Bluetooth => {
                    radio(pen, open, (BLUETOOTH, "Bluetooth"), data.radios.bluetooth, None, place)?;
                }
                Part::VolumeIcon => pen.text(SPEAKER, Style::Icon(14), Side::Middle, place, light(0.9))?,
                Part::AppVolume(index) => {
                    if let Some(app) = data.volumes.get(*index) {
                        self.volume(pen, app, &VolumeRow::new(place))?;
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
        let size = (18.0 * self.scale).round() as i32;
        let find = || apps::icon(&path.to_string_lossy(), size).map(Rc::new);
        self.icons.borrow_mut().entry(path.clone()).or_insert_with(find).clone()
    }

    fn volume(&self, pen: &Pen<'_>, app: &AppVolume, row: &VolumeRow) -> Result<()> {
        let strength = if app.muted { 0.4 } else { 1.0 };
        match self.icon(&app.app) {
            Some(icon) => pen.picture(&icon, &row.icon, 0.0, strength)?,
            None => pen.text(SPEAKER, Style::Icon(15), Side::Middle, &row.icon, light(0.9 * strength))?,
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
    let badge = Rect::new(place.x + 6.0, place.y + 6.0, place.height - 12.0, place.height - 12.0);
    pen.fill(&badge, badge.height / 2.0, light(if on { 0.95 } else { 0.14 }));
    pen.text(icon, Style::Icon(14), Side::Middle, &badge, if on { DARK } else { light(0.75) })?;
    let about = match state {
        Some(Switch::On) => network.unwrap_or("On"),
        Some(Switch::Off) => "Off",
        _ => "Not available",
    };
    let x = badge.x + badge.width + 8.0;
    let line = |y: f32| Rect::new(x, place.y + y, (place.x + place.width - 8.0 - x).max(0.0), 16.0);
    pen.text(name, Style::Strong, Side::Left, &line(4.0), light(0.96))?;
    pen.text(about, Style::Small, Side::Left, &line(20.0), light(0.68))
}
