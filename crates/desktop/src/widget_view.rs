//! What one widget looks like: a piece of glass, a picture in front of it that is only drawn when
//! something changes, and bars that move with the sound.

use std::rc::Rc;
use std::time::Duration;

use cd_core::widget::{Draw, Rect, Rgba, Scene, meter_bars};
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionRoundedRectangleGeometry, CompositionStretch, ShapeVisual,
    SpriteVisual,
};
use windows::Win32::Foundation::HWND;
use windows::core::{Interface, Result};
use windows_numerics::{Vector2, Vector3};

use crate::glass::Glass;
use crate::studio::{self, Studio};
use crate::widget_pen::{self, FindPicture};

/// Small text has to stay readable on any wallpaper.
const DARKER: f32 = 0.22;
const AT_ONCE: Duration = Duration::ZERO;

/// Bars that move with the sound.
struct Meter {
    rect: Rect,
    bars: usize,
    gap: f32,
    middle: bool,
    shapes: Vec<CompositionRoundedRectangleGeometry>,
    drawing: ShapeVisual,
}

pub struct WidgetView {
    glass: Glass,
    content: SpriteVisual,
    surface: Option<CompositionDrawingSurface>,
    size: (u32, u32),
    /// Which graphics device the picture was drawn with.
    generation: u32,
    meters: Vec<Meter>,
    studio: Rc<Studio>,
}

fn paint(color: Rgba) -> Color {
    Color { A: color.alpha, R: color.red, G: color.green, B: color.blue }
}

impl WidgetView {
    pub fn new(window: HWND) -> Result<Self> {
        let studio = studio::get()?;
        let glass = Glass::new(studio.clone(), window, false)?;
        glass.rim(&[(0.0, 84), (0.4, 26), (1.0, 34)])?;
        let content = studio.compositor.CreateSpriteVisual()?;
        glass.over.Children()?.InsertAtTop(&content)?;
        let generation = studio.generation();
        Ok(Self { glass, content, surface: None, size: (0, 0), generation, meters: Vec::new(), studio })
    }

    pub fn set_up_glass_again(&self) {
        self.glass.set_up_again();
        if let Err(error) = self.glass.color(DARKER) {
            log::warn!("the glass of a widget could not be set up again: {error}");
        }
    }

    pub fn draw(&mut self, scene: &Scene, find: FindPicture<'_>) -> Result<()> {
        let glass = scene.commands.iter().position(|command| matches!(command.draw, Draw::Glass { .. }));
        // Only glass that everything else stands on can be the real one.
        let glass = glass.filter(|at| *at == 0);
        if let Some(Draw::Glass { rect, radius, .. }) = glass.map(|at| &scene.commands[at].draw) {
            self.glass.color(DARKER)?;
            self.glass.flow(rect.width, rect.height, *radius, AT_ONCE)?;
            self.glass.slide(None, rect.y, AT_ONCE)?;
        }
        self.glass.show(glass.is_some())?;

        let size = ((scene.width as u32).max(1), (scene.height as u32).max(1));
        let generation = self.studio.generation();
        if self.surface.is_none() || self.size != size || self.generation != generation {
            self.surface = Some(self.studio.surface(size.0, size.1)?);
            (self.size, self.generation) = (size, generation);
            self.content.SetSize(Vector2 { x: size.0 as f32, y: size.1 as f32 })?;
        }
        let Some(surface) = &self.surface else { return Ok(()) };
        let rest = &scene.commands[glass.map_or(0, |at| at + 1)..];
        let fonts = &self.studio.fonts;
        self.studio.paint(surface, 1.0, |pen| widget_pen::draw(pen, fonts, rest, find))?;
        let brush = self.studio.compositor.CreateSurfaceBrushWithSurface(surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        self.content.SetBrush(&brush)?;
        if scene.is_bare() {
            let shadow = self.studio.compositor.CreateDropShadow()?;
            let soft = (self.size.0.min(self.size.1) as f32 * 0.05).clamp(6.0, 18.0);
            shadow.SetBlurRadius(soft)?;
            shadow.SetOffset(Vector3 { x: 0.0, y: soft * 0.15, z: 0.0 })?;
            shadow.SetColor(Color { A: 255, R: 0, G: 0, B: 0 })?;
            shadow.SetOpacity(0.42)?;
            shadow.SetMask(&brush)?;
            self.content.SetShadow(&shadow)?;
        } else {
            self.content.SetShadow(None)?;
        }
        self.set_meters(scene)
    }

    fn set_meters(&mut self, scene: &Scene) -> Result<()> {
        let layers = self.glass.over.Children()?;
        for old in self.meters.drain(..) {
            layers.Remove(&old.drawing)?;
        }
        for command in &scene.commands {
            let Draw::Meter { rect, bars, gap, middle, color, .. } = &command.draw else { continue };
            let compositor = &self.studio.compositor;
            let brush = compositor.CreateColorBrushWithColor(paint(*color))?;
            let drawing = compositor.CreateShapeVisual()?;
            drawing.SetSize(Vector2 { x: scene.width, y: scene.height })?;
            drawing.SetOpacity(command.opacity)?;
            let mut shapes = Vec::with_capacity(*bars);
            for _ in 0..*bars {
                let outline = compositor.CreateRoundedRectangleGeometry()?;
                let bar = compositor.CreateSpriteShapeWithGeometry(&outline)?;
                bar.SetFillBrush(&brush)?;
                drawing.Shapes()?.Append(&bar)?;
                shapes.push(outline);
            }
            layers.InsertAtTop(&drawing)?;
            self.meters.push(Meter { rect: *rect, bars: *bars, gap: *gap, middle: *middle, shapes, drawing });
        }
        self.levels(&[])
    }

    /// Moves the bars. Nothing else is drawn again.
    pub fn levels(&self, levels: &[f32]) -> Result<()> {
        for meter in &self.meters {
            let boxes = meter_bars(meter.rect, meter.bars, meter.gap, meter.middle, levels);
            for (shape, rect) in meter.shapes.iter().zip(boxes) {
                let radius = rect.width.min(rect.height) / 2.0;
                shape.SetOffset(Vector2 { x: rect.x, y: rect.y })?;
                shape.SetSize(Vector2 { x: rect.width, y: rect.height })?;
                shape.SetCornerRadius(Vector2 { x: radius, y: radius })?;
            }
        }
        Ok(())
    }

    /// Appears softly.
    pub fn arrive(&self) -> Result<()> {
        self.content.SetOpacity(0.0)?;
        self.studio.fade(&self.content.cast()?, 1.0, AT_ONCE, Duration::from_millis(260))
    }
}
