//! Reads a layout file and checks every part of it.

use toml::Value as Toml;

use super::fields::{Fields, Mistake, number};
use super::files;
use super::layout::*;
use super::template::{Binding, Template};
use super::theme::{FontToken, Token};

const MAX_DEPTH: usize = 20;
const MAX_NODES: usize = 500;

/// What the file is checked against.
pub struct Checks<'a> {
    pub folder: &'a std::path::Path,
    pub needs: &'a [String],
    pub settings: &'a [&'a str],
    pub nodes: usize,
}

const LENGTH: &str = "a length, such as 12 or \"10%\"";

const ALIGN: [(&str, Align); 4] =
    [("start", Align::Start), ("center", Align::Center), ("end", Align::End), ("stretch", Align::Stretch)];
const JUSTIFY: [(&str, Align); 4] =
    [("start", Align::Start), ("center", Align::Center), ("end", Align::End), ("between", Align::Between)];

fn signed_length(value: &Toml) -> Option<Length> {
    if let Some(units) = number(value) {
        return (units.abs() <= 4000.0).then_some(Length::Units(units as f32));
    }
    let percent: f32 = value.as_str()?.strip_suffix('%')?.trim().parse().ok()?;
    (percent.abs() <= 400.0).then_some(Length::Percent(percent))
}

fn length(value: &Toml) -> Option<Length> {
    signed_length(value).filter(|length| length.of(1.0) >= 0.0)
}

fn padding(value: &Toml) -> Option<[Length; 4]> {
    let Some(list) = value.as_array() else { return length(value).map(|all| [all; 4]) };
    match list.iter().map(length).collect::<Option<Vec<_>>>()?.as_slice() {
        [sides, ends] => Some([*sides, *ends, *sides, *ends]),
        [left, top, right, bottom] => Some([*left, *top, *right, *bottom]),
        _ => None,
    }
}

