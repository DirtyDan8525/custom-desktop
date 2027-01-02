//! What comes out of the solver: a list of things to draw, in order, in real pixels.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::desk::Background;
use super::geometry::{Rect, Transform};
use super::layout::{Action, Align};
use super::solve::Env;
use super::template::{Format, Piece};
use super::text::Font;
use super::theme::Rgba;
use super::value::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub commands: Vec<Command>,
    /// Places that can be clicked. The last one is on top.
    pub hits: Vec<Hit>,
    /// Every value that this drawing depends on.
    pub uses: BTreeSet<Use>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub transform: Transform,
    pub opacity: f32,
    pub draw: Draw,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    Shadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Rgba,
    },
    /// Blurs what is behind the widget, then adds the tint.
    Glass {
        rect: Rect,
        radius: f32,
        tint: Rgba,
    },
    Fill {
        rect: Rect,
        radius: f32,
        color: Rgba,
    },
    /// Drawn inside the edge of the box.
    Border {
        rect: Rect,
        radius: f32,
        width: f32,
        color: Rgba,
    },
    Text {
        rect: Rect,
        text: String,
        font: Font,
        color: Rgba,
        align: Align,
        /// Wrap after this many lines. 1 means no wrapping.
        lines: usize,
        /// End with dots, since not all of it fits.
        cut: bool,
    },
    Image {
        rect: Rect,
        radius: f32,
        image: Picture,
        /// Show all of it, instead of filling the box and losing the edges.
        whole: bool,
    },
    Icon {
        rect: Rect,
        name: String,
        color: Rgba,
    },
    /// Moving bars. Draw these on their own, as often as new levels arrive, and only while there
    /// is sound. `meter_bars` gives the boxes. The rest of the widget does not change.
    Meter {
        rect: Rect,
        /// Where the levels are, such as `sound.levels`.
        levels: String,
        bars: usize,
        gap: f32,
        middle: bool,
        color: Rgba,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    /// Inside the widget's folder.
    File(PathBuf),
    /// A picture the app handed out as `Value::Image`.
    Shared(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub transform: Transform,
    pub rect: Rect,
    pub action: Action,
    /// Which item to tick. Empty for the other actions.
    pub target: String,
}

/// A value that was looked at, and what was done with it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Use {
    pub path: String,
    pub how: How,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum How {
    Shown(Format),
    Exact,
    YesOrNo,
    Length,
}

/// How often the clock alone makes a widget change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wake {
    Never,
    Day,
    Minute,
    Second,
}

impl Wake {
    fn of(part: &Use) -> Self {
        let Some(rest) = part.path.strip_prefix("time") else { return Self::Never };
        match (rest, &part.how) {
            ("", How::Shown(Format::Time(pieces))) => {
                let has = |wanted: &[char]| {
                    pieces
                        .iter()
                        .any(|piece| matches!(piece, Piece::Letters(letter, _) if wanted.contains(letter)))
                };
                match () {
                    () if has(&['s']) => Self::Second,
                    () if has(&['h', 'H', 'm', 't']) => Self::Minute,
                    () => Self::Day,
                }
            }
            ("", How::Shown(_)) => Self::Minute,
            ("", How::YesOrNo | How::Length) => Self::Never,
            ("" | ".second" | ".second_angle", _) => Self::Second,
            (".day" | ".month" | ".year", _) => Self::Day,
            _ if rest.starts_with('.') => Self::Minute,
            _ => Self::Never,
        }
    }

    /// Milliseconds until the next change. `second` is how far into the day it is now, in
    /// local time, with the milliseconds after the point.
    pub fn wait(self, second: f64) -> Option<u64> {
        let step = match self {
            Self::Never => return None,
            Self::Day => 86_400.0,
            Self::Minute => 60.0,
            Self::Second => 1.0,
        };
        Some((((step - second.rem_euclid(step)) * 1000.0).ceil() as u64).max(1))
    }
}

impl Scene {
    /// How often the clock alone makes this drawing change.
    pub fn wake(&self) -> Wake {
        self.uses.iter().map(Wake::of).max().unwrap_or(Wake::Never)
    }

    /// Whether new data would change this drawing. When not, there is no need to solve again.
    /// Call it with the same settings, or solve again when those change.
    pub fn changed(&self, old: &Env, new: &Env) -> bool {
        self.uses.iter().any(|part| part.seen(old) != part.seen(new))
    }

    /// Whether there is anything that moves with the sound.
    pub fn has_meter(&self) -> bool {
        self.commands.iter().any(|command| matches!(command.draw, Draw::Meter { .. }))
    }

