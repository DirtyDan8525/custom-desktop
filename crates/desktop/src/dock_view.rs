//! What the dock looks like. Everything stays where it is when the dock changes, and only moves,
//! appears or fades. The animations run inside Windows, so they cost us nothing.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use cd_core::dock::{Item, Layout, same_as_before};
use windows::UI::Composition::{CompositionDrawingSurface, ContainerVisual, SpriteVisual, Visual};
use windows::Win32::Foundation::HWND;
use windows::core::{Interface, Result};
use windows_numerics::{Vector2, Vector3};

use crate::apps;
use crate::glass::Glass;
use crate::start_view::Button;
use crate::studio::{self, Studio, white};

const HOVER: f32 = 1.14;
const PRESSED: f32 = 0.9;
/// The size that icons come from and go to.
const SMALL: f32 = 0.5;

/// How long the dock takes to change its shape or to slide away.
pub const FLOW: Duration = Duration::from_millis(320);
const QUICK: Duration = Duration::from_millis(180);
const AT_ONCE: Duration = Duration::ZERO;

/// Everything about one icon.
struct Cell {
    key: String,
    /// What the picture was made from.
    launch: String,
    root: ContainerVisual,
    icon: SpriteVisual,
    /// Below the icon while the app is running.
    dot: Visual,
    running: bool,
}

/// Exactly twice as many pixels as the icon at rest. That is sharp at rest, because always four
/// pixels become one, and there are enough of them for an icon that grows.
fn picture_size(layout: &Layout) -> i32 {
    layout.icon * 2
}

pub struct DockView {
    pictures: HashMap<(String, i32), CompositionDrawingSurface>,
    cells: Vec<Cell>,
    /// Fading away.
    leaving: Vec<ContainerVisual>,
    /// Behind the active app, and below it.
    highlight: Option<(Visual, Visual)>,
    active: Option<usize>,
    divider: Option<Visual>,
    /// The icon size and everything that depends on it.
    sizes: (i32, i32, i32, i32),
    /// Of the dock itself.
    shape: (i32, i32),
    /// Of the glass, which is bigger while the Start menu is open.
    outline: (i32, i32),
    grown: Option<(i32, i32)>,
    start: Option<Button>,
    /// Everything in the dock lies on this. It stays at the bottom when the glass grows.
    shelf: ContainerVisual,
    /// Which graphics device the icons were drawn with.
    generation: u32,
    glass: Glass,
    studio: Rc<Studio>,
}

impl DockView {
    pub fn new(window: HWND) -> Result<Self> {
        let studio = studio::get()?;
        let glass = Glass::new(studio.clone(), window, false)?;
        // As if lit from above, and following the round corners.
        glass.rim(&[(0.0, 92), (0.35, 34), (1.0, 20)])?;
        let shelf = studio.compositor.CreateContainerVisual()?;
        shelf.SetAnchorPoint(Vector2 { x: 0.5, y: 1.0 })?;
        shelf.SetRelativeOffsetAdjustment(Vector3 { x: 0.5, y: 1.0, z: 0.0 })?;
        glass.inside.Children()?.InsertAtTop(&shelf)?;
        Ok(Self {
            pictures: HashMap::new(),
            cells: Vec::new(),
            leaving: Vec::new(),
            highlight: None,
            active: None,
            divider: None,
            sizes: (0, 0, 0, 0),
            shape: (0, 0),
            outline: (0, 0),
            grown: None,
            start: None,
            shelf,
            generation: studio.generation(),
            glass,
            studio,
        })
    }