impl Checks<'_> {
    fn binding(&self, fields: &Fields, name: &str, binding: &Binding, repeated: bool) -> Result<(), Mistake> {
        let source = binding.source();
        let problem = match source {
            "item" | "index" if repeated => return Ok(()),
            "item" | "index" => format!("\"{source}\" only works inside a repeat"),
            "settings" => {
                let id = binding.path.strip_prefix("settings.").unwrap_or_default();
                if self.settings.contains(&id) {
                    return Ok(());
                }
                format!("widget.toml has no setting \"{id}\"")
            }
            _ if self.needs.iter().any(|need| need == source) => return Ok(()),
            _ => format!("uses \"{source}\", but widget.toml does not list it in needs"),
        };
        Err(fields.wrong(name, problem))
    }

    fn template(
        &self,
        fields: &mut Fields,
        name: &'static str,
        repeated: bool,
    ) -> Result<Option<Template>, Mistake> {
        let Some(text) = fields.text(name)? else { return Ok(None) };
        let template = Template::parse(&text).map_err(|message| fields.wrong(name, message))?;
        for binding in template.bindings() {
            self.binding(fields, name, binding, repeated)?;
        }
        Ok(Some(template))
    }

    fn bound(
        &self,
        fields: &mut Fields,
        name: &'static str,
        repeated: bool,
    ) -> Result<Option<Binding>, Mistake> {
        let Some(template) = self.template(fields, name, repeated)? else { return Ok(None) };
        let binding = template.only_binding().cloned();
        binding.map(Some).ok_or_else(|| fields.wrong(name, "expected one value, such as \"{weather.icon}\""))
    }

    fn amount(
        &self,
        fields: &mut Fields,
        name: &'static str,
        (from, to): (f64, f64),
        repeated: bool,
    ) -> Result<Option<Amount>, Mistake> {
        let expected = format!("a number from {from} to {to}, or a value such as \"{{media.progress}}\"");
        let read = fields.read(name, &expected, |value| match value {
            Toml::String(text) => Some(Amount::Bound(Template::parse(text).ok()?.only_binding()?.clone())),
            _ => number(value).filter(|n| (from..=to).contains(n)).map(|n| Amount::Fixed(n as f32)),
        })?;
        if let Some(Amount::Bound(binding)) = &read {
            self.binding(fields, name, binding, repeated)?;
        }
        Ok(read)
    }

    fn color(
        &self,
        fields: &mut Fields,
        name: &'static str,
        repeated: bool,
    ) -> Result<Option<Color>, Mistake> {
        // No fixed colours, so that every widget follows the theme and its tint.
        let names: Vec<_> = Token::ALL.iter().map(|token| token.name()).collect();
        let expected = format!("a theme colour ({}) or a value such as \"{{item.color}}\"", names.join(", "));
        let read = fields.read(name, &expected, |value| {
            let text = value.as_str()?;
            if text.contains('{') {
                return Some(Color::Bound(Template::parse(text).ok()?.only_binding()?.clone()));
            }
            Token::named(text).map(Color::Token)
        })?;
        if let Some(Color::Bound(binding)) = &read {
            self.binding(fields, name, binding, repeated)?;
        }
        Ok(read)
    }

    fn when(&self, mut fields: Fields, repeated: bool) -> Result<When, Mistake> {
        let mut size = |name| Ok::<_, Mistake>(fields.number(name, 0.0, 4000.0)?.map(|number| number as f32));
        let mut when = When {
            wider_than: size("wider_than")?,
            narrower_than: size("narrower_than")?,
            taller_than: size("taller_than")?,
            shorter_than: size("shorter_than")?,
            ..When::default()
        };
        when.value = self.bound(&mut fields, "value", repeated)?;
        when.is = fields.text("is")?;
        when.not = self.bound(&mut fields, "not", repeated)?;
        if when.is.is_some() && when.value.is_none() {
            return Err(fields.wrong("is", "needs a value to compare with"));
        }
        fields.finish()?;
        Ok(when)
    }

    fn action(
        &self,
        fields: &mut Fields,
        repeated: bool,
    ) -> Result<Option<(Action, Option<Binding>)>, Mistake> {
        let action = fields.choice("action", &Action::ALL.map(|(word, action, _)| (word, action)))?;
        let target = self.bound(fields, "target", repeated)?;
        let Some(action) = action else {
            return if target.is_some() { Err(fields.wrong("target", "needs an action")) } else { Ok(None) };
        };
        let need = Action::ALL.iter().find(|(_, other, _)| *other == action).map_or("", |(.., need)| need);
        if !need.is_empty() && !self.needs.iter().any(|other| other == need) {
            return Err(fields.wrong("action", format!("only works with \"{need}\" in needs in widget.toml")));
        }
        if (action == Action::Tick) != target.is_some() {
            return Err(fields.wrong("target", "goes with \"tick\", and says which item to tick"));
        }
        Ok(Some((action, target)))
    }

    fn style(&self, fields: &mut Fields, repeated: bool) -> Result<Style, Mistake> {
        let when = fields.table("when")?.map(|table| self.when(table, repeated)).transpose()?;
        Ok(Style {
            when,
            grow: fields.number("grow", 0.0, 100.0)?.unwrap_or(0.0) as f32,
            width: fields.read("width", LENGTH, length)?,
            height: fields.read("height", LENGTH, length)?,
            aspect: fields.number("aspect", 0.1, 10.0)?.map(|number| number as f32),
            padding: fields.read("padding", "a length, or a list of 2 or 4 lengths", padding)?,
            fill: self.color(fields, "fill", repeated)?,
            radius: fields.read("radius", "a length or \"theme\"", |value| match value.as_str() {
                Some("theme") => Some(Radius::Theme),
                _ => length(value).map(Radius::Length),
            })?,
            border: self.color(fields, "border", repeated)?,
            border_width: fields.number("border_width", 0.5, 20.0)?.map(|number| number as f32),
            shadow: fields.flag("shadow")?,
            opacity: self.amount(fields, "opacity", (0.0, 1.0), repeated)?,
            rotation: self.amount(fields, "rotation", (-360.0, 360.0), repeated)?,
            tilt: fields.number("tilt", -45.0, 45.0)?.unwrap_or(0.0) as f32,
            offset: fields.read("offset", "two lengths, such as [4, \"-10%\"]", |value| {
                match value.as_array()?.as_slice() {
                    [x, y] => Some([signed_length(x)?, signed_length(y)?]),
                    _ => None,
                }
            })?,
            vary_tilt: fields.number("vary_tilt", 0.0, 45.0)?.unwrap_or(0.0) as f32,
            vary_offset: fields.read("vary_offset", LENGTH, length)?,
            action: self.action(fields, repeated)?,
        })
    }

    fn children(&mut self, fields: &mut Fields, depth: usize, repeated: bool) -> Result<Vec<Node>, Mistake> {
        fields.tables("children")?.into_iter().map(|child| self.node(child, depth + 1, repeated)).collect()
    }

    /// Reads one part and everything in it.
    pub fn node(&mut self, mut fields: Fields, depth: usize, repeated: bool) -> Result<Node, Mistake> {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            let message = format!("is too much: at most {MAX_NODES} parts, {MAX_DEPTH} deep");
            return Err(fields.wrong("", message));
        }
        let kinds = ["row", "column", "stack", "text", "shape", "image", "icon", "meter", "repeat"];
        let kind = fields.choice("type", &kinds.map(|kind| (kind, kind)))?;
        let kind = fields.need("type", kind)?;
        let style = self.style(&mut fields, repeated)?;
        let gap = |fields: &mut Fields| Ok(fields.read("gap", LENGTH, length)?.unwrap_or(Length::ZERO));
        let kind = match kind {
            "row" | "column" => Kind::Line {
                axis: if kind == "row" { Axis::Row } else { Axis::Column },
                gap: gap(&mut fields)?,
                align: fields.choice("align", &ALIGN)?.unwrap_or_default(),
                justify: fields.choice("justify", &JUSTIFY)?.unwrap_or(Align::Start),
                children: self.children(&mut fields, depth, repeated)?,
            },
            "stack" => Kind::Stack {
                align: fields.choice("align", &ALIGN)?.unwrap_or_default(),
                justify: fields.choice("justify", &ALIGN)?.unwrap_or_default(),
                children: self.children(&mut fields, depth, repeated)?,
            },
            "text" => Kind::Text(self.text(&mut fields, repeated)?),
            "shape" => self.shape(&mut fields, repeated)?,
            "image" => Kind::Image {
                source: self.source(&mut fields, repeated)?,
                whole: fields.choice("fit", &[("cover", false), ("contain", true)])?.unwrap_or(false),
            },
            "icon" => self.icon(&mut fields, repeated)?,
            "meter" => {
                let levels = self.bound(&mut fields, "levels", repeated)?;
                Kind::Meter(Meter {
                    levels: fields.need("levels", levels)?,
                    color: self.color(&mut fields, "color", repeated)?.unwrap_or(Color::Token(Token::Accent)),
                    bar: fields.read("bar", LENGTH, length)?.unwrap_or(Length::Units(6.0)),
                    gap: fields.read("gap", LENGTH, length)?.unwrap_or(Length::Units(3.0)),
                    middle: fields.flag("middle")?,
                })
            }
            _ => Kind::Repeat(Box::new(self.repeat(&mut fields, depth, repeated)?)),
        };
        fields.finish()?;
        Ok(Node { style, kind })
    }

    fn text(&self, fields: &mut Fields, repeated: bool) -> Result<Text, Mistake> {
        let text = self.template(fields, "text", repeated)?;
        Ok(Text {
            text: fields.need("text", text)?,
            size: fields.read("size", LENGTH, length)?.unwrap_or(Length::Units(14.0)),
            min_size: fields.read("min_size", LENGTH, length)?.unwrap_or(Length::Units(9.0)),
            weight: fields.number("weight", 100.0, 900.0)?.unwrap_or(400.0) as u16,
            font: fields.choice("font", &FontToken::ALL)?.unwrap_or(FontToken::Body),
            color: self.color(fields, "color", repeated)?.unwrap_or(Color::Token(Token::Text)),
            align: fields.choice("align", &ALIGN[..3])?.unwrap_or(Align::Start),
            valign: fields.choice("valign", &ALIGN[..3])?.unwrap_or(Align::Center),
            lines: fields.number("lines", 1.0, 200.0)?.unwrap_or(1.0) as usize,
        })
    }

    fn icon(&self, fields: &mut Fields, repeated: bool) -> Result<Kind, Mistake> {
        let name = self.template(fields, "icon", repeated)?;
        let name = fields.need("icon", name)?;
        let fixed = name.bindings().next().is_none();
        if fixed && !ICONS.contains(&name.show(|_| String::new()).as_str()) {
            return Err(fields.wrong("icon", format!("expected one of: {}", ICONS.join(", "))));
        }
        Ok(Kind::Icon {
            name,
            color: self.color(fields, "color", repeated)?.unwrap_or(Color::Token(Token::Text)),
            size: fields.read("size", LENGTH, length)?.unwrap_or(Length::Units(24.0)),
        })
    }

    fn shape(&self, fields: &mut Fields, repeated: bool) -> Result<Kind, Mistake> {
        let shape = fields.choice("shape", &[("box", 0), ("circle", 1), ("bar", 2)])?.unwrap_or(0);
        Ok(match shape {
            0 => Kind::Box,
            1 => Kind::Circle,
            _ => {
                let to = self.amount(fields, "to", (0.0, 1.0), repeated)?;
                Kind::Bar {
                    from: self.amount(fields, "from", (0.0, 1.0), repeated)?.unwrap_or(Amount::Fixed(0.0)),
                    to: fields.need("to", to)?,
                    color: self.color(fields, "color", repeated)?.unwrap_or(Color::Token(Token::Accent)),
                    vertical: fields.flag("vertical")?,
                }
            }
        })
    }

    fn source(&self, fields: &mut Fields, repeated: bool) -> Result<Source, Mistake> {
        let template = self.template(fields, "image", repeated)?;
        let template = fields.need("image", template)?;
        if let Some(binding) = template.only_binding() {
            return Ok(Source::Bound(binding.clone()));
        }
        if template.bindings().next().is_some() {
            return Err(fields.wrong("image", "expected a file name or one value, not both"));
        }
        let name = template.show(|_| String::new());
        files::image(self.folder, &name).map(Source::File).map_err(|message| fields.wrong("image", message))
    }

    fn repeat(&mut self, fields: &mut Fields, depth: usize, repeated: bool) -> Result<Repeat, Mistake> {
        let flows =
            [("row", Flow::Row), ("column", Flow::Column), ("stack", Flow::Stack), ("grid", Flow::Grid)];
        let each = self.bound(fields, "each", repeated)?;
        let flow = fields.choice("layout", &flows)?.unwrap_or(Flow::Column);
        let columns = fields.number("columns", 1.0, 20.0)?;
        if columns.is_some() && flow != Flow::Grid {
            return Err(fields.wrong("columns", "only works with layout = \"grid\""));
        }
        let item = fields.table("item")?;
        let item = fields.need("item", item)?;
        Ok(Repeat {
            each: fields.need("each", each)?,
            flow,
            columns: columns.unwrap_or(7.0) as usize,
            gap: fields.read("gap", LENGTH, length)?.unwrap_or(Length::ZERO),
            item_min: fields.read("item_min", LENGTH, length)?.unwrap_or(Length::Units(32.0)),
            item_max: fields.read("item_max", LENGTH, length)?,
            most: fields.number("most", 1.0, 100.0)?.unwrap_or(50.0) as usize,
            item: self.node(item, depth + 1, true)?,
        })
    }
}
