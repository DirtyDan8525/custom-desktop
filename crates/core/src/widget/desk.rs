//! Which widgets are on the desktop. This is the part of the settings file about them.

use serde::{Deserialize, Serialize};

use super::geometry::{Rect, Size};
use super::manifest::Widget;
use super::placement::{Monitor, Placed, arrange, free_spot};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widgets {
    /// Let widgets catch on the edges of the screen and of each other.
    pub snap: bool,
    /// Every widget on the desktop. Empty until one is added.
    pub placed: Vec<Placed>,
}

impl Default for Widgets {
    fn default() -> Self {
        Self { snap: true, placed: Vec::new() }
    }
}

/// What a widget stands on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    #[default]
    Glass,
    /// The same colour, nearly solid.
    Plain,
    /// Straight on the wallpaper.
    None,
}

/// The space between widgets and to the edge of the screen, in units.
pub const GAP: f32 = 16.0;

/// How much larger than usual the sizes in the menu are.
pub const SIZES: [(&str, f32); 4] = [("Small", 0.75), ("Medium", 1.0), ("Large", 1.4), ("Extra large", 1.9)];

impl Widget {
    /// The size of a look, made this much larger, and never beyond what the widget allows.
    pub fn sized(&self, look: &str, factor: f32) -> Size {
        let Size { width, height } = self.look(look).size;
        Size::new(
            (width * factor).round().clamp(self.minimum.width, self.maximum.width),
            (height * factor).round().clamp(self.minimum.height, self.maximum.height),
        )
    }
}

impl Widgets {
    /// Puts a new widget on this screen, at the right, because icons start at the left. Returns
    /// its number.
    pub fn add(&mut self, widget: &Widget, look: &str, on: &Monitor, monitors: &[Monitor]) -> u32 {
        let id = self.placed.iter().map(|placed| placed.id).max().unwrap_or(0) + 1;
        let size = widget.sized(look, 1.0);
        let (width, height, gap) = (size.width * on.scale, size.height * on.scale, GAP * on.scale);
        let wanted = Rect::new(on.area.right() - gap - width, on.area.y + gap, width, height);
        let taken: Vec<Rect> = arrange(&self.placed, monitors, GAP)
            .into_iter()
            .filter(|other| other.monitor == on.key)
            .map(|other| other.rect)
            .collect();
        let mut placed =
            Placed { id, widget: widget.id.clone(), look: widget.look(look).id.clone(), ..Placed::default() };
        placed.put(free_spot(wanted, on.area, &taken, gap), on, monitors);
        self.placed.push(placed);
        id
    }

    pub fn remove(&mut self, id: u32) {
        self.placed.retain(|placed| placed.id != id);
    }

    pub fn find(&mut self, id: u32) -> Option<&mut Placed> {
        self.placed.iter_mut().find(|placed| placed.id == id)
    }

    /// A file edited by hand can have two widgets with the same number. The later one gets a new
    /// one, so that it does not disappear.
    pub fn repair(&mut self) {
        let mut next = self.placed.iter().map(|placed| placed.id).max().unwrap_or(0);
        let mut seen = std::collections::BTreeSet::new();
        for placed in &mut self.placed {
            if placed.id == 0 || !seen.insert(placed.id) {
                next = next.saturating_add(1);
                placed.id = next;
                seen.insert(next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::manifest::load;
    use super::*;

    fn clock() -> Widget {
        load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../widgets/clock")).unwrap()
    }

    #[test]
    fn new_widgets_do_not_cover_each_other() {
        let area = Rect::new(0.0, 0.0, 1280.0, 700.0);
        let screens = [Monitor { key: "a".into(), area, scale: 1.25, primary: true }];
        let mut desk = Widgets::default();
        let ids: Vec<u32> = (0..3).map(|_| desk.add(&clock(), "large", &screens[0], &screens)).collect();
        assert_eq!(ids, [1, 2, 3]);
        let places = arrange(&desk.placed, &screens, GAP);
        assert_eq!(places[0].rect.right(), 1260.0);
        for (at, place) in places.iter().enumerate() {
            assert!(places[..at].iter().all(|other| !other.rect.overlaps(place.rect)));
        }
        desk.remove(2);
        assert_eq!(desk.add(&clock(), "dial", &screens[0], &screens), 4);
        let text = toml::to_string_pretty(&desk).unwrap();
        assert_eq!(toml::from_str::<Widgets>(&text).unwrap(), desk);
    }

    #[test]
    fn sizes_stay_within_the_limits() {
        let clock = clock();
        assert_eq!(clock.sized("large", 1.0), clock.look("large").size);
        assert_eq!(clock.sized("large", 100.0), clock.maximum);
    }

    #[test]
    fn numbers_are_repaired() {
        let placed = [1, 1, 0].map(|id| Placed { id, ..Placed::default() }).to_vec();
        let mut desk = Widgets { placed, ..Widgets::default() };
        desk.repair();
        assert_eq!(desk.placed.iter().map(|placed| placed.id).collect::<Vec<_>>(), [1, 2, 3]);
    }
}
