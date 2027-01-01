//! Gives every part of a look its place. Nothing here draws or asks Windows for anything: the
//! same size, data and theme always give the same result.

use std::borrow::Cow;
use std::collections::BTreeSet;

use super::geometry::{Rect, Size, Transform, shrink_for_turn};
use super::layout::*;
use super::scene::{Command, Draw, Hit, How, Picture, Scene, Use};
use super::template::{Binding, Template};
use super::text::{Fitted, Font, Measure, fit};
use super::theme::{Rgba, Theme, Token};
use super::value::Value;

/// What a widget is drawn with.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    /// A map with `time`, `weather` and so on.
    pub data: &'a Value,
    /// From `Widget::settings_value`.
    pub settings: &'a Value,
    pub theme: &'a Theme,
    pub hour24: bool,
    /// Any number that stays the same for one widget on the desktop, so that two photo piles do
    /// not lie in the same way.
    pub seed: u64,
}

impl<'a> Env<'a> {
    pub fn look_up(&self, path: &str) -> Option<Cow<'a, Value>> {
        match path.strip_prefix("settings.") {
            Some(rest) => self.settings.at(rest),
            None => self.data.at(path),
        }
    }
}

/// Parts smaller than this are not drawn.
const TOO_SMALL: f32 = 0.5;

struct Solver<'a> {
    env: &'a Env<'a>,
    measure: &'a dyn Measure,
    size: Size,
    scale: f32,
    /// The lists being repeated, and which item we are at.
    items: Vec<(String, usize)>,
    transform: Transform,
    opacity: f32,
    scene: Scene,
}

/// Places everything in a look. `size` is in units: pixels at 100% scale. `scale` is 1.5 on a
/// screen at 150%. The result is in real pixels.
pub fn solve(look: &Node, size: Size, scale: f32, env: &Env, measure: &dyn Measure) -> Scene {
    let scene = Scene {
        width: (size.width * scale).round(),
        height: (size.height * scale).round(),
        commands: vec![],
        hits: vec![],
        uses: BTreeSet::new(),
    };
    let mut solver =
        Solver { env, measure, size, scale, items: vec![], transform: Transform::NONE, opacity: 1.0, scene };
    if solver.shown(look) {
        solver.place(look, Rect::new(0.0, 0.0, size.width, size.height));
    }
    solver.scene
}

