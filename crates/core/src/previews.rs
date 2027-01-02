//! Where the small pictures of an app's windows go above the dock. `cd_win::previews` shows them.

/// In pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// In pixels, from the top left of the area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub size: Size,
}

/// How big things are. Multiply by the scale of the screen first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// The biggest that one picture can be.
    pub largest: Size,
    /// Very tall and thin windows still get this much room, for the title and the close button.
    pub narrowest: i32,
    pub gap: i32,
    /// The widest that the whole row can be, such as the width of the screen.
    pub room: i32,
    /// When there is no room, pictures shrink down to this height. After that, some are left out.
    pub lowest: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// The whole row.
    pub size: Size,
    /// The cell of each window that fits, in the same order.
    pub cells: Vec<Place>,
    /// The picture in each cell. It has the shape of its window.
    pub pictures: Vec<Place>,
    /// Windows that did not fit, for a "+3".
    pub left_out: usize,
}

/// One row with a cell for each window, all equally high.
pub fn row(windows: &[Size], rules: &Rules) -> Row {
    let (highest, lowest) = (rules.largest.height.max(1), rules.lowest.clamp(1, rules.largest.height.max(1)));
    // At most a few hundred steps, and only when the row opens.
    for height in (lowest..=highest).rev() {
        let row = lay_out(windows, rules, height);
        if row.size.width <= rules.room {
            return row;
        }
    }
    let fits = (1..windows.len())
        .rev()
        .find(|count| lay_out(&windows[..*count], rules, lowest).size.width <= rules.room);
    // One is always shown, even on a tiny screen.
    let count = fits.unwrap_or(1).min(windows.len());
    Row { left_out: windows.len() - count, ..lay_out(&windows[..count], rules, lowest) }
}

fn lay_out(windows: &[Size], rules: &Rules, height: i32) -> Row {
    let widest = (i64::from(rules.largest.width) * i64::from(height) / i64::from(rules.largest.height.max(1)))
        .max(1) as i32;
    let mut row = Row { size: Size { width: 0, height }, ..Row::default() };
    for window in windows {
        let picture = fit(*window, Size { width: widest, height });
        let width = picture.width.max(rules.narrowest.min(widest));
        let x = if row.cells.is_empty() { 0 } else { row.size.width + rules.gap };
        row.cells.push(Place { x, y: 0, size: Size { width, height } });
        row.pictures.push(Place {
            x: x + (width - picture.width) / 2,
            y: (height - picture.height) / 2,
            size: picture,
        });
        row.size.width = x + width;
    }
    row
}

/// The biggest size with the same shape that fits. Small windows are never blown up.
fn fit(window: Size, room: Size) -> Size {
    let (width, height) = (f64::from(window.width.max(1)), f64::from(window.height.max(1)));
    let scale = (f64::from(room.width) / width).min(f64::from(room.height) / height).min(1.0);
    let scaled = |length: f64| ((length * scale).round() as i32).max(1);
    Size { width: scaled(width), height: scaled(height) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: Rules =
        Rules { largest: Size { width: 240, height: 150 }, narrowest: 100, gap: 10, room: 1000, lowest: 60 };
    const WIDE: Size = Size { width: 1920, height: 1080 };

    #[test]
    fn keeps_the_shape_of_each_window() {
        let tall = Size { width: 300, height: 1500 };
        let small = Size { width: 120, height: 50 };
        let row = row(&[WIDE, tall, small], &RULES);
        let sizes: Vec<_> = row.pictures.iter().map(|p| (p.size.width, p.size.height)).collect();
        assert_eq!(sizes, [(240, 135), (30, 150), (120, 50)]);
        let cells: Vec<_> = row.cells.iter().map(|c| (c.x, c.size.width)).collect();
        assert_eq!(cells, [(0, 240), (250, 100), (360, 120)]);
        assert_eq!((row.pictures[1].x, row.pictures[1].y), (285, 0));
        assert_eq!((row.size.width, row.left_out), (480, 0));
    }

    #[test]
    fn shrinks_and_then_leaves_some_out() {
        let shrunk = row(&[WIDE; 7], &RULES);
        assert!(shrunk.size.width <= RULES.room && shrunk.size.height < 150);
        assert_eq!((shrunk.cells.len(), shrunk.left_out), (7, 0));
        let many = row(&[WIDE; 50], &RULES);
        assert!(many.size.width <= RULES.room);
        assert_eq!((many.size.height, many.cells.len() + many.left_out), (60, 50));
        assert!(many.left_out > 0);
    }

    #[test]
    fn strange_input() {
        assert_eq!(row(&[], &RULES).cells.len(), 0);
        let nothing = Rules { largest: Size::default(), narrowest: 0, gap: 0, room: 0, lowest: 0 };
        let row = row(&[Size { width: 0, height: -5 }, WIDE], &nothing);
        assert_eq!((row.cells.len(), row.left_out), (1, 1));
    }
}
