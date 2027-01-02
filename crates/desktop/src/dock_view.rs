//! What the dock looks like.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use cd_core::dock::{Item, Layout};
use windows::UI::Composition::{CompositionDrawingSurface, Visual};
use windows::Win32::Foundation::HWND;
use windows::core::{Interface, Result, h};
use windows_numerics::{Vector2, Vector3};

use crate::apps;
use crate::glass::Glass;
use crate::studio::{self, Studio, span, white};

const HOVER: f32 = 1.14;
const PRESSED: f32 = 0.92;

pub struct DockView {
    icons: HashMap<(String, i32), CompositionDrawingSurface>,
    hoverable: Vec<Visual>,
    /// Which graphics device the icons were drawn with.
    generation: u32,
    glass: Glass,
    studio: Rc<Studio>,
}

impl DockView {
    pub fn new(window: HWND) -> Result<Self> {
        let studio = studio::get()?;
        Ok(Self {
            icons: HashMap::new(),
            hoverable: Vec::new(),
            generation: studio.generation(),
            glass: Glass::new(studio.clone(), window, false)?,
            studio,
        })
    }

    pub fn draw(&mut self, items: &[Item], layout: &Layout) -> Result<()> {
        let studio = &self.studio;
        let (width, height) = (layout.width() as f32, layout.height() as f32);
        if self.generation != studio.generation() {
            self.generation = studio.generation();
            self.icons.clear();
        }
        let wanted = |launch: &String, size: i32| {
            size == layout.icon && items.iter().any(|item| &item.launch == launch)
        };
        self.icons.retain(|(launch, size), _| wanted(launch, *size));
        for item in items {
            let key = (item.launch.clone(), layout.icon);
            if !self.icons.contains_key(&key)
                && let Some(picture) = apps::icon(&item.launch, layout.icon)
            {
                self.icons.insert(key, studio.picture(&picture)?);
            }
        }

        self.glass.color(0.0)?;
        self.glass.resize(width, height, layout.radius as f32)?;
        let children = self.glass.inside.Children()?;
        children.RemoveAll()?;
        self.hoverable.clear();
        children.InsertAtTop(&studio.block(0.0, 0.0, width, 1.0, 0.0, white(46))?)?;

        let (cell, icon, edge) = (layout.cell as f32, layout.icon as f32, layout.edge as f32);
        if let Some(x) = layout.divider_x() {
            let tall = icon * 0.8;
            children.InsertAtTop(&studio.block(
                x as f32,
                (height - tall) / 2.0,
                1.0,
                tall,
                0.0,
                white(60),
            )?)?;
        }
        for (index, item) in items.iter().enumerate() {
            let left = layout.cell_left(index) as f32;
            if item.active {
                let round = (layout.radius as f32 - edge).max(4.0);
                children.InsertAtTop(&studio.block(left, edge, cell, cell, round, white(34))?)?;
            }
            let picture = studio.compositor.CreateSpriteVisual()?;
            let inset = (cell - icon) / 2.0;
            picture.SetOffset(Vector3 { x: left + inset, y: edge + inset, z: 0.0 })?;
            picture.SetSize(Vector2 { x: icon, y: icon })?;
            picture.SetCenterPoint(Vector3 { x: icon / 2.0, y: icon / 2.0, z: 0.0 })?;
            match self.icons.get(&(item.launch.clone(), layout.icon)) {
                Some(surface) => {
                    picture.SetBrush(&studio.compositor.CreateSurfaceBrushWithSurface(surface)?)?;
                }
                None => {
                    picture.SetBrush(&studio.compositor.CreateColorBrushWithColor(white(70))?)?;
                    studio.round(&picture.cast()?, icon, icon, icon / 4.0)?;
                }
            }
            children.InsertAtTop(&picture)?;
            self.hoverable.push(picture.cast()?);

            if !item.windows.is_empty() {
                let dot = (icon / 9.0).round().max(3.0);
                let wide = if item.active { dot * 3.5 } else { dot };
                let x = left + (cell - wide) / 2.0;
                let y = height - edge / 2.0 - dot / 2.0 - 1.0;
                let color = white(if item.active { 235 } else { 150 });
                children.InsertAtTop(&studio.block(x, y, wide, dot, dot / 2.0, color)?)?;
            }
        }
        Ok(())
    }

    pub fn set_up_glass_again(&self) {
        self.glass.set_up_again();
        let _ = self.glass.color(0.0);
    }

    fn scale(&self, index: usize, to: f32) -> Result<()> {
        let Some(icon) = self.hoverable.get(index) else { return Ok(()) };
        let animation = self.studio.compositor.CreateVector3KeyFrameAnimation()?;
        animation.InsertKeyFrame(1.0, Vector3 { x: to, y: to, z: 1.0 })?;
        animation.SetDuration(span(Duration::from_millis(120)))?;
        icon.StartAnimation(h!("Scale"), &animation)
    }

    pub fn hover(&self, index: usize, on: bool) {
        let _ = self.scale(index, if on { HOVER } else { 1.0 });
    }

    pub fn press(&self, index: usize) {
        let _ = self.scale(index, PRESSED);
    }
}
