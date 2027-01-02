//! Where widgets are: dragging, resizing, snapping, and remembering a spot on every screen.
//!
//! Each screen has a key that stays the same when it is unplugged. A widget belongs to one
//! screen. When that screen is missing, the widget moves to the main one for a while, and goes
//! back by itself when the screen returns.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::desk::Background;
use super::geometry::{Rect, Size};

/// A screen that is connected now.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// Names this screen, also after a restart.
    pub key: String,
    /// The part that is free for widgets, in real pixels.
    pub area: Rect,
    /// 1.5 for a screen at 150%.
    pub scale: f32,
    pub primary: bool,
}

/// A place on a screen in units, counted from the corner of its free area, so it stays right when
/// the scale changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One widget on the desktop. This is what gets saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    /// Different for every widget on the desktop.
    pub id: u32,
    pub widget: String,
    pub look: String,
    #[serde(default)]
    pub background: Background,
    /// Stays where it is and keeps its size.
    #[serde(default)]
    pub locked: bool,
    /// The key of the screen it belongs to.
    #[serde(default)]
    pub home: String,
    /// Its spot on each screen it has been put on.
    #[serde(default)]
    pub spots: BTreeMap<String, Spot>,
    #[serde(default)]
    pub settings: toml::Table,
}

/// Where a widget is right now, in real pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Position {
    pub id: u32,
    pub monitor: String,
    pub rect: Rect,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Move,
    /// Resizes from an edge or a corner: -1 is left or top, 1 is right or bottom, 0 is neither.
    Resize(i8, i8),
}

impl Grip {
    /// What the mouse has hold of at this spot. `edge` is how wide the resize border is.
    pub fn at(rect: Rect, x: f32, y: f32, edge: f32) -> Self {
        let side = |at: f32, from: f32, to: f32| i8::from(at >= to - edge) - i8::from(at < from + edge);
        match (side(x, rect.x, rect.right()), side(y, rect.y, rect.bottom())) {
            (0, 0) => Self::Move,
            (x, y) => Self::Resize(x, y),
        }
    }
}

/// What dragging has to respect. All in real pixels.
pub struct Limits<'a> {
    pub area: Rect,
    pub minimum: Size,
    pub maximum: Size,
    /// The other widgets on this screen.
    pub others: &'a [Rect],
    /// How close an edge must be to snap. 0 turns snapping off.
    pub snap: f32,
    /// The space kept to the screen edge and between widgets.
    pub gap: f32,
}

impl Limits<'_> {
    /// Lines that an edge can snap to. `far` is for right and bottom edges.
    fn lines(&self, rect: Rect, horizontal: bool, far: bool) -> Vec<f32> {
        let ends = |rect: Rect| if horizontal { (rect.x, rect.right()) } else { (rect.y, rect.bottom()) };
        let (start, end) = ends(self.area);
        let mut lines = if far { vec![end - self.gap] } else { vec![start + self.gap] };
        for other in self.others {
            // Something far away on the other axis is not a neighbour, but lining up still helps.
            let (from, to) = ends(*other);
            lines.push(if far { to } else { from });
            let beside = if horizontal {
                other.y - self.snap < rect.bottom() && rect.y < other.bottom() + self.snap
            } else {
                other.x - self.snap < rect.right() && rect.x < other.right() + self.snap
            };
            if beside {
                lines.push(if far { from - self.gap } else { to + self.gap });
            }
        }
        lines
    }

    /// How far an edge has to move to the nearest line, if one is close.
    fn pull(&self, edge: f32, lines: &[f32]) -> Option<f32> {
        let nearest = lines.iter().map(|line| line - edge).min_by(|a, b| a.abs().total_cmp(&b.abs()))?;
        (self.snap > 0.0 && nearest.abs() <= self.snap).then_some(nearest)
    }

    fn moved(&self, rect: Rect) -> Rect {
        let shift = |horizontal: bool| {
            let (near, far) = if horizontal { (rect.x, rect.right()) } else { (rect.y, rect.bottom()) };
            let pulls = [
                self.pull(near, &self.lines(rect, horizontal, false)),
                self.pull(far, &self.lines(rect, horizontal, true)),
            ];
            pulls.into_iter().flatten().min_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0)
        };
        keep_inside(Rect { x: rect.x + shift(true), y: rect.y + shift(false), ..rect }, self.area)
    }

    /// Moves one edge, while the other end stays where it is. Gives the new start and length.
    fn stretched(&self, rect: Rect, by: f32, side: i8, horizontal: bool) -> (f32, f32) {
        let (from, to) = if horizontal { (rect.x, rect.right()) } else { (rect.y, rect.bottom()) };
        if side == 0 {
            return (from, to - from);
        }
        let (least, most) = if horizontal {
            (self.minimum.width, self.maximum.width)
        } else {
            (self.minimum.height, self.maximum.height)
        };
        let (start, end) =
            if horizontal { (self.area.x, self.area.right()) } else { (self.area.y, self.area.bottom()) };
        let far = side > 0;
        let edge = if far { to } else { from } + by;
        let edge = edge + self.pull(edge, &self.lines(rect, horizontal, far)).unwrap_or(0.0);
        // The screen wins over the smallest size, and the smallest size over the largest.
        if far {
            let edge = edge.min(from + most).max(from + least).min(end);
            (from, edge - from)
        } else {
            let edge = edge.max(to - most).min(to - least).max(start);
            (edge, to - edge)
        }
    }
}

