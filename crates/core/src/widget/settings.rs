//! The settings a widget offers. The app makes a settings page from this list.

use toml::{Table, Value as Toml};

use super::fields::{Fields, Mistake, number};
use super::theme::{Rgba, Token};
use super::value::Value;

const MAX_TEXT: usize = 200;

/// One line on the settings page.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub id: String,
    pub name: String,
    pub kind: SettingKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    Toggle {
        default: bool,
    },
    Number {
        default: f64,
        minimum: f64,
        maximum: f64,
        step: f64,
    },
    Choice {
        default: String,
        options: Vec<String>,
    },
    Text {
        default: String,
    },
    /// Starts as a theme colour. The person can pick any other one, saved as `#rrggbb`.
    Color {
        default: String,
    },
}

fn is_color(text: &str) -> bool {
    Token::named(text).is_some() || Rgba::parse(text).is_some()
}

/// The saved value if it still makes sense, otherwise the default.
fn checked(setting: &Setting, saved: Option<&Toml>) -> Value {
    let text = saved.and_then(Toml::as_str);
    match &setting.kind {
        SettingKind::Toggle { default } => saved.and_then(Toml::as_bool).unwrap_or(*default).into(),
        SettingKind::Number { default, minimum, maximum, .. } => {
            saved.and_then(number).map_or(*default, |number| number.clamp(*minimum, *maximum)).into()
        }
        SettingKind::Choice { default, options } => {
            text.filter(|text| options.iter().any(|option| option == text)).unwrap_or(default).into()
        }
        SettingKind::Text { default } => {
            text.unwrap_or(default).chars().take(MAX_TEXT).collect::<String>().into()
        }
        SettingKind::Color { default } => text.filter(|text| is_color(text)).unwrap_or(default).into(),
    }
}

pub fn values(settings: &[Setting], saved: &Table) -> Value {
    Value::map(settings.iter().map(|setting| (setting.id.as_str(), checked(setting, saved.get(&setting.id)))))
}

pub fn read(mut fields: Fields) -> Result<Setting, Mistake> {
    let id = fields.id("id")?;
    if id.contains('-') {
        return Err(fields.wrong("id", "use _ instead of -, so that layouts can use it"));
    }
    let name = fields.label("name")?;
    let kinds = ["toggle", "number", "choice", "text", "color"].map(|kind| (kind, kind));
    let kind = fields.choice("type", &kinds)?;
    let kind = match fields.need("type", kind)? {
        "toggle" => {
            let default = fields.read("default", "true or false", Toml::as_bool)?;
            SettingKind::Toggle { default: fields.need("default", default)? }
        }
        "number" => {
            let minimum = fields.number("minimum", -1e6, 1e6)?;
            let minimum = fields.need("minimum", minimum)?;
            let maximum = fields.number("maximum", minimum, 1e6)?;
            let maximum = fields.need("maximum", maximum)?;
            let default = fields.number("default", minimum, maximum)?;
            let step = fields.number("step", 0.001, 1e6)?.unwrap_or(1.0);
            SettingKind::Number { default: fields.need("default", default)?, minimum, maximum, step }
        }
        "choice" => {
            let options = fields.read("options", "a list of 2 to 20 words", |value| {
                let options = value.as_array()?.iter().map(|option| option.as_str().map(str::to_owned));
                options.collect::<Option<Vec<_>>>().filter(|options| (2..=20).contains(&options.len()))
            })?;
            let options = fields.need("options", options)?;
            let default = fields.read("default", "one of the options", |value| {
                value.as_str().filter(|text| options.iter().any(|option| option == text)).map(str::to_owned)
            })?;
            SettingKind::Choice { default: fields.need("default", default)?, options }
        }
        "text" => {
            let default = fields.read("default", "at most 200 letters in quotes", |value| {
                value.as_str().filter(|text| text.chars().count() <= MAX_TEXT).map(str::to_owned)
            })?;
            SettingKind::Text { default: default.unwrap_or_default() }
        }
        _ => {
            let default = fields.read("default", "a theme colour, such as \"accent\"", |value| {
                value.as_str().filter(|text| Token::named(text).is_some()).map(str::to_owned)
            })?;
            SettingKind::Color { default: fields.need("default", default)? }
        }
    };
    fields.finish()?;
    Ok(Setting { id, name, kind })
}
