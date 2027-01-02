//! Desktop widgets: what they look like and where they are. A widget is only a folder with text
//! files, so new ones need no change to the app. It cannot run programs or read files.
//!
//! How to use it: `load_all` reads the folders. `solve` turns a look, a size and the data into a
//! `Scene` to draw. Solve again when `Scene::changed` says so, and use `Scene::wake` to know when
//! the clock matters. `placement` handles dragging, resizing and several screens.
//!
//! docs/widgets.md explains the files themselves.

pub mod builtin;
pub mod contents;
mod desk;
mod fields;
mod files;
mod geometry;
mod icons;
mod layout;
mod manifest;
mod parse;
pub mod placement;
mod scene;
pub mod secrets;
mod settings;
pub mod sight;
mod solve;
mod template;
mod text;
mod theme;
mod value;

pub use desk::{Background, GAP, SIZES, Widgets};
pub use geometry::{Rect, Size, Transform};
pub use icons::{ICON_SIZE, Ink, Shape, Step, icon};
pub use layout::{Action, Align, ICONS, Node};
pub use manifest::{Look, NEEDS, Widget, WidgetError, load, load_all};
pub use scene::{Command, Draw, Hit, Picture, Scene, Use, Wake, meter_bars};
pub use settings::{Setting, SettingKind};
pub use solve::{Env, solve};
pub use text::{Estimate, Font, Measure, TextSize};
pub use theme::{FontToken, Rgba, Theme, Tint, Token};
pub use value::Value;