/// Where a widget goes while it is dragged. `start` is where it was when the drag began, and `dx`
/// and `dy` are how far the mouse has moved since then. Call it again for every move.
pub fn drag(start: Rect, grip: Grip, dx: f32, dy: f32, limits: &Limits) -> Rect {
    match grip {
        Grip::Move => limits.moved(Rect { x: start.x + dx, y: start.y + dy, ..start }),
        Grip::Resize(x, y) => {
            let (left, width) = limits.stretched(start, dx, x, true);
            let (top, height) = limits.stretched(start, dy, y, false);
            Rect::new(left, top, width, height)
        }
    }
}

/// Moves a box so that it lies inside `area`, and shrinks it only when it cannot fit.
fn keep_inside(rect: Rect, area: Rect) -> Rect {
    let (width, height) = (rect.width.min(area.width), rect.height.min(area.height));
    let x = rect.x.clamp(area.x, (area.right() - width).max(area.x));
    let y = rect.y.clamp(area.y, (area.bottom() - height).max(area.y));
    Rect::new(x, y, width, height)
}

/// The nearest spot that is not taken. When the screen is full, the wanted spot after all.
pub fn free_spot(wanted: Rect, area: Rect, taken: &[Rect], gap: f32) -> Rect {
    let free = |rect: &Rect| !taken.iter().any(|other| rect.overlaps(*other));
    if free(&wanted) {
        return wanted;
    }
    let (mut across, mut down) = (vec![area.x + gap, wanted.x], vec![area.y + gap, wanted.y]);
    for other in taken {
        across.extend([other.right() + gap, other.x - gap - wanted.width]);
        down.extend([other.bottom() + gap, other.y - gap - wanted.height]);
    }
    let far = |rect: &Rect| (rect.x - wanted.x).hypot(rect.y - wanted.y);
    let spots = across.iter().flat_map(|x| down.iter().map(|y| Rect { x: *x, y: *y, ..wanted }));
    spots
        .filter(|rect| keep_inside(*rect, area) == *rect && free(rect))
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .unwrap_or(wanted)
}

impl Spot {
    fn on(self, monitor: &Monitor) -> Rect {
        let Monitor { area, scale, .. } = monitor;
        let rect = Rect::new(self.x, self.y, self.width, self.height).scaled(*scale);
        keep_inside(Rect { x: rect.x + area.x, y: rect.y + area.y, ..rect }, *area)
    }

    fn from(rect: Rect, monitor: &Monitor) -> Self {
        let Monitor { area, scale, .. } = monitor;
        let rect = Rect { x: rect.x - area.x, y: rect.y - area.y, ..rect }.scaled(1.0 / scale);
        Self { x: rect.x, y: rect.y, width: rect.width, height: rect.height }
    }
}

impl Placed {
    /// Remembers where a widget was put. Call it when a drag ends.
    ///
    /// Normally this makes the screen its home. While its own screen is missing, it only
    /// remembers the spot, so that the widget still goes back later.
    pub fn put(&mut self, rect: Rect, on: &Monitor, monitors: &[Monitor]) {
        self.spots.insert(on.key.clone(), Spot::from(rect, on));
        if self.home.is_empty() || monitors.iter().any(|monitor| monitor.key == self.home) {
            self.home.clone_from(&on.key);
        }
    }
}

