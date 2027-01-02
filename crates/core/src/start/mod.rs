//! The Start menu without the drawing: what can be opened, and what the typed text means.
//!
//! Only apps and Windows settings are ever listed. There are no files and no web results.

pub mod field;
pub mod lone_key;
pub mod panel;
pub mod place;
pub mod search;
pub mod settings_pages;
pub mod skip;
pub mod text;
pub mod usage;

/// An installed app, as Windows names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// Windows opens the app when given `shell:AppsFolder\<id>`.
    pub id: String,
}