    /// Changes what the widget stands on. Only its largest piece of glass counts.
    pub fn set_background(&mut self, background: Background) {
        let glass = self.commands.iter().position(|command| matches!(command.draw, Draw::Glass { .. }));
        let Some(at) = glass else { return };
        let Draw::Glass { rect, radius, tint } = self.commands[at].draw else { return };
        match background {
            Background::Glass => {}
            Background::Plain => {
                let color = Rgba { alpha: tint.alpha.max(235), ..tint };
                self.commands[at].draw = Draw::Fill { rect, radius, color };
            }
            Background::None => {
                self.commands.remove(at);
                // The line around the glass goes with it.
                self.commands.retain(
                    |command| !matches!(command.draw, Draw::Border { rect: other, .. } if other == rect),
                );
            }
        }
    }

    /// Whether it is drawn straight on the wallpaper, so that it needs a soft shadow to be seen on
    /// a bright one.
    pub fn is_bare(&self) -> bool {
        !self.commands.iter().any(|command| matches!(command.draw, Draw::Glass { .. } | Draw::Shadow { .. }))
    }

    /// What a click at this spot does.
    pub fn hit(&self, x: f32, y: f32) -> Option<&Hit> {
        self.hits.iter().rev().find(|hit| {
            let (x, y) = hit.transform.undo((x, y));
            let rect = hit.rect;
            (rect.x..rect.right()).contains(&x) && (rect.y..rect.bottom()).contains(&y)
        })
    }
}

impl Use {
    fn seen(&self, env: &Env) -> Value {
        let Some(value) = env.look_up(&self.path) else { return Value::Nothing };
        match &self.how {
            How::Shown(format) => format.show(&value, env.hour24).into(),
            How::Exact => value.into_owned(),
            How::YesOrNo => value.is_yes().into(),
            How::Length => match value.as_ref() {
                Value::List(items) => (items.len() as f64).into(),
                _ => Value::Nothing,
            },
        }
    }
}

/// The boxes of a meter for the newest levels, each from 0 to 1. Works with any number of levels:
/// each bar shows the loudest one in its part of the list.
pub fn meter_bars(rect: Rect, bars: usize, gap: f32, middle: bool, levels: &[f32]) -> Vec<Rect> {
    let bars = bars.max(1);
    let width = ((rect.width - gap * (bars - 1) as f32) / bars as f32).max(0.0);
    let bar = |at: usize| {
        let from = at * levels.len() / bars;
        let to = ((at + 1) * levels.len() / bars).max(from + 1).min(levels.len());
        let level = levels.get(from..to).unwrap_or_default().iter().copied().fold(0.0, f32::max).min(1.0);
        // A silent bar is still a dot, so the shape stays visible.
        let height = (rect.height * level).max(width.min(rect.height));
        let free = rect.height - height;
        let top = if middle { free / 2.0 } else { free };
        Rect::new(rect.x + at as f32 * (width + gap), rect.y + top, width, height)
    };
    (0..bars).map(bar).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_the_next_change() {
        assert_eq!(Wake::Minute.wait(3600.0), Some(60_000));
        assert_eq!(Wake::Minute.wait(59.75), Some(250));
        assert_eq!(Wake::Second.wait(10.5), Some(500));
        assert_eq!(Wake::Never.wait(1.0), None);
    }

    #[test]
    fn what_it_stands_on() {
        let command = |draw| Command { transform: Transform::NONE, opacity: 1.0, draw };
        let (rect, color) = (Rect::new(0.0, 0.0, 9.0, 9.0), Rgba::new(1, 2, 3));
        let glass = command(Draw::Glass { rect, radius: 3.0, tint: color.with_strength(0.4) });
        let border = command(Draw::Border { rect, radius: 3.0, width: 1.0, color });
        let scene = Scene { commands: vec![glass, border], ..Scene::default() };
        let on = |background| {
            let mut scene = scene.clone();
            scene.set_background(background);
            scene
        };
        assert_eq!(on(Background::Glass), scene);
        assert!(!scene.is_bare());
        assert!(matches!(on(Background::Plain).commands[0].draw, Draw::Fill { radius: 3.0, .. }));
        assert!(on(Background::None).commands.is_empty() && on(Background::None).is_bare());
    }

    #[test]
    fn meters_work_with_any_number_of_levels() {
        let rect = Rect::new(10.0, 0.0, 100.0, 50.0);
        for levels in [&[][..], &[0.5], &[0.0, 2.0, f32::NAN], &[0.3; 64]] {
            let bars = meter_bars(rect, 8, 2.0, true, levels);
            assert_eq!(bars.len(), 8);
            for bar in bars {
                assert!(bar.x >= 9.99 && bar.right() <= 110.01 && bar.y >= 0.0 && bar.bottom() <= 50.01);
            }
        }
        assert_eq!(meter_bars(rect, 2, 0.0, false, &[1.0, 0.0])[0].height, 50.0);
    }
}