/// Finds the screen a point is on, or the nearest one.
pub fn monitor_at(monitors: &[Monitor], x: f32, y: f32) -> Option<&Monitor> {
    let distance = |monitor: &&Monitor| {
        let area = monitor.area;
        (x - x.clamp(area.x, area.right())).hypot(y - y.clamp(area.y, area.bottom()))
    };
    monitors.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

/// Where every widget goes with the screens that are connected now. Nothing saved is changed, so
/// calling this again after a screen returns puts everything back.
pub fn arrange(widgets: &[Placed], monitors: &[Monitor], gap: f32) -> Vec<Position> {
    let Some(main) = monitors.iter().find(|monitor| monitor.primary).or(monitors.first()) else {
        return vec![];
    };
    let mut found: Vec<Option<Position>> = vec![None; widgets.len()];
    let position = |widget: &Placed, monitor: &Monitor, rect: Rect| {
        Some(Position { id: widget.id, monitor: monitor.key.clone(), rect, scale: monitor.scale })
    };
    // First everything that has a spot of its own, then the guests in the room that is left.
    for (widget, found) in widgets.iter().zip(&mut found) {
        let home = monitors.iter().find(|monitor| monitor.key == widget.home).unwrap_or(main);
        if let Some(spot) = widget.spots.get(&home.key) {
            *found = position(widget, home, spot.on(home));
        }
    }
    for (at, widget) in widgets.iter().enumerate().filter(|(_, widget)| !widget.spots.is_empty()) {
        if found[at].is_some() {
            continue;
        }
        let spot =
            widget.spots.get(&widget.home).or(widget.spots.values().next()).copied().unwrap_or_default();
        let taken: Vec<Rect> = found
            .iter()
            .flatten()
            .filter(|other| other.monitor == main.key)
            .map(|other| other.rect)
            .collect();
        found[at] = position(widget, main, free_spot(spot.on(main), main.area, &taken, gap * main.scale));
    }
    found.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(others: &[Rect]) -> Limits<'_> {
        Limits {
            area: Rect::new(0.0, 0.0, 1000.0, 800.0),
            minimum: Size::new(50.0, 50.0),
            maximum: Size::new(600.0, 600.0),
            others,
            snap: 10.0,
            gap: 12.0,
        }
    }

    #[test]
    fn moving_snaps_to_the_screen_edge_and_stays_on_screen() {
        let start = Rect::new(100.0, 100.0, 200.0, 100.0);
        let to = |dx, dy| drag(start, Grip::Move, dx, dy, &limits(&[]));
        assert_eq!(to(50.0, 50.0), Rect::new(150.0, 150.0, 200.0, 100.0));
        assert_eq!(to(-85.0, 0.0).x, 12.0);
        assert_eq!(to(690.0, 0.0).right(), 988.0);
        assert_eq!(to(5000.0, -5000.0), Rect::new(800.0, 0.0, 200.0, 100.0));
    }

    #[test]
    fn moving_snaps_to_other_widgets() {
        let others = [Rect::new(400.0, 300.0, 100.0, 100.0)];
        let start = Rect::new(100.0, 100.0, 100.0, 50.0);
        // Next to it, with the gap, and with the top edges level.
        let next_to = drag(start, Grip::Move, 410.0, 195.0, &limits(&others));
        assert_eq!((next_to.x, next_to.y), (512.0, 300.0));
        // Not beside it: only lines up, no gap.
        let below = drag(start, Grip::Move, 295.0, 500.0, &limits(&others));
        assert_eq!(below.x, 400.0);
        let off = Limits { snap: 0.0, ..limits(&others) };
        assert_eq!(drag(start, Grip::Move, 295.0, 500.0, &off).x, 395.0);
    }

    #[test]
    fn resizing_keeps_the_other_edge_and_the_limits() {
        let start = Rect::new(300.0, 300.0, 200.0, 200.0);
        let to = |x, y, dx, dy| drag(start, Grip::Resize(x, y), dx, dy, &limits(&[]));
        assert_eq!(to(1, 0, 40.0, 40.0), Rect::new(300.0, 300.0, 240.0, 200.0));
        assert_eq!(to(-1, -1, 500.0, 500.0), Rect::new(450.0, 450.0, 50.0, 50.0));
        assert_eq!(to(-1, 0, -500.0, 0.0).x, 12.0 - 12.0);
        assert_eq!(to(1, 1, 900.0, 900.0), Rect::new(300.0, 300.0, 600.0, 500.0));
    }

    #[test]
    fn grips() {
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(Grip::at(rect, 50.0, 50.0, 8.0), Grip::Move);
        assert_eq!(Grip::at(rect, 2.0, 50.0, 8.0), Grip::Resize(-1, 0));
        assert_eq!(Grip::at(rect, 99.0, 99.0, 8.0), Grip::Resize(1, 1));
    }

    fn monitor(key: &str, x: f32, width: f32, scale: f32, primary: bool) -> Monitor {
        Monitor { key: key.into(), area: Rect::new(x, 0.0, width, 1000.0), scale, primary }
    }

    fn widget(id: u32) -> Placed {
        Placed { id, ..Placed::default() }
    }

    #[test]
    fn widgets_leave_with_a_screen_and_come_back() {
        let both = [monitor("main", 0.0, 1600.0, 1.0, true), monitor("side", 1600.0, 2400.0, 1.5, false)];
        let (mut first, mut second) = (widget(1), widget(2));
        first.put(Rect::new(100.0, 100.0, 300.0, 200.0), &both[0], &both);
        second.put(Rect::new(1750.0, 150.0, 300.0, 300.0), &both[1], &both);
        let mut widgets = [first, second];
        let before = arrange(&widgets, &both, 12.0);
        assert_eq!(before[1].rect, Rect::new(1750.0, 150.0, 300.0, 300.0));

        let alone = &both[..1];
        let during = arrange(&widgets, alone, 12.0);
        assert_eq!(during[0], before[0]);
        assert_eq!(during[1].monitor, "main");
        assert_eq!(during[1].rect.size(), Size::new(200.0, 200.0));
        assert!(!during[1].rect.overlaps(during[0].rect));
        assert_eq!(arrange(&widgets, &both, 12.0), before);

        // Moving it while its screen is away is remembered, but does not change its home.
        widgets[1].put(Rect::new(800.0, 700.0, 200.0, 200.0), &both[0], alone);
        assert_eq!(arrange(&widgets, alone, 12.0)[1].rect, Rect::new(800.0, 700.0, 200.0, 200.0));
        assert_eq!(arrange(&widgets, &both, 12.0), before);
    }

    #[test]
    fn a_smaller_screen_still_shows_everything() {
        let large = [monitor("main", 0.0, 2000.0, 1.0, true)];
        let mut one = widget(1);
        one.put(Rect::new(1700.0, 800.0, 300.0, 200.0), &large[0], &large);
        let small = [Monitor { area: Rect::new(0.0, 0.0, 250.0, 400.0), ..large[0].clone() }];
        assert_eq!(arrange(&[one.clone()], &small, 12.0)[0].rect, Rect::new(0.0, 200.0, 250.0, 200.0));
        assert_eq!(arrange(&[one], &[], 12.0), []);
    }

    #[test]
    fn a_full_screen_keeps_the_wanted_spot() {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let wanted = Rect::new(10.0, 10.0, 50.0, 50.0);
        assert_eq!(free_spot(wanted, area, &[area], 5.0), wanted);
    }

    #[test]
    fn arrangements_can_be_saved() {
        let screens = [monitor("a \\ b.c", 0.0, 1600.0, 1.0, true)];
        let mut one = widget(1);
        one.put(Rect::new(100.0, 100.0, 300.0, 200.0), &screens[0], &screens);
        one.settings.insert("show_date".into(), true.into());
        let text = toml::to_string(&one).unwrap();
        assert_eq!(toml::from_str::<Placed>(&text).unwrap(), one);
    }

    #[test]
    fn the_nearest_screen() {
        let screens = [monitor("a", 0.0, 1000.0, 1.0, true), monitor("b", 1000.0, 1000.0, 1.0, false)];
        assert_eq!(monitor_at(&screens, 1500.0, 50.0).unwrap().key, "b");
        assert_eq!(monitor_at(&screens, -50.0, 5000.0).unwrap().key, "a");
        assert!(monitor_at(&[], 0.0, 0.0).is_none());
    }
}
