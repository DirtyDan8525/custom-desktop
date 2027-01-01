//! Sizes, boxes and turns.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    pub fn shorter(self) -> f32 {
        self.width.min(self.height)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn size(self) -> Size {
        Size::new(self.width, self.height)
    }

    pub fn center(self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    /// The same box with this much taken off each side.
    pub fn inset(self, left: f32, top: f32, right: f32, bottom: f32) -> Self {
        let width = (self.width - left - right).max(0.0);
        let height = (self.height - top - bottom).max(0.0);
        Self { x: self.x + left.min(self.width), y: self.y + top.min(self.height), width, height }
    }

    /// A box of this size in the middle of this one.
    pub fn centered(self, size: Size) -> Self {
        let (x, y) = self.center();
        Self::new(x - size.width / 2.0, y - size.height / 2.0, size.width, size.height)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }

    pub fn scaled(self, scale: f32) -> Self {
        Self::new(self.x * scale, self.y * scale, self.width * scale, self.height * scale)
    }
}

/// A turn and a move. The numbers are in the order Direct2D uses (`Matrix3x2`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform(pub [f32; 6]);

impl Transform {
    pub const NONE: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// Clockwise, in degrees.
    pub fn turn(degrees: f32, (x, y): (f32, f32)) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self([cos, sin, -sin, cos, x - x * cos + y * sin, y - x * sin - y * cos])
    }

    /// First `self`, then `next`.
    pub fn then(self, next: Self) -> Self {
        let (a, b) = (self.0, next.0);
        let (x, y) = next.apply((a[4], a[5]));
        Self([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            x,
            y,
        ])
    }

    pub fn apply(self, (x, y): (f32, f32)) -> (f32, f32) {
        let m = self.0;
        (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
    }

    /// The point that `apply` would move here. Only for turns and moves, which is all there is.
    pub fn undo(self, (x, y): (f32, f32)) -> (f32, f32) {
        let m = self.0;
        let (x, y) = (x - m[4], y - m[5]);
        (x * m[0] + y * m[1], x * m[2] + y * m[3])
    }

    pub fn scaled(self, scale: f32) -> Self {
        let m = self.0;
        Self([m[0], m[1], m[2], m[3], m[4] * scale, m[5] * scale])
    }

    /// The smallest upright box around a turned one.
    pub fn bounds(self, rect: Rect) -> Rect {
        let corners = [
            (rect.x, rect.y),
            (rect.right(), rect.y),
            (rect.x, rect.bottom()),
            (rect.right(), rect.bottom()),
        ]
        .map(|corner| self.apply(corner));
        let least = |values: [f32; 4]| values.into_iter().fold(f32::INFINITY, f32::min);
        let most = |values: [f32; 4]| values.into_iter().fold(f32::NEG_INFINITY, f32::max);
        let (x, y) = (corners.map(|corner| corner.0), corners.map(|corner| corner.1));
        Rect::new(least(x), least(y), most(x) - least(x), most(y) - least(y))
    }
}

/// How much a box must shrink so that it still fits in its old place after a turn.
pub fn shrink_for_turn(size: Size, degrees: f32) -> f32 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    if size.width <= 0.0 || size.height <= 0.0 {
        return 1.0;
    }
    let width = size.width / (size.width * cos + size.height * sin);
    let height = size.height / (size.width * sin + size.height * cos);
    width.min(height).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.001 && (a.1 - b.1).abs() < 0.001
    }

    #[test]
    fn turns_go_clockwise_around_the_middle() {
        let quarter = Transform::turn(90.0, (10.0, 10.0));
        assert!(close(quarter.apply((10.0, 0.0)), (20.0, 10.0)));
        let half = quarter.then(quarter);
        assert!(close(half.apply((10.0, 0.0)), (10.0, 20.0)));
        let odd = Transform::turn(33.0, (4.0, 9.0));
        assert!(close(odd.undo(odd.apply((7.0, 2.0))), (7.0, 2.0)));
    }

    #[test]
    fn a_tilted_box_fits_after_shrinking() {
        let place = Rect::new(0.0, 0.0, 120.0, 80.0);
        for degrees in [-30.0, 5.0, 45.0, 90.0] {
            let factor = shrink_for_turn(place.size(), degrees);
            let small = place.centered(Size::new(120.0 * factor, 80.0 * factor));
            let bounds = Transform::turn(degrees, place.center()).bounds(small);
            assert!(bounds.x > -0.01 && bounds.right() < 120.01);
            assert!(bounds.y > -0.01 && bounds.bottom() < 80.01);
        }
    }
}
