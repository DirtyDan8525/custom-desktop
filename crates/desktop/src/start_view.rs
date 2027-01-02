//! What the open Start menu looks like, and the button for it in the dock. It lies on the glass of
//! the dock, so both are one piece. Moving and fading happens inside Windows.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use cd_core::dock::Layout;
use cd_core::notch_layout::Rect;
use cd_core::start::field::Field;
use cd_core::start::panel::{Item, Panel, Section, View};
use cd_core::start::place::{Frame, Rect as Place};
use cd_core::start::search::Kind;
use windows::UI::Color;
use windows::UI::Composition::{CompositionDrawingSurface, ContainerVisual, SpriteVisual, Visual};
use windows::core::{Interface, Result};
use windows_numerics::{Vector2, Vector3};

use crate::apps::Picture;
use crate::glass;
use crate::pen::{Fonts, Pen, Side, Style, light};
use crate::studio::{Studio, white};

const QUICK: Duration = Duration::from_millis(110);
const APPEAR: Duration = Duration::from_millis(150);
const LEAVE: Duration = Duration::from_millis(90);
const RISE: Duration = Duration::from_millis(360);
const AT_ONCE: Duration = Duration::ZERO;

const MAGNIFIER: &str = "\u{E721}";
const POWER: &str = "\u{E7E8}";
const HINT: &str = "Search apps and settings";

// Sizes at 100% scale.
/// Where the typed text starts in the search field, and what stays free at its end.
const TEXT_LEFT: f32 = 46.0;
const TEXT_END: f32 = 54.0;
const CARET: f32 = 22.0;
/// Below the icon in a tile, for the name.
const NAME: f32 = 30.0;
const ROW_ICON: f32 = 26.0;
const ROW_LEFT: f32 = 10.0;
/// More than any screen is high, and less than what a graphics card refuses.
const TALLEST: i32 = 16_000;

/// The button that opens the menu, as the first thing in the dock.
pub struct Button {
    root: ContainerVisual,
    glow: Visual,
    mark: Visual,
    studio: Rc<Studio>,
}

impl Button {
    pub fn new(studio: Rc<Studio>, layout: &Layout) -> Result<Self> {
        let (cell, icon, edge) = (layout.cell as f32, layout.icon as f32, layout.edge as f32);
        let root = studio.compositor.CreateContainerVisual()?;
        root.SetSize(Vector2 { x: cell, y: layout.height() as f32 })?;
        root.SetOffset(Vector3 { x: edge, y: 0.0, z: 0.0 })?;
        let round = (layout.radius as f32 - edge).max(4.0);
        let glow: Visual = studio.shape(cell, cell, round, white(34))?.cast()?;
        glow.SetOffset(Vector3 { x: 0.0, y: edge, z: 0.0 })?;
        glow.SetOpacity(0.0)?;

        // Twice as many pixels, like the icons next to it.
        let surface = studio.surface(layout.icon as u32 * 2, layout.icon as u32 * 2)?;
        studio.paint(&surface, icon * 2.0 / 32.0, |pen| {
            draw_mark(pen);
            Ok(())
        })?;
        let sprite = studio.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&studio.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        sprite.SetSize(Vector2 { x: icon, y: icon })?;
        let inset = (cell - icon) / 2.0;
        sprite.SetOffset(Vector3 { x: inset, y: edge + inset, z: 0.0 })?;
        sprite.SetCenterPoint(Vector3 { x: icon / 2.0, y: icon / 2.0, z: 0.0 })?;
        root.Children()?.InsertAtTop(&glow)?;
        root.Children()?.InsertAtTop(&sprite)?;
        Ok(Self { root, glow, mark: sprite.cast()?, studio })
    }

    pub fn visual(&self) -> &ContainerVisual {
        &self.root
    }

    /// The same sizes as the icons of the dock.
    pub fn size(&self, size: f32) {
        let _ = self.studio.scale(&self.mark, None, size, Duration::from_millis(180));
    }

    /// While the menu is open.
    pub fn light_up(&self, on: bool) {
        let _ = self.studio.fade(&self.glow, if on { 1.0 } else { 0.0 }, AT_ONCE, APPEAR);
    }
}

