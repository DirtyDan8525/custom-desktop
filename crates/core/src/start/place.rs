//! Where everything in the Start menu goes. The dock keeps its place at the bottom, and the menu grows
//! upward from it.

/// In real pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    pub fn moved(&self, x: i32, y: i32) -> Self {
        Self { x: self.x + x, y: self.y + y, ..*self }
    }
}

/// What the menu has to fit to. Positions are on the whole desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Around {
    pub dock: Rect,
    /// The monitor the dock is on.
    pub screen: Rect,
    /// The dock's icon size, at 100% scale.
    pub icon: u32,
    pub scale: f32,
}

/// Sizes at 100% scale.
const WIDTH: f32 = 640.0;
const MOST_HEIGHT: f32 = 640.0;
/// Kept free above the menu, and beside it.
const MARGIN: f32 = 12.0;
const PADDING: f32 = 14.0;
const SEARCH: f32 = 48.0;
const TITLE: f32 = 30.0;
/// Room around the icon in a tile, and for the name below it.
const TILE_SIDE: f32 = 30.0;
const TILE_TOP: f32 = 12.0;
const NAME: f32 = 30.0;
const ROW: f32 = 44.0;
/// The menu always has room for this many results, so it does not change size while typing.
const ROWS: i32 = 7;

/// The sizes and places that stay the same while the menu is open. Everything except `closed` and
/// `open` is measured from the top left corner of `open`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The dock alone, where the animation starts.
    pub closed: Rect,
    /// The whole menu, where it ends.
    pub open: Rect,
    pub search: Rect,
    /// The part that scrolls. Draw nothing of the apps outside it.
    pub view: Rect,
    /// The dock's own place inside the menu. Its icons do not move.
    pub dock: Rect,
    pub icon: i32,
    pub columns: usize,
    pub tile: (i32, i32),
    pub title: i32,
    pub row: i32,
}

impl Frame {
    /// `tall` gives the height the apps would like, once the number of columns and the sizes are known.
    pub fn new(around: &Around, tall: impl FnOnce(&Self) -> i32) -> Self {
        let scale = if around.scale.is_finite() { around.scale.clamp(0.5, 8.0) } else { 1.0 };
        let px = |value: f32| (value * scale).round() as i32;
        let Around { dock, screen, icon, .. } = *around;
        let (margin, padding) = (px(MARGIN), px(PADDING));
        let icon = px(icon.clamp(16, 96) as f32);

        let widest = (screen.width - margin * 2).max(0);
        // The dock always fits, even when it is wider than it should be.
        let width = px(WIDTH).min(widest).max(dock.width);
        // Both odd or both even, or the icons of the dock would sit between two pixels.
        let width = width - (width - dock.width) % 2;
        let middle = dock.x + (dock.width - width) / 2;
        // Near a side of the screen it moves over, as far as the dock allows.
        let most = (screen.right() - margin - width).max(dock.right() - width);
        let least = (screen.x + margin).min(dock.x);
        let x = middle.min(most).max(least);

        let inner = (width - padding * 2).max(1);
        let columns = (inner / (icon + px(TILE_SIDE)).max(px(92.0))).max(1);
        let mut frame = Self {
            closed: dock,
            open: Rect::default(),
            search: Rect::new(padding, padding, inner, px(SEARCH)),
            view: Rect::new(padding, padding + px(SEARCH) + padding / 2, inner, 0),
            dock: Rect::default(),
            icon,
            columns: columns as usize,
            tile: (inner / columns, px(TILE_TOP) + icon + px(NAME)),
            title: px(TITLE),
            row: px(ROW).max(icon / 2),
        };

        let wanted = tall(&frame).max(frame.row * ROWS);
        let around_view = frame.view.y + padding / 2 + dock.height;
        let room = (dock.bottom() - screen.y - margin).min(px(MOST_HEIGHT) + dock.height) - around_view;
        frame.view.height = wanted.min(room).max(0);
        let height = around_view + frame.view.height;
        frame.open = Rect::new(x, dock.bottom() - height, width, height);
        frame.dock = dock.moved(-frame.open.x, -frame.open.y);
        frame
    }

