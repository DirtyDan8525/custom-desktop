//! The tree that describes a look: rows, columns, stacks, text, shapes, pictures, icons, meters
//! and repeats. `parse` reads it from a file. `solve` gives everything its place.

use std::path::PathBuf;

use super::template::{Binding, Template};
use super::theme::{FontToken, Token};

/// Icons the app can draw. A widget can also take an icon name from its data.
pub const ICONS: [&str; 37] = [
    "clear-day",
    "clear-night",
    "partly-cloudy-day",
    "partly-cloudy-night",
    "cloudy",
    "fog",
    "drizzle",
    "rain",
    "sleet",
    "snow",
    "thunder",
    "wind",
    "sunrise",
    "sunset",
    "drop",
    "calendar",
    "clock",
    "music",
    "picture",
    "note",
    "check",
    "play",
    "pause",
    "next",
    "previous",
    "processor",
    "graphics",
    "memory",
    "temperature",
    "battery",
    "charging",
    "headphones",
    "mouse",
    "keyboard",
    "controller",
    "phone",
    "laptop",
];

/// A length: plain units (pixels at 100% scale), or a percentage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Units(f32),
    Percent(f32),
}

impl Length {
    pub const ZERO: Self = Self::Units(0.0);

    pub fn of(self, whole: f32) -> f32 {
        match self {
            Self::Units(units) => units,
            Self::Percent(percent) => whole * percent / 100.0,
        }
    }
}

/// A fixed number, or one that comes from the data.
#[derive(Clone, Debug, PartialEq)]
pub enum Amount {
    Fixed(f32),
    Bound(Binding),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Color {
    Token(Token),
    /// A colour from the data or from a setting, such as the colour of a calendar.
    Bound(Binding),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Radius {
    Theme,
    Length(Length),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    /// Use all the room there is.
    #[default]
    Stretch,
    /// Spread out, with the free room in between.
    Between,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

/// When a part is shown at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct When {
    pub wider_than: Option<f32>,
    pub narrower_than: Option<f32>,
    pub taller_than: Option<f32>,
    pub shorter_than: Option<f32>,
    pub value: Option<Binding>,
    pub is: Option<String>,
    pub not: Option<Binding>,
}

/// What a click can do. The app carries it out. A widget can only name one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Tick or untick the item named by `target`.
    Tick,
    /// Type into this widget's note.
    Edit,
    PlayPause,
    Next,
    Previous,
    /// Write a new task.
    Add,
    /// Show the next picture on top.
    NextPicture,
    /// Choose which pictures to show, where the weather is, or which calendars there are.
    Choose,
}

impl Action {
    /// The word for it, and the data the widget must ask for to be allowed to use it.
    pub const ALL: [(&str, Self, &str); 8] = [
        ("tick", Self::Tick, "tasks"),
        ("edit", Self::Edit, "notes"),
        ("play_pause", Self::PlayPause, "media"),
        ("next", Self::Next, "media"),
        ("previous", Self::Previous, "media"),
        ("add", Self::Add, "tasks"),
        ("next_picture", Self::NextPicture, "pictures"),
        ("choose", Self::Choose, ""),
    ];
}

/// What every part can have.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub when: Option<When>,
    pub grow: f32,
    pub width: Option<Length>,
    pub height: Option<Length>,
    /// Width divided by height.
    pub aspect: Option<f32>,
    /// Left, top, right, bottom.
    pub padding: Option<[Length; 4]>,
    pub fill: Option<Color>,
    pub radius: Option<Radius>,
    pub border: Option<Color>,
    pub border_width: Option<f32>,
    pub shadow: bool,
    pub opacity: Option<Amount>,
    /// Turns without shrinking. For clock hands.
    pub rotation: Option<Amount>,
    /// Turns and shrinks a little, so the corners stay inside.
    pub tilt: f32,
    pub offset: Option<[Length; 2]>,
    /// A different turn and place for each item of a repeat, always the same for the same item.
    pub vary_tilt: f32,
    pub vary_offset: Option<Length>,
    pub action: Option<(Action, Option<Binding>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub style: Style,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Line {
        axis: Axis,
        children: Vec<Node>,
        gap: Length,
        align: Align,
        justify: Align,
    },
    Stack {
        children: Vec<Node>,
        align: Align,
        justify: Align,
    },
    Text(Text),
    Box,
    Circle,
    /// A bar that fills its box from `from` to `to`, both between 0 and 1.
    Bar {
        from: Amount,
        to: Amount,
        color: Color,
        vertical: bool,
    },
    Image {
        source: Source,
        whole: bool,
    },
    Icon {
        name: Template,
        color: Color,
        size: Length,
    },
    /// Moving bars that follow a list of levels.
    Meter(Meter),
    Repeat(Box<Repeat>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: Template,
    /// The largest size wanted. The text gets smaller when its box is small.
    pub size: Length,
    /// Below this the text is cut off with dots instead of getting smaller.
    pub min_size: Length,
    pub weight: u16,
    pub font: FontToken,
    pub color: Color,
    pub align: Align,
    pub valign: Align,
    pub lines: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub levels: Binding,
    pub color: Color,
    /// The least width of one bar. This decides how many there are.
    pub bar: Length,
    pub gap: Length,
    /// Grow from the middle instead of from the bottom.
    pub middle: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A picture in the widget's folder, already checked.
    File(PathBuf),
    Bound(Binding),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Row,
    Column,
    Stack,
    Grid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    pub each: Binding,
    pub flow: Flow,
    pub columns: usize,
    pub gap: Length,
    /// The least room an item needs. This decides how many are shown.
    pub item_min: Length,
    pub item_max: Option<Length>,
    pub most: usize,
    pub item: Node,
}