/// A screen with a notch at its top and a dock at its bottom, in a square of 32 by 32.
fn draw_mark(pen: &Pen<'_>) {
    pen.fill(&Rect::new(2.0, 2.0, 28.0, 28.0), 7.5, light(0.2));
    pen.fill(&Rect::new(11.0, 2.0, 10.0, 2.5), 0.0, light(0.96));
    pen.fill(&Rect::new(11.0, 2.0, 10.0, 5.0), 2.5, light(0.96));
    pen.fill(&Rect::new(7.0, 20.0, 18.0, 5.5), 2.75, light(0.96));
}

/// App icons at exactly the size they are shown in, by what they open.
#[derive(Default)]
pub struct Icons {
    /// `None` inside for an app without one.
    known: HashMap<(String, i32), Option<CompositionDrawingSurface>>,
    asked: Vec<(String, i32)>,
    /// Which graphics device they were drawn with.
    generation: u32,
}

impl Icons {
    /// Call before using any, in case the graphics driver restarted.
    pub fn check(&mut self, studio: &Studio) {
        if self.generation != studio.generation() {
            self.generation = studio.generation();
            self.known.clear();
            self.asked.clear();
        }
    }

    /// The ones that still have to be read, each of them once.
    pub fn missing<'a>(&mut self, targets: impl Iterator<Item = &'a str>, size: i32) -> Vec<(String, i32)> {
        let mut missing = Vec::new();
        for target in targets {
            let key = (target.to_owned(), size);
            if !self.known.contains_key(&key) && !self.asked.contains(&key) {
                self.asked.push(key.clone());
                missing.push(key);
            }
        }
        missing
    }

    pub fn add(&mut self, studio: &Studio, key: (String, i32), picture: Option<&Picture>) {
        self.asked.retain(|asked| *asked != key);
        let surface = picture.and_then(|picture| studio.picture(picture).ok());
        self.known.insert(key, surface);
    }

    /// Icons of search results add up over time.
    pub fn tidy(&mut self, size: i32) {
        const MANY: usize = 150;
        if self.known.len() > MANY {
            self.known.retain(|key, _| key.1 == size);
        }
        if self.known.len() > MANY {
            self.known.clear();
        }
    }
}

fn row_icon(scale: f32) -> i32 {
    (ROW_ICON * scale).round() as i32
}

pub struct StartView {
    root: ContainerVisual,
    parent: ContainerVisual,
    frame: Frame,
    scale: f32,
    search: CompositionDrawingSurface,
    caret: SpriteVisual,
    power_glow: Visual,
    sheet: ContainerVisual,
    list: ContainerVisual,
    /// Behind the chosen app, and its size.
    choice: Option<(Visual, Place)>,
    /// Icons that are still being read.
    waiting: Vec<((String, i32), SpriteVisual)>,
    bar: Option<(Visual, i32)>,
    typed: Option<Field>,
    studio: Rc<Studio>,
}

impl Drop for StartView {
    fn drop(&mut self) {
        let _ = self.parent.Children().and_then(|children| children.Remove(&self.root));
    }
}