/// A number from -1 to 1 that looks random but is always the same for the same input.
fn scatter(seed: u64, index: usize, channel: u64) -> f32 {
    let mut bits = seed
        ^ (index as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ channel.wrapping_mul(0xd1b5_4a32_d192_ed03);
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    bits ^= bits >> 31;
    (bits >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

/// How many items of at least `least` fit next to each other.
fn how_many(room: f32, least: f32, gap: f32) -> usize {
    ((room + gap + 0.01) / (least + gap).max(1.0)).floor().max(0.0) as usize
}

fn along(size: Size, axis: Axis) -> f32 {
    if axis == Axis::Row { size.width } else { size.height }
}

fn across(size: Size, axis: Axis) -> f32 {
    if axis == Axis::Row { size.height } else { size.width }
}

fn oriented(axis: Axis, along: f32, across: f32) -> Size {
    if axis == Axis::Row { Size::new(along, across) } else { Size::new(across, along) }
}

/// Where something of `size` starts in `room`, and how large it gets.
fn aligned(align: Align, room: f32, size: f32, fixed: bool) -> (f32, f32) {
    let size = size.min(room);
    match align {
        Align::Stretch if !fixed => (0.0, room),
        Align::Stretch | Align::Start | Align::Between => (0.0, size),
        Align::Center => ((room - size) / 2.0, size),
        Align::End => (room - size, size),
    }
}

impl<'a> Solver<'a> {
    /// Percentages are of the shorter side of the widget, except for widths and heights.
    fn length(&self, length: Length) -> f32 {
        length.of(self.size.shorter())
    }

    /// Turns `item.title` into `calendar.events.2.title`.
    fn full_path(&self, path: &str) -> String {
        match (self.items.last(), path.strip_prefix("item")) {
            (Some((list, index)), Some(rest)) if rest.is_empty() || rest.starts_with('.') => {
                format!("{list}.{index}{rest}")
            }
            _ => path.to_owned(),
        }
    }

    fn value(&mut self, binding: &Binding, how: How) -> Option<Cow<'a, Value>> {
        if binding.path == "index" {
            return Some(Cow::Owned(Value::Number(self.items.last()?.1 as f64 + 1.0)));
        }
        let path = self.full_path(&binding.path);
        let value = self.env.look_up(&path);
        self.scene.uses.insert(Use { path, how });
        value
    }

    fn words(&mut self, template: &Template) -> String {
        let hour24 = self.env.hour24;
        template.show(|binding| {
            let value = self.value(binding, How::Shown(binding.format.clone()));
            binding.show(value, hour24)
        })
    }

    fn amount(&mut self, amount: &Amount) -> Option<f32> {
        match amount {
            Amount::Fixed(number) => Some(*number),
            Amount::Bound(binding) => {
                self.value(binding, How::Exact).and_then(|value| value.number()).map(|number| number as f32)
            }
        }
    }

    fn color(&mut self, color: &Color) -> Option<Rgba> {
        match color {
            Color::Token(token) => Some(self.env.theme.color(*token)),
            Color::Bound(binding) => {
                let name = self.value(binding, How::Exact);
                match name.as_deref() {
                    Some(Value::Text(text)) => self.env.theme.named(text),
                    _ => None,
                }
            }
        }
    }

    fn shown(&mut self, node: &Node) -> bool {
        if let Some(when) = &node.style.when {
            let Size { width, height } = self.size;
            let fits = when.wider_than.is_none_or(|limit| width > limit)
                && when.narrower_than.is_none_or(|limit| width <= limit)
                && when.taller_than.is_none_or(|limit| height > limit)
                && when.shorter_than.is_none_or(|limit| height <= limit);
            if !fits {
                return false;
            }
            if let Some(binding) = &when.value {
                let yes = match &when.is {
                    Some(wanted) => {
                        let value = self.value(binding, How::Shown(binding.format.clone()));
                        binding.show(value, self.env.hour24) == *wanted
                    }
                    None => self.value(binding, How::YesOrNo).is_some_and(|value| value.is_yes()),
                };
                if !yes {
                    return false;
                }
            }
            if let Some(binding) = &when.not
                && self.value(binding, How::YesOrNo).is_some_and(|value| value.is_yes())
            {
                return false;
            }
        }
        // Text without words takes no room, so a missing subtitle leaves no hole. A note stays,
        // or there would be nothing to click.
        match &node.kind {
            Kind::Text(text) if node.style.action.is_none() => !self.words(&text.text).trim().is_empty(),
            _ => true,
        }
    }

    fn shown_children<'n>(&mut self, children: &'n [Node]) -> Vec<&'n Node> {
        children.iter().filter(|child| self.shown(child)).collect()
    }

    fn padding(&self, style: &Style) -> [f32; 4] {
        style.padding.map_or([0.0; 4], |sides| sides.map(|side| self.length(side)))
    }

    fn fit_text(&self, text: &Text, words: &str, room: Size) -> Option<Fitted> {
        let font = self.font(text, self.length(text.size));
        fit(self.measure, words, &font, self.length(text.min_size).max(6.0), text.lines, room)
    }

    fn font(&self, text: &Text, size: f32) -> Font {
        Font { family: self.env.theme.font(text.font).into(), size: size.max(1.0), weight: text.weight }
    }

    fn aspect(node: &Node) -> Option<f32> {
        node.style.aspect.or(matches!(node.kind, Kind::Circle).then_some(1.0))
    }

    /// How large a part wants to be, and never more than `room`.
    fn natural(&mut self, node: &Node, room: Size) -> Size {
        let style = &node.style;
        let width = style.width.map(|width| width.of(room.width).min(room.width));
        let height = style.height.map(|height| height.of(room.height).min(room.height));
        if let (Some(width), Some(height)) = (width, height) {
            return Size::new(width, height);
        }
        let outer = Size::new(width.unwrap_or(room.width), height.unwrap_or(room.height));
        if let Some(aspect) = Self::aspect(node) {
            let fitted =
                Size::new(outer.width.min(outer.height * aspect), outer.height.min(outer.width / aspect));
            return Size::new(width.unwrap_or(fitted.width), height.unwrap_or(fitted.height));
        }
        let [left, top, right, bottom] = self.padding(style);
        let inner = Size::new((outer.width - left - right).max(0.0), (outer.height - top - bottom).max(0.0));
        let content = self.natural_content(&node.kind, inner);
        Size::new(
            width.unwrap_or((content.width + left + right).min(room.width)),
            height.unwrap_or((content.height + top + bottom).min(room.height)),
        )
    }

    fn natural_content(&mut self, kind: &Kind, room: Size) -> Size {
        match kind {
            Kind::Text(text) => {
                let words = self.words(&text.text);
                self.fit_text(text, &words, room)
                    .map_or(Size::default(), |found| Size::new(found.width, found.height))
            }
            Kind::Icon { size, .. } => {
                let side = self.length(*size).min(room.shorter());
                Size::new(side, side)
            }
            Kind::Box | Kind::Bar { .. } | Kind::Circle => Size::default(),
            Kind::Image { .. } => Size::new(room.shorter(), room.shorter()),
            Kind::Meter(_) => room,
            Kind::Line { axis, children, gap, .. } => {
                let children = self.shown_children(children);
                let gaps = self.length(*gap) * children.len().saturating_sub(1) as f32;
                let (mut length, mut thick) = (gaps, 0f32);
                for child in children {
                    let size = self.natural(child, room);
                    length += along(size, *axis);
                    thick = thick.max(across(size, *axis));
                }
                oriented(*axis, length.min(along(room, *axis)), thick)
            }
            Kind::Stack { children, .. } => {
                let mut all = Size::default();
                for child in self.shown_children(children) {
                    let size = self.natural(child, room);
                    all = Size::new(all.width.max(size.width), all.height.max(size.height));
                }
                all
            }
            Kind::Repeat(repeat) => match repeat.flow {
                Flow::Row | Flow::Column => {
                    let axis = if repeat.flow == Flow::Row { Axis::Row } else { Axis::Column };
                    let (count, _, gap) = self.items_that_fit(repeat, along(room, axis));
                    let item = self.length(repeat.item_max.unwrap_or(repeat.item_min));
                    let length = count as f32 * (item + gap) - if count > 0 { gap } else { 0.0 };
                    oriented(axis, length.min(along(room, axis)), across(room, axis))
                }
                Flow::Stack | Flow::Grid => room,
            },
        }
    }

    /// The number of items shown, the path of the list, and the gap.
    fn items_that_fit(&mut self, repeat: &Repeat, room: f32) -> (usize, String, f32) {
        let length = match self.value(&repeat.each, How::Length).as_deref() {
            Some(Value::List(items)) => items.len(),
            _ => 0,
        };
        let (least, gap) = (self.length(repeat.item_min), self.length(repeat.gap));
        let count = match repeat.flow {
            Flow::Row | Flow::Column => length.min(how_many(room, least, gap)),
            Flow::Stack | Flow::Grid => length,
        };
        (count.min(repeat.most), self.full_path(&repeat.each.path), gap)
    }

    fn draw(&mut self, draw: Draw) {
        if self.opacity > 0.0 {
            let (transform, opacity) = (self.transform.scaled(self.scale), self.opacity);
            self.scene.commands.push(Command { transform, opacity, draw });
        }
    }

    /// Scales to real pixels. Straight edges land on whole pixels, so they stay sharp.
    fn pixels(&self, rect: Rect) -> Rect {
        let scaled = rect.scaled(self.scale);
        if self.transform != Transform::NONE {
            return scaled;
        }
        let (right, bottom) =
            (scaled.right().round().min(self.scene.width), scaled.bottom().round().min(self.scene.height));
        let (x, y) =
            (scaled.x.round().min(right - 1.0).max(0.0), scaled.y.round().min(bottom - 1.0).max(0.0));
        Rect::new(x, y, right - x, bottom - y)
    }

    /// Places a part in a box, with everything in it.
    fn place(&mut self, node: &Node, room: Rect) {
        if room.width < TOO_SMALL || room.height < TOO_SMALL {
            return;
        }
        let style = &node.style;
        let (transform, opacity) = (self.transform, self.opacity);
        let mut rect = room;

        let index = self.items.last().map_or(0, |(_, index)| *index);
        if let Some(most) = style.vary_offset {
            // Make room first, so that the part stays inside after it moves.
            let most = self.length(most).min(rect.size().shorter() / 4.0);
            rect = rect.inset(most, most, most, most);
            rect.x += most * scatter(self.env.seed, index, 1);
            rect.y += most * scatter(self.env.seed, index, 2);
        }
        if let Some([x, y]) = style.offset {
            rect.x += self.length(x);
            rect.y += self.length(y);
        }
        if let Some(aspect) = Self::aspect(node) {
            let width = rect.width.min(rect.height * aspect);
            rect = rect.centered(Size::new(width, width / aspect));
        }
        let steepest = style.tilt.abs() + style.vary_tilt;
        if steepest > 0.0 {
            // All items shrink the same, so a pile has photos of one size.
            let factor = shrink_for_turn(rect.size(), steepest.min(90.0));
            rect = rect.centered(Size::new(rect.width * factor, rect.height * factor));
            // Neighbours lean to opposite sides, which looks more like a loose pile.
            let side = if index.is_multiple_of(2) { -1.0 } else { 1.0 };
            let lean = side * (0.65 + 0.35 * scatter(self.env.seed, index, 0));
            self.transform =
                Transform::turn(style.tilt + style.vary_tilt * lean, rect.center()).then(self.transform);
        }
        if let Some(turn) = style.rotation.as_ref().and_then(|amount| self.amount(amount)) {
            self.transform = Transform::turn(turn, rect.center()).then(self.transform);
        }
        if let Some(part) = style.opacity.as_ref().and_then(|amount| self.amount(amount)) {
            self.opacity *= part.clamp(0.0, 1.0);
        }
        self.place_here(node, rect);
        (self.transform, self.opacity) = (transform, opacity);
    }

    fn place_here(&mut self, node: &Node, rect: Rect) {
        let style = &node.style;
        let half = rect.size().shorter() / 2.0;
        let radius = match style.radius {
            _ if matches!(node.kind, Kind::Circle) => half,
            None => 0.0,
            // Not too round on a tiny widget, or the corners would cut into what is inside.
            Some(Radius::Theme) => self.env.theme.radius.min(half * 0.6),
            // A percentage is of this part, so 50% is always fully round.
            Some(Radius::Length(length)) => length.of(half * 2.0).min(half),
        };
        let (pixels, round) = (self.pixels(rect), radius * self.scale);
        if style.shadow {
            let blur = (rect.size().shorter() * 0.06).clamp(2.0, 16.0) * self.scale;
            let color = self.env.theme.color(Token::Shadow);
            self.draw(Draw::Shadow { rect: pixels, radius: round, blur, color });
        }
        match &style.fill {
            Some(Color::Token(Token::Glass)) => {
                let tint = self.env.theme.color(Token::Glass);
                self.draw(Draw::Glass { rect: pixels, radius: round, tint });
            }
            Some(fill) => {
                if let Some(color) = self.color(fill) {
                    self.draw(Draw::Fill { rect: pixels, radius: round, color });
                }
            }
            None => {}
        }
        if let Some((action, target)) = &style.action {
            let target = target.as_ref().map(|target| {
                let value = self.value(target, How::Shown(target.format.clone()));
                target.show(value, self.env.hour24)
            });
            let transform = self.transform.scaled(self.scale);
            let target = target.unwrap_or_default();
            self.scene.hits.push(Hit { transform, rect: pixels, action: *action, target });
        }
        let [left, top, right, bottom] = self.padding(style);
        let inner = rect.inset(left, top, right, bottom);
        if inner.width >= TOO_SMALL && inner.height >= TOO_SMALL {
            let inner_radius = (radius - left.min(top).min(right).min(bottom)).max(0.0);
            self.content(&node.kind, inner, inner_radius);
        }
        if let Some(color) = style.border.as_ref().and_then(|color| self.color(color)) {
            let width = (style.border_width.unwrap_or(1.0) * self.scale).max(1.0);
            self.draw(Draw::Border { rect: pixels, radius: round, width, color });
        }
    }

    fn content(&mut self, kind: &Kind, inner: Rect, radius: f32) {
        match kind {
            Kind::Box | Kind::Circle => {}
            Kind::Text(text) => self.place_text(text, inner),
            Kind::Bar { from, to, color, vertical } => {
                let (Some(from), Some(to)) = (self.amount(from), self.amount(to)) else { return };
                let (from, to) = (from.clamp(0.0, 1.0), to.clamp(0.0, 1.0));
                let (start, length) = (from.min(to), (to - from).abs());
                let bar = if *vertical {
                    // Upright bars fill from the bottom.
                    Rect {
                        y: inner.y + inner.height * (1.0 - start - length),
                        height: inner.height * length,
                        ..inner
                    }
                } else {
                    Rect { x: inner.x + inner.width * start, width: inner.width * length, ..inner }
                };
                let radius = radius.min(bar.size().shorter() / 2.0) * self.scale;
                if let Some(color) = self.color(color)
                    && bar.width >= TOO_SMALL
                    && bar.height >= TOO_SMALL
                {
                    self.draw(Draw::Fill { rect: self.pixels(bar), radius, color });
                }
            }
            Kind::Image { source, whole } => {
                let image = match source {
                    Source::File(path) => Picture::File(path.clone()),
                    Source::Bound(binding) => match self.value(binding, How::Exact).as_deref() {
                        Some(Value::Image(name)) => Picture::Shared(name.clone()),
                        _ => return,
                    },
                };
                let (rect, radius) = (self.pixels(inner), radius * self.scale);
                self.draw(Draw::Image { rect, radius, image, whole: *whole });
            }
            Kind::Icon { name, color, size } => {
                let name = self.words(name);
                let side = self.length(*size).min(inner.size().shorter());
                if let Some(color) = self.color(color)
                    && !name.is_empty()
                {
                    let rect = self.pixels(inner.centered(Size::new(side, side)));
                    self.draw(Draw::Icon { rect, name, color });
                }
            }
            Kind::Meter(meter) => {
                let (bar, gap) = (self.length(meter.bar).max(1.0), self.length(meter.gap));
                let bars = how_many(inner.width, bar, gap).clamp(1, 256);
                let levels = self.full_path(&meter.levels.path);
                if let Some(color) = self.color(&meter.color) {
                    let (rect, gap, middle) = (self.pixels(inner), gap * self.scale, meter.middle);
                    self.draw(Draw::Meter { rect, levels, bars, gap, middle, color });
                }
            }
            Kind::Stack { children, align, justify } => {
                for child in self.shown_children(children) {
                    let size = self.natural(child, inner.size());
                    let (x, width) = aligned(*align, inner.width, size.width, child.style.width.is_some());
                    let (y, height) =
                        aligned(*justify, inner.height, size.height, child.style.height.is_some());
                    self.place(child, Rect::new(inner.x + x, inner.y + y, width, height));
                }
            }
            Kind::Line { axis, children, gap, align, justify } => {
                let children = self.shown_children(children);
                self.place_line(*axis, &children, self.length(*gap), *align, *justify, inner);
            }
            Kind::Repeat(repeat) => self.place_items(repeat, inner),
        }
    }

    fn place_text(&mut self, text: &Text, inner: Rect) {
        let words = self.words(&text.text);
        let Some(found) = self.fit_text(text, &words, inner.size()).filter(|_| !words.is_empty()) else {
            return;
        };
        let (y, height) = aligned(text.valign, inner.height, found.height, true);
        let rect = Rect { y: inner.y + y, height, ..inner }.scaled(self.scale);
        let font = self.font(text, found.font_size * self.scale);
        let lines = if text.lines > 1 { found.lines } else { 1 };
        if let Some(color) = self.color(&text.color) {
            self.draw(Draw::Text {
                rect,
                text: words,
                font,
                color,
                align: text.align,
                lines,
                cut: found.cut,
            });
        }
    }

    fn place_line(
        &mut self,
        axis: Axis,
        children: &[&Node],
        gap: f32,
        align: Align,
        justify: Align,
        inner: Rect,
    ) {
        if children.is_empty() {
            return;
        }
        let room = along(inner.size(), axis);
        let between = (children.len() - 1) as f32;
        let gap = if between > 0.0 { gap.min(room / between / 2.0) } else { 0.0 };
        let free = (room - gap * between).max(0.0);
        let sizes: Vec<Size> = children.iter().map(|child| self.natural(child, inner.size())).collect();

        // First the parts that do not grow. They shrink together when there is too little room.
        let grows: f32 = children.iter().map(|child| child.style.grow).sum();
        let wanted: f32 = children
            .iter()
            .zip(&sizes)
            .filter(|(child, _)| child.style.grow == 0.0)
            .map(|(_, size)| along(*size, axis))
            .sum();
        let squeeze = if wanted > free { free / wanted } else { 1.0 };
        let left = (free - wanted * squeeze).max(0.0);
        let (mut at, mut gap) = (0.0, gap);
        if grows == 0.0 {
            match justify {
                Align::Center => at = left / 2.0,
                Align::End => at = left,
                Align::Between if between > 0.0 => gap += left / between,
                _ => {}
            }
        }
        for (child, size) in children.iter().zip(sizes) {
            let length = if child.style.grow > 0.0 {
                left * child.style.grow / grows
            } else {
                along(size, axis) * squeeze
            };
            let fixed = if axis == Axis::Row { child.style.height } else { child.style.width };
            let (side, thick) =
                aligned(align, across(inner.size(), axis), across(size, axis), fixed.is_some());
            let rect = match axis {
                Axis::Row => Rect::new(inner.x + at, inner.y + side, length, thick),
                Axis::Column => Rect::new(inner.x + side, inner.y + at, thick, length),
            };
            self.place(child, rect);
            at += length + gap;
        }
    }

    fn place_items(&mut self, repeat: &Repeat, inner: Rect) {
        let axis = if repeat.flow == Flow::Row { Axis::Row } else { Axis::Column };
        let (count, list, gap) = self.items_that_fit(repeat, along(inner.size(), axis));
        if count == 0 {
            return;
        }
        let gaps = |count: usize| gap * (count - 1) as f32;
        let most = repeat.item_max.map_or(f32::INFINITY, |most| self.length(most));
        let places: Vec<Rect> = match repeat.flow {
            Flow::Row | Flow::Column => {
                let length = ((along(inner.size(), axis) - gaps(count)) / count as f32).min(most);
                let place = |index: usize| {
                    let at = index as f32 * (length + gap);
                    match axis {
                        Axis::Row => Rect { x: inner.x + at, width: length, ..inner },
                        Axis::Column => Rect { y: inner.y + at, height: length, ..inner },
                    }
                };
                (0..count).map(place).collect()
            }
            Flow::Stack => vec![inner; count],
            Flow::Grid => {
                let columns = repeat.columns;
                let rows = count.div_ceil(columns);
                let width = ((inner.width - gaps(columns)) / columns as f32).max(0.0);
                let height = ((inner.height - gaps(rows)) / rows as f32).max(0.0);
                let place = |index: usize| {
                    let (column, row) = ((index % columns) as f32, (index / columns) as f32);
                    Rect::new(inner.x + column * (width + gap), inner.y + row * (height + gap), width, height)
                };
                (0..count).map(place).collect()
            }
        };
        let mut items: Vec<(usize, Rect)> = places.into_iter().enumerate().collect();
        if repeat.flow == Flow::Stack {
            // The first picture belongs on top, so it is drawn last.
            items.reverse();
        }
        for (index, rect) in items {
            self.items.push((list.clone(), index));
            if self.shown(&repeat.item) {
                self.place(&repeat.item, rect);
            }
            self.items.pop();
        }
    }
}