    /// Nothing has a place yet, so nothing can glide there.
    fn start_over(&mut self, layout: &Layout) -> Result<()> {
        let studio = &self.studio;
        self.pictures.clear();
        self.cells.clear();
        self.leaving.clear();
        self.active = None;
        self.shape = (0, 0);
        self.start = None;
        let children = self.shelf.Children()?;
        children.RemoveAll()?;

        let (cell, edge, height) = (layout.cell as f32, layout.edge as f32, layout.height() as f32);
        let round = (layout.radius as f32 - edge).max(4.0);
        let behind: Visual = studio.shape(cell, cell, round, white(34))?.cast()?;
        let dot = dot_size(layout);
        let wide = dot * 4.0;
        let below: Visual = studio.shape(wide, dot, dot / 2.0, white(240))?.cast()?;
        below.SetOffset(Vector3 { x: 0.0, y: height - edge + ((edge - dot) / 2.0).floor(), z: 0.0 })?;
        behind.SetOffset(Vector3 { x: 0.0, y: edge, z: 0.0 })?;
        let tall = (layout.icon as f32 * 0.4).round() * 2.0;
        let line: Visual = studio.block(0.0, (height - tall) / 2.0, 1.0, tall, 0.0, white(60))?.cast()?;
        for visual in [&behind, &line, &below] {
            visual.SetOpacity(0.0)?;
            children.InsertAtTop(visual)?;
        }
        self.highlight = Some((behind, below));
        self.divider = Some(line);
        if layout.has_start() {
            let button = Button::new(studio.clone(), layout)?;
            button.light_up(self.grown.is_some());
            children.InsertAtTop(button.visual())?;
            self.start = Some(button);
        }
        Ok(())
    }

    pub fn draw(&mut self, items: &[Item], layout: &Layout) -> Result<()> {
        let sizes = (layout.icon, layout.cell, layout.edge, layout.radius);
        if self.sizes != sizes
            || self.start.is_some() != layout.has_start()
            || self.generation != self.studio.generation()
        {
            self.sizes = sizes;
            self.generation = self.studio.generation();
            self.start_over(layout)?;
        }
        let first = self.cells.is_empty();
        let flow = if first { AT_ONCE } else { FLOW };
        self.load_pictures(items, layout)?;
        self.glass.color(0.0)?;
        self.glass.stand(layout.gap as f32)?;
        let shape = (layout.width(), layout.height());
        if self.shape != shape {
            self.shape = shape;
            let size = Vector2 { x: shape.0 as f32, y: shape.1 as f32 };
            self.studio.glide(&self.shelf.cast()?, "Size", size, flow)?;
            // Also for new corners.
            self.outline = (0, 0);
        }
        self.flow(flow)?;

        let keys: Vec<&str> = self.cells.iter().map(|cell| cell.key.as_str()).collect();
        let before = same_as_before(&keys, items.iter().map(Item::key));
        let mut old: Vec<Option<Cell>> = self.cells.drain(..).map(Some).collect();
        for (index, (item, before)) in items.iter().zip(before).enumerate() {
            let x = layout.cell_left(index) as f32;
            let known = before.and_then(|before| old[before].take());
            let cell = match known {
                Some(mut cell) => {
                    if cell.launch != item.launch {
                        cell.launch.clone_from(&item.launch);
                        self.dress(&cell.icon, &item.launch, layout)?;
                    }
                    self.studio.slide(&cell.root.cast()?, "Offset.X", None, x, flow)?;
                    cell
                }
                None => self.appear(item, layout, x, first)?,
            };
            self.cells.push(cell);
            self.show_running(index, !item.windows.is_empty())?;
        }
        for gone in old.into_iter().flatten() {
            let root: Visual = gone.root.cast()?;
            self.studio.fade(&root, 0.0, AT_ONCE, QUICK)?;
            self.studio.scale(&root, None, SMALL, QUICK)?;
            self.leaving.push(gone.root);
        }
        self.show_active(items.iter().position(|item| item.active), layout, flow)?;
        if let Some(line) = &self.divider {
            if let Some(x) = layout.divider_x() {
                self.studio.slide(line, "Offset.X", None, x as f32, flow)?;
            }
            let strength = if layout.divider_x().is_some() { 1.0 } else { 0.0 };
            self.studio.fade(line, strength, AT_ONCE, QUICK)?;
        }
        Ok(())
    }

    fn flow(&mut self, time: Duration) -> Result<()> {
        let outline = self.grown.unwrap_or(self.shape);
        if self.outline == outline {
            return Ok(());
        }
        self.outline = outline;
        self.glass.flow(outline.0 as f32, outline.1 as f32, self.sizes.3 as f32, time)
    }