impl StartView {
    /// Goes below everything else on this glass.
    pub fn new(studio: Rc<Studio>, parent: &ContainerVisual, frame: Frame, scale: f32) -> Result<Self> {
        let compositor = &studio.compositor;
        let whole = Vector2 { x: 1.0, y: 1.0 };
        let px = |value: f32| (value * scale).round();
        let (width, height) = (frame.open.width as f32, frame.open.height as f32);

        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(whole)?;
        root.SetOpacity(0.0)?;
        // The names are small, so the glass gets a little darker below them, and a lot when the
        // windows behind it can be read.
        let dark = if glass::is_blurred() { 72 } else { 165 };
        let shade = compositor.CreateSpriteVisual()?;
        shade.SetRelativeSizeAdjustment(whole)?;
        shade.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: dark, R: 0, G: 0, B: 0 })?)?;
        root.Children()?.InsertAtTop(&shade)?;

        // The search field rides on the upper edge of the glass.
        let head = compositor.CreateContainerVisual()?;
        head.SetSize(Vector2 { x: width, y: frame.view.y as f32 })?;
        head.SetAnchorPoint(Vector2 { x: 0.5, y: 0.0 })?;
        head.SetRelativeOffsetAdjustment(Vector3 { x: 0.5, y: 0.0, z: 0.0 })?;
        root.Children()?.InsertAtTop(&head)?;
        let side = frame.search.height as f32;
        let power_glow: Visual = studio.shape(side, side, px(12.0), white(30))?.cast()?;
        power_glow.SetOffset(corner(&power_place(&frame)))?;
        power_glow.SetOpacity(0.0)?;
        let search = studio.surface(frame.search.width as u32, frame.search.height as u32)?;
        let field = sprite(&studio, &search, &frame.search)?;
        let caret_height = px(CARET);
        let caret = studio.block(0.0, 0.0, px(1.5).max(1.0), caret_height, 0.0, white(235))?;
        for visual in [&power_glow, &field.cast()?, &caret.cast()?] {
            head.Children()?.InsertAtTop(visual)?;
        }

        // Everything else has its place above the dock, and the glass uncovers it.
        let sheet = compositor.CreateContainerVisual()?;
        sheet.SetSize(Vector2 { x: width, y: height })?;
        sheet.SetAnchorPoint(Vector2 { x: 0.5, y: 1.0 })?;
        sheet.SetRelativeOffsetAdjustment(Vector3 { x: 0.5, y: 1.0, z: 0.0 })?;
        root.Children()?.InsertAtTop(&sheet)?;
        let (left, line) = (px(20.0), frame.dock.y as f32 - 1.0);
        let line = studio.block(left, line, width - left * 2.0, 1.0, 0.0, white(26))?;
        let view = compositor.CreateContainerVisual()?;
        view.SetOffset(corner(&frame.view))?;
        view.SetSize(Vector2 { x: frame.view.width as f32, y: frame.view.height as f32 })?;
        view.SetClip(&compositor.CreateInsetClip()?)?;
        let list = compositor.CreateContainerVisual()?;
        list.SetRelativeSizeAdjustment(whole)?;
        view.Children()?.InsertAtTop(&list)?;
        sheet.Children()?.InsertAtTop(&line)?;
        sheet.Children()?.InsertAtTop(&view)?;
        parent.Children()?.InsertAtBottom(&root)?;
        Ok(Self {
            root,
            parent: parent.clone(),
            frame,
            scale,
            search,
            caret,
            power_glow,
            sheet,
            list,
            choice: None,
            waiting: Vec::new(),
            bar: None,
            typed: None,
            studio,
        })
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn appear(&self, at_once: bool) -> Result<()> {
        if at_once {
            return self.root.SetOpacity(1.0);
        }
        self.studio.fade(&self.root.cast()?, 1.0, AT_ONCE, APPEAR)?;
        self.studio.slide(&self.sheet.cast()?, "Offset.Y", Some((18.0 * self.scale).round()), 0.0, RISE)
    }

    pub fn leave(&self) {
        let _ = self.root.cast().and_then(|root| self.studio.fade(&root, 0.0, AT_ONCE, LEAVE));
    }

    fn px(&self, value: f32) -> f32 {
        (value * self.scale).round()
    }

    /// How wide the typed text may be.
    fn room(&self) -> f32 {
        self.frame.search.width as f32 / self.scale - TEXT_LEFT - TEXT_END
    }

    /// Draws the typed text again if it changed.
    pub fn draw_text(&mut self, field: &Field) -> Result<()> {
        if self.typed.as_ref() == Some(field) {
            return Ok(());
        }
        let (fonts, text, room) = (&self.studio.fonts, field.text(), self.room());
        let start = first_shown(fonts, text, field.cursor(), room);
        let along = |at: usize| wide(fonts, &text[start..at.max(start)]).min(room);
        let (width, height) =
            (self.frame.search.width as f32 / self.scale, self.frame.search.height as f32 / self.scale);
        self.studio.paint(&self.search, self.scale, |pen| {
            pen.fill(&Rect::new(0.0, 0.0, width, height), 12.0, light(0.09));
            pen.text(
                MAGNIFIER,
                Style::Icon(17),
                Side::Middle,
                &Rect::new(4.0, 0.0, 40.0, height),
                light(0.75),
            )?;
            let power = Rect::new(width - height, 0.0, height, height);
            pen.text(POWER, Style::Icon(16), Side::Middle, &power, light(0.75))?;
            let place = Rect::new(TEXT_LEFT, 0.0, room, height);
            if text.is_empty() {
                return pen.text(HINT, Style::Search, Side::Left, &place, light(0.5));
            }
            let selection = field.selection();
            if !selection.is_empty() {
                let (from, to) = (along(selection.start), along(selection.end));
                let place = Rect::new(TEXT_LEFT + from, (height - 26.0) / 2.0, to - from, 26.0);
                pen.fill(&place, 4.0, light(0.26));
            }
            pen.text(&text[start..], Style::Search, Side::Left, &place, light(1.0))
        })?;
        let x = self.frame.search.x as f32 + self.px(TEXT_LEFT + along(field.cursor()));
        let y = self.frame.search.y as f32 + (self.frame.search.height as f32 - self.px(CARET)) / 2.0;
        self.caret.SetOffset(Vector3 { x, y: y.round(), z: 0.0 })?;
        self.typed = Some(field.clone());
        Ok(())
    }

    pub fn show_caret(&self, on: bool) {
        let _ = self.caret.SetOpacity(if on { 1.0 } else { 0.0 });
    }

    /// The letter closest to this place in the menu, in bytes.
    pub fn letter_at(&self, field: &Field, x: i32) -> usize {
        let (fonts, text) = (&self.studio.fonts, field.text());
        let start = first_shown(fonts, text, field.cursor(), self.room());
        let x = (x - self.frame.search.x) as f32 / self.scale - TEXT_LEFT;
        let places = text[start..].char_indices().map(|(at, _)| start + at).chain([text.len()]);
        let away = |at: usize| (wide(fonts, &text[start..at]) - x).abs();
        places.min_by(|a, b| away(*a).total_cmp(&away(*b))).unwrap_or(0)
    }

    pub fn power(&self) -> Place {
        power_place(&self.frame)
    }

    pub fn light_power(&self, on: bool) {
        let _ = self.studio.fade(&self.power_glow, if on { 1.0 } else { 0.0 }, AT_ONCE, QUICK);
    }

    /// Draws other apps or results. Returns the icons that somebody has to read.
    pub fn draw_list(&mut self, panel: &Panel, icons: &mut Icons) -> Result<Vec<(String, i32)>> {
        let children = self.list.Children()?;
        children.RemoveAll()?;
        self.choice = None;
        self.waiting.clear();
        let (view, scale) = (self.frame.view, self.scale);
        if view.width <= 0 || view.height <= 0 {
            return Ok(Vec::new());
        }
        let kind = panel.view();
        let height = panel.height().clamp(view.height, TALLEST.max(view.height));
        let words = self.studio.surface(view.width as u32, height as u32)?;
        // Measured from the top of the list, whatever is scrolled.
        let in_list = |place: Place| place.moved(-view.x, panel.scroll() - view.y);
        let unit = |place: Place| {
            let [x, y, width, height] =
                [place.x, place.y, place.width, place.height].map(|value| value as f32 / scale);
            Rect::new(x, y, width, height)
        };
        self.studio.paint(&words, scale, |pen| match kind {
            View::Home => draw_home(pen, panel, |place| unit(in_list(place))),
            View::Results => draw_results(pen, panel, |place| unit(in_list(place))),
            View::Welcome => draw_message(
                pen,
                &unit(Place { x: 0, y: 0, ..view }),
                "Just start typing",
                "The apps you open will gather here",
            ),
            View::NoResults => draw_message(
                pen,
                &unit(Place { x: 0, y: 0, ..view }),
                "Nothing found",
                "No app or setting has that name",
            ),
        })?;
        children.InsertAtTop(&sprite(&self.studio, &words, &Place::new(0, 0, view.width, height))?)?;

        let home = kind == View::Home;
        let size = if home { self.frame.icon } else { row_icon(scale) };
        for (index, item) in panel.items().iter().enumerate() {
            let place = in_list(panel.item_rect(index));
            let (x, y) = if home {
                (place.x + (place.width - size) / 2, place.bottom() - self.px(NAME) as i32 - size)
            } else {
                (place.x + self.px(ROW_LEFT) as i32, place.y + (place.height - size) / 2)
            };
            let icon = self.studio.compositor.CreateSpriteVisual()?;
            icon.SetOffset(Vector3 { x: x as f32, y: y as f32, z: 0.0 })?;
            icon.SetSize(Vector2 { x: size as f32, y: size as f32 })?;
            children.InsertAtTop(&icon)?;
            self.waiting.push(((item.target.clone(), size), icon));
        }
        self.show_icons(icons, true)?;
        let targets = panel.items().iter().map(|item| item.target.as_str());
        Ok(icons.missing(targets, size))
    }

    /// Puts in the icons that were read meanwhile.
    pub fn show_icons(&mut self, icons: &Icons, at_once: bool) -> Result<()> {
        let studio = &self.studio;
        for (key, icon) in self.waiting.extract_if(.., |waiting| icons.known.contains_key(&waiting.0)) {
            match icons.known.get(&key).cloned().flatten() {
                Some(surface) => {
                    icon.SetBrush(&studio.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
                }
                None => {
                    let size = key.1 as f32;
                    icon.SetBrush(&studio.compositor.CreateColorBrushWithColor(white(60))?)?;
                    studio.round(&icon.cast()?, size, size, size / 4.0)?;
                }
            }
            if !at_once {
                icon.SetOpacity(0.0)?;
                studio.fade(&icon.cast()?, 1.0, AT_ONCE, QUICK)?;
            }
        }
        Ok(())
    }

    /// Moves the highlight, the list and the scroll bar to where they belong.
    pub fn show_choice(&mut self, panel: &Panel, at_once: bool) -> Result<()> {
        let time = if at_once { AT_ONCE } else { QUICK };
        let studio = self.studio.clone();
        studio.slide(&self.list.cast()?, "Offset.Y", None, -panel.scroll() as f32, time)?;
        self.show_bar(panel, time)?;

        let chosen = panel.chosen().filter(|index| *index < panel.items().len());
        let Some(index) = chosen else {
            if let Some((old, _)) = self.choice.take() {
                // Stays in the list, invisible, until that is drawn again.
                studio.fade(&old, 0.0, AT_ONCE, time)?;
            }
            return Ok(());
        };
        let view = self.frame.view;
        let mut place = panel.item_rect(index).moved(-view.x, panel.scroll() - view.y);
        if panel.view() == View::Home {
            let inset = self.px(3.0) as i32;
            place = Place { x: place.x + inset, width: place.width - inset * 2, ..place };
        }
        if let Some((visual, old)) = &mut self.choice
            && (old.width, old.height) == (place.width, place.height)
        {
            studio.slide(visual, "Offset.X", None, place.x as f32, time)?;
            studio.slide(visual, "Offset.Y", None, place.y as f32, time)?;
            *old = place;
            return Ok(());
        }
        let (width, height) = (place.width as f32, place.height as f32);
        let visual: Visual = studio.shape(width, height, self.px(11.0), white(36))?.cast()?;
        visual.SetOffset(corner(&place))?;
        if !at_once {
            visual.SetOpacity(0.0)?;
            studio.fade(&visual, 1.0, AT_ONCE, time)?;
        }
        self.list.Children()?.InsertAtBottom(&visual)?;
        self.choice = Some((visual, place));
        Ok(())
    }

    fn show_bar(&mut self, panel: &Panel, time: Duration) -> Result<()> {
        let bar = panel.scroll_bar();
        let children = self.sheet.Children()?;
        if let Some((old, length)) = &self.bar
            && bar.map(|(_, length)| length) != Some(*length)
        {
            children.Remove(old)?;
            self.bar = None;
        }
        let (Some((top, length)), view) = (bar, self.frame.view) else { return Ok(()) };
        let y = (view.y + top) as f32;
        if let Some((visual, _)) = &self.bar {
            return self.studio.slide(visual, "Offset.Y", None, y, time);
        }
        let width = self.px(3.0);
        let visual: Visual = self.studio.shape(width, length as f32, width / 2.0, white(80))?.cast()?;
        visual.SetOffset(Vector3 { x: view.right() as f32 + self.px(4.0), y, z: 0.0 })?;
        children.InsertAtTop(&visual)?;
        self.bar = Some((visual, length));
        Ok(())
    }
}