    /// The outline while opening, from 0 (only the dock) to 1 (open). Values outside that are fine, for
    /// an animation that bounces.
    pub fn at(&self, progress: f32) -> Rect {
        let between = |a: i32, b: i32| a + ((b - a) as f32 * progress).round() as i32;
        let (a, b) = (self.closed, self.open);
        let (left, right) = (between(a.x, b.x), between(a.right(), b.right()));
        let (top, bottom) = (between(a.y, b.y), between(a.bottom(), b.bottom()));
        Rect::new(left, top, (right - left).max(0), (bottom - top).max(0))
    }

    /// The tile in this column and at this height in the list.
    pub(super) fn tile_at(&self, column: usize, y: i32) -> Rect {
        Rect::new(self.view.x + self.tile.0 * column as i32, y, self.tile.0, self.tile.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 1920, 1080);

    fn around(dock_width: i32) -> Around {
        let dock = Rect::new((1920 - dock_width) / 2, 1008, dock_width, 60);
        Around { dock, screen: SCREEN, icon: 32, scale: 1.0 }
    }

    fn check(around: &Around, frame: &Frame) {
        let whole = Rect::new(0, 0, frame.open.width, frame.open.height);
        assert_eq!(frame.open.bottom(), around.dock.bottom());
        assert!(frame.open.width >= around.dock.width);
        assert_eq!(frame.dock.moved(frame.open.x, frame.open.y), around.dock);
        for part in [frame.search, frame.view, frame.dock] {
            assert!(part.x >= 0 && part.right() <= whole.width, "{part:?} in {whole:?}");
        }
        assert!(frame.search.bottom() <= frame.view.y && frame.view.bottom() <= frame.dock.y);
        assert!(frame.columns >= 1 && frame.tile.0 * frame.columns as i32 <= frame.view.width);
    }

    #[test]
    fn a_small_dock_grows_to_the_stock_size() {
        let around = around(60);
        let frame = Frame::new(&around, |_| 0);
        check(&around, &frame);
        assert_eq!((frame.open.x, frame.open.width), (640, 640));
        assert_eq!(frame.view.height, frame.row * ROWS);
    }

    #[test]
    fn a_wide_dock_keeps_its_width() {
        let around = around(1200);
        let frame = Frame::new(&around, |_| 400);
        check(&around, &frame);
        assert_eq!((frame.open.x, frame.open.width), (around.dock.x, 1200));
        assert!(frame.columns > Frame::new(&self::around(60), |_| 0).columns);
    }

    #[test]
    fn fits_every_screen_scale_and_icon() {
        for screen in [SCREEN, Rect::new(-1366, 200, 1366, 768), Rect::new(0, 0, 800, 600)] {
            for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
                for icon in [16, 32, 96] {
                    for width in [40, 500, screen.width] {
                        let height = ((icon + 28) as f32 * scale) as i32;
                        for x in [screen.x, screen.x + (screen.width - width) / 2, screen.right() - width] {
                            let dock = Rect::new(x, screen.bottom() - 12 - height, width, height);
                            let around = Around { dock, screen, icon, scale };
                            let frame = Frame::new(&around, |_| 5000);
                            check(&around, &frame);
                            assert!(frame.open.x >= screen.x && frame.open.right() <= screen.right());
                            if frame.view.height > 0 {
                                assert!(frame.open.y >= screen.y);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_dock_at_the_side_keeps_the_menu_on_screen() {
        let mut around = around(100);
        around.dock.x = 1800;
        let frame = Frame::new(&around, |_| 0);
        check(&around, &frame);
        assert_eq!(frame.open.right(), 1908);
    }

    #[test]
    fn animates_from_the_dock_to_the_menu() {
        let around = around(200);
        let frame = Frame::new(&around, |_| 300);
        assert_eq!(frame.at(0.0), around.dock);
        assert_eq!(frame.at(1.0), frame.open);
        let half = frame.at(0.5);
        assert_eq!(half.bottom(), around.dock.bottom());
        assert!(half.height > around.dock.height && half.height < frame.open.height);
        assert!(frame.at(1.05).height > frame.open.height);
    }
}