    /// What the Start menu lies on.
    pub fn inside(&self) -> &ContainerVisual {
        &self.glass.inside
    }

    /// The glass grows to this size for the Start menu, or back to the dock with `None`.
    pub fn grow(&mut self, size: Option<(i32, i32)>) {
        self.grown = size;
        if let Some(button) = &self.start {
            button.light_up(size.is_some());
        }
        if let Err(error) = self.flow(FLOW) {
            log::error!("could not change the size of the dock: {error}");
        }
    }

    pub fn hover_start(&self, on: bool) {
        if let Some(button) = &self.start {
            button.size(if on { HOVER } else { 1.0 });
        }
    }

    pub fn press_start(&self) {
        if let Some(button) = &self.start {
            button.size(PRESSED);
        }
    }

    fn load_pictures(&mut self, items: &[Item], layout: &Layout) -> Result<()> {
        let size = picture_size(layout);
        let wanted = |launch: &String| items.iter().any(|item| &item.launch == launch);
        self.pictures.retain(|(launch, _), _| wanted(launch));
        for item in items {
            let key = (item.launch.clone(), size);
            if !self.pictures.contains_key(&key)
                && let Some(picture) = apps::icon(&item.launch, size)
            {
                self.pictures.insert(key, self.studio.picture(&picture)?);
            }
        }
        Ok(())
    }

    fn dress(&self, icon: &SpriteVisual, launch: &str, layout: &Layout) -> Result<()> {
        let compositor = &self.studio.compositor;
        match self.pictures.get(&(launch.to_owned(), picture_size(layout))) {
            Some(picture) => {
                icon.SetClip(None)?;
                icon.SetBrush(&compositor.CreateSurfaceBrushWithSurface(picture)?)
            }
            None => {
                let size = layout.icon as f32;
                icon.SetBrush(&compositor.CreateColorBrushWithColor(white(70))?)?;
                self.studio.round(&icon.cast()?, size, size, size / 4.0)
            }
        }
    }

    fn appear(&self, item: &Item, layout: &Layout, x: f32, at_once: bool) -> Result<Cell> {
        let studio = &self.studio;
        let (size, icon_size, edge) = (layout.cell as f32, layout.icon as f32, layout.edge as f32);
        let height = layout.height() as f32;
        let root = studio.compositor.CreateContainerVisual()?;
        root.SetSize(Vector2 { x: size, y: height })?;
        root.SetOffset(Vector3 { x, y: 0.0, z: 0.0 })?;
        root.SetCenterPoint(Vector3 { x: size / 2.0, y: height / 2.0, z: 0.0 })?;

        let icon = studio.compositor.CreateSpriteVisual()?;
        let inset = (size - icon_size) / 2.0;
        icon.SetOffset(Vector3 { x: inset, y: edge + inset, z: 0.0 })?;
        icon.SetSize(Vector2 { x: icon_size, y: icon_size })?;
        icon.SetCenterPoint(Vector3 { x: icon_size / 2.0, y: icon_size / 2.0, z: 0.0 })?;
        self.dress(&icon, &item.launch, layout)?;

        let round = dot_size(layout);
        let dot: Visual = studio.shape(round, round, round / 2.0, white(165))?.cast()?;
        let y = height - edge + ((edge - round) / 2.0).floor();
        dot.SetOffset(Vector3 { x: ((size - round) / 2.0).floor(), y, z: 0.0 })?;
        dot.SetCenterPoint(Vector3 { x: round / 2.0, y: round / 2.0, z: 0.0 })?;
        dot.SetOpacity(0.0)?;
        root.Children()?.InsertAtTop(&icon)?;
        root.Children()?.InsertAtTop(&dot)?;

        let children = self.shelf.Children()?;
        match &self.highlight {
            // Between what is behind the active app and what is below it.
            Some((_, below)) => children.InsertBelow(&root, below)?,
            None => children.InsertAtTop(&root)?,
        }
        if !at_once {
            let visual: Visual = root.cast()?;
            root.SetOpacity(0.0)?;
            studio.fade(&visual, 1.0, Duration::from_millis(60), QUICK)?;
            studio.scale(&visual, Some(SMALL), 1.0, FLOW)?;
        }
        Ok(Cell { key: item.key().into(), launch: item.launch.clone(), root, icon, dot, running: false })
    }