/// A square at the end of the search field.
fn power_place(frame: &Frame) -> Place {
    let side = frame.search.height;
    Place::new(frame.search.right() - side, frame.search.y, side, side)
}

fn corner(place: &Place) -> Vector3 {
    Vector3 { x: place.x as f32, y: place.y as f32, z: 0.0 }
}

fn sprite(studio: &Studio, surface: &CompositionDrawingSurface, place: &Place) -> Result<SpriteVisual> {
    let sprite = studio.compositor.CreateSpriteVisual()?;
    sprite.SetBrush(&studio.compositor.CreateSurfaceBrushWithSurface(surface)?)?;
    sprite.SetOffset(corner(place))?;
    sprite.SetSize(Vector2 { x: place.width as f32, y: place.height as f32 })?;
    Ok(sprite)
}

/// `Fonts` leaves room for one more pixel.
fn wide(fonts: &Fonts, text: &str) -> f32 {
    if text.is_empty() { 0.0 } else { fonts.width(text, Style::Search) - 1.0 }
}

/// Where a text that is too long starts, so that the cursor can be seen.
fn first_shown(fonts: &Fonts, text: &str, cursor: usize, room: f32) -> usize {
    let fits = |at: &usize| wide(fonts, &text[*at..cursor]) <= room;
    text[..cursor].char_indices().map(|(at, _)| at).find(fits).unwrap_or(cursor)
}

fn draw_home(pen: &Pen<'_>, panel: &Panel, unit: impl Fn(Place) -> Rect) -> Result<()> {
    for (section, place) in panel.titles() {
        let name = match section {
            Section::Pinned => "Pinned",
            Section::Recent => "Recent",
            Section::MostUsed => "Most used",
        };
        let Rect { x, y, width, height } = unit(place);
        let place = Rect::new(x + 10.0, y + 3.0, width - 20.0, height - 3.0);
        pen.text(name, Style::Normal, Side::Left, &place, light(0.62))?;
    }
    for (index, item) in panel.items().iter().enumerate() {
        let Rect { x, y, width, height } = unit(panel.item_rect(index));
        let place = Rect::new(x + 7.0, y + height - NAME + 2.0, width - 14.0, NAME - 6.0);
        pen.text(&item.name, Style::Normal, Side::Middle, &place, light(0.95))?;
    }
    Ok(())
}

fn draw_results(pen: &Pen<'_>, panel: &Panel, unit: impl Fn(Place) -> Rect) -> Result<()> {
    let left = ROW_LEFT + ROW_ICON + 12.0;
    for (index, Item { name, kind, .. }) in panel.items().iter().enumerate() {
        let Rect { x, y, width, height } = unit(panel.item_rect(index));
        let what = if *kind == Kind::Setting { "Settings" } else { "App" };
        pen.text(
            name,
            Style::Normal,
            Side::Left,
            &Rect::new(x + left, y, width - left - 90.0, height),
            light(1.0),
        )?;
        let end = Rect::new(x + width - 84.0, y, 70.0, height);
        pen.text(what, Style::Normal, Side::Right, &end, light(0.5))?;
    }
    Ok(())
}

fn draw_message(pen: &Pen<'_>, view: &Rect, title: &str, more: &str) -> Result<()> {
    let middle = view.y + view.height / 2.0;
    let line = |y: f32, height: f32| Rect::new(view.x, middle + y, view.width, height);
    pen.text(title, Style::Found, Side::Middle, &line(-22.0, 20.0), light(0.9))?;
    pen.text(more, Style::Normal, Side::Middle, &line(0.0, 20.0), light(0.6))
}