    fn show_running(&mut self, index: usize, running: bool) -> Result<()> {
        let cell = &mut self.cells[index];
        if cell.running == running {
            return Ok(());
        }
        cell.running = running;
        let (strength, size) = if running { (1.0, 1.0) } else { (0.0, 0.2) };
        self.studio.fade(&cell.dot, strength, AT_ONCE, QUICK)?;
        self.studio.scale(&cell.dot, None, size, QUICK)?;
        if running {
            // It may still be hopping.
            self.rest(index, FLOW)?;
        }
        Ok(())
    }

    fn show_active(&mut self, active: Option<usize>, layout: &Layout, flow: Duration) -> Result<()> {
        let Some((behind, below)) = &self.highlight else { return Ok(()) };
        // Without one before, it appears where it belongs instead of coming from somewhere.
        let time = if self.active.is_none() { AT_ONCE } else { flow };
        if let Some(index) = active {
            let (left, cell) = (layout.cell_left(index) as f32, layout.cell as f32);
            let wide = dot_size(layout) * 4.0;
            self.studio.slide(behind, "Offset.X", None, left, time)?;
            self.studio.slide(below, "Offset.X", None, left + ((cell - wide) / 2.0).floor(), time)?;
        }
        if active.is_some() != self.active.is_some() {
            let strength = if active.is_some() { 1.0 } else { 0.0 };
            self.studio.fade(behind, strength, AT_ONCE, QUICK)?;
            self.studio.fade(below, strength, AT_ONCE, QUICK)?;
        }
        self.active = active;
        Ok(())
    }

    /// Call when nothing moves any more.
    pub fn settled(&mut self) {
        if let Ok(children) = self.shelf.Children() {
            for gone in self.leaving.drain(..) {
                let _ = children.Remove(&gone);
            }
        }
    }

    pub fn set_up_glass_again(&self) {
        self.glass.set_up_again();
        let _ = self.glass.color(0.0);
    }

    /// Moves the dock down by this much, or back with 0.
    pub fn slide(&self, from: Option<f32>, down: f32) {
        let _ = self.glass.slide(from, down, FLOW);
    }

    /// Where icons are from the top at rest.
    fn icon_top(&self) -> f32 {
        let (icon, cell, edge, _) = self.sizes;
        (edge + (cell - icon) / 2) as f32
    }

    fn rest(&self, index: usize, time: Duration) -> Result<()> {
        let Some(cell) = self.cells.get(index) else { return Ok(()) };
        self.studio.slide(&cell.root.cast()?, "Offset.Y", None, 0.0, time)
    }

    pub fn hover(&self, index: usize, on: bool) {
        let Some(cell) = self.cells.get(index) else { return };
        let lift = if on { (self.sizes.0 as f32 / 15.0).round() } else { 0.0 };
        let _ = cell.icon.cast().and_then(|icon| {
            self.studio.scale(&icon, None, if on { HOVER } else { 1.0 }, QUICK)?;
            self.studio.slide(&icon, "Offset.Y", None, self.icon_top() - lift, QUICK)
        });
    }

    pub fn press(&self, index: usize) {
        let Some(cell) = self.cells.get(index) else { return };
        let _ = cell
            .icon
            .cast()
            .and_then(|icon| self.studio.scale(&icon, None, PRESSED, Duration::from_millis(90)));
    }

    /// An app is being opened.
    pub fn bounce(&self, index: usize) {
        let Some(cell) = self.cells.get(index) else { return };
        // All of it, so that the mouse can come and go meanwhile. It is lifted and bigger then.
        let high = (self.icon_top() * 0.65).round();
        let _ = cell.root.cast().and_then(|root| self.studio.bounce(&root, 0.0, high));
    }
}

/// An even number, so that it can be exactly in the middle.
fn dot_size(layout: &Layout) -> f32 {
    ((layout.icon as f32 / 22.0).round() * 2.0).max(2.0)
}
