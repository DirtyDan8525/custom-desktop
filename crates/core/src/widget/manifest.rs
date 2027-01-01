//! Loads a widget folder: `widget.toml` and one layout file for each look.
//!
//! A mistake gives an error that names the file and the field. It never stops the app, and the
//! other widgets still load.

use std::fmt;
use std::path::{Path, PathBuf};

use toml::{Table, Value as Toml};

use super::fields::{Fields, Mistake, number, parse_file};
use super::files;
use super::geometry::Size;
use super::layout::Node;
use super::parse::Checks;
use super::settings::{self, Setting};
use super::value::Value;

/// The kinds of data the app can give a widget.
pub const NEEDS: [&str; 10] =
    ["time", "weather", "calendar", "media", "system", "pictures", "batteries", "tasks", "notes", "sound"];

/// The version of the widget format that this app understands.
const FORMAT: f64 = 1.0;
const MANIFEST: &str = "widget.toml";

#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    pub id: String,
    pub name: String,
    pub folder: PathBuf,
    pub minimum: Size,
    pub maximum: Size,
    pub needs: Vec<String>,
    /// Never empty. The first one is used for a new widget.
    pub looks: Vec<Look>,
    pub settings: Vec<Setting>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub id: String,
    pub name: String,
    /// The size of a new widget with this look.
    pub size: Size,
    pub layout: Node,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WidgetError {
    pub folder: String,
    pub file: String,
    pub field: String,
    pub message: String,
}

impl fmt::Display for WidgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { folder, file, field, message } = self;
        if field.is_empty() {
            write!(f, "Widget {folder}, {file}: {message}")
        } else {
            write!(f, "Widget {folder}, {file}, {field}: {message}")
        }
    }
}

/// Loads every folder in `folder`, in order of name. A broken one gives an error in its place.
pub fn load_all(folder: &Path) -> Vec<Result<Widget, WidgetError>> {
    let Ok(entries) = std::fs::read_dir(folder) else { return vec![] };
    let mut folders: Vec<PathBuf> =
        entries.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| path.is_dir()).collect();
    folders.sort();
    folders.iter().map(|folder| load(folder)).collect()
}

/// Loads one widget folder. The folder must have the same name as the widget's id, so no two
/// widgets can share one.
pub fn load(folder: &Path) -> Result<Widget, WidgetError> {
    let name = folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    read(folder, &name).map_err(|(file, mistake)| WidgetError {
        folder: name,
        file,
        field: mistake.field,
        message: mistake.message,
    })
}

/// The look without its layout, and the file the layout is in.
struct Unread {
    id: String,
    name: String,
    size: Size,
    file: String,
}

fn read(folder: &Path, folder_name: &str) -> Result<Widget, (String, Mistake)> {
    let in_manifest = |mistake| (MANIFEST.to_owned(), mistake);
    let text = files::read_text(folder, MANIFEST)
        .map_err(|message| in_manifest(Mistake { field: String::new(), message }))?;
    let (mut widget, looks) = read_manifest(&text, folder_name).map_err(in_manifest)?;
    widget.folder = folder.to_owned();
    let settings: Vec<&str> = widget.settings.iter().map(|setting| setting.id.as_str()).collect();
    for (at, Unread { id, name, size, file }) in looks.into_iter().enumerate() {
        let text = files::read_text(folder, &file)
            .map_err(|message| in_manifest(Mistake { field: format!("looks[{at}].file"), message }))?;
        let mut checks = Checks { folder, needs: &widget.needs, settings: &settings, nodes: 0 };
        let layout = parse_file(&text).and_then(|fields| checks.node(fields, 0, false));
        widget.looks.push(Look { id, name, size, layout: layout.map_err(|mistake| (file, mistake))? });
    }
    Ok(widget)
}

fn size(fields: &mut Fields, name: &'static str) -> Result<Option<Size>, Mistake> {
    fields.read(name, "a width and a height from 24 to 4000, such as [200, 100]", |value| {
        let fine = |value: &Toml| number(value).filter(|n| (24.0..=4000.0).contains(n)).map(|n| n as f32);
        match value.as_array()?.as_slice() {
            [width, height] => Some(Size::new(fine(width)?, fine(height)?)),
            _ => None,
        }
    })
}

fn within(size: Size, minimum: Size, maximum: Size) -> bool {
    (minimum.width..=maximum.width).contains(&size.width)
        && (minimum.height..=maximum.height).contains(&size.height)
}

fn read_manifest(text: &str, folder: &str) -> Result<(Widget, Vec<Unread>), Mistake> {
    let mut fields = parse_file(text)?;
    let format = fields.number("format", 1.0, 1e6)?;
    if fields.need("format", format)? > FORMAT {
        return Err(fields.wrong("format", "this widget needs a newer version of the app"));
    }
    let id = fields.id("id")?;
    if id != folder {
        return Err(fields.wrong("id", format!("must be the same as the folder name, \"{folder}\"")));
    }
    let name = fields.label("name")?;
    let needs = fields.read("needs", &format!("a list with any of: {}", NEEDS.join(", ")), |value| {
        let needs = value.as_array()?.iter().map(|need| need.as_str().map(str::to_owned));
        let needs = needs.collect::<Option<Vec<_>>>()?;
        needs.iter().all(|need| NEEDS.contains(&need.as_str())).then_some(needs)
    })?;

    let sizes = fields.table("size")?;
    let mut sizes = fields.need("size", sizes)?;
    let minimum = size(&mut sizes, "minimum")?;
    let minimum = sizes.need("minimum", minimum)?;
    let default = size(&mut sizes, "default")?;
    let default = sizes.need("default", default)?;
    let maximum = size(&mut sizes, "maximum")?;
    let maximum = sizes.need("maximum", maximum)?;
    if !within(default, minimum, maximum) {
        return Err(sizes.wrong("default", "must lie between the minimum and the maximum"));
    }
    sizes.finish()?;

    let mut settings: Vec<Setting> = vec![];
    for table in fields.tables("settings")? {
        let setting = settings::read(table)?;
        if settings.iter().any(|other| other.id == setting.id) {
            return Err(fields.wrong("settings", format!("has \"{}\" twice", setting.id)));
        }
        settings.push(setting);
    }

    let mut looks: Vec<Unread> = vec![];
    for mut table in fields.tables("looks")? {
        let id = table.id("id")?;
        if looks.iter().any(|other| other.id == id) {
            return Err(table.wrong("id", "is used twice"));
        }
        let name = table.label("name")?;
        let file = table.text("file")?;
        let file = table.need("file", file)?;
        let size = size(&mut table, "size")?.unwrap_or(default);
        if !within(size, minimum, maximum) {
            return Err(table.wrong("size", "must lie between the minimum and the maximum"));
        }
        table.finish()?;
        looks.push(Unread { id, name, size, file });
    }
    if looks.is_empty() {
        return Err(fields.wrong("looks", "needs at least one look"));
    }
    fields.finish()?;
    let (folder, needs) = (PathBuf::new(), needs.unwrap_or_default());
    Ok((Widget { id, name, folder, minimum, maximum, needs, looks: vec![], settings }, looks))
}

impl Widget {
    /// The look with this id. An unknown one gives the first look.
    pub fn look(&self, id: &str) -> &Look {
        self.looks.iter().find(|look| look.id == id).unwrap_or(&self.looks[0])
    }

    /// Everything under `settings` for a widget on the desktop. `saved` is what the person chose.
    pub fn settings_value(&self, saved: &Table) -> Value {
        settings::values(&self.settings, saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST_TEXT: &str = r##"
format = 1
id = "test"
name = "Test"
needs = ["time"]
size = { minimum = [50, 50], default = [100, 100], maximum = [500, 500] }
looks = [{ id = "a", name = "A", file = "a.toml" }]
settings = [
  { id = "big", name = "Big", type = "toggle", default = true },
  { id = "count", name = "Count", type = "number", minimum = 1, maximum = 9, default = 3 },
  { id = "side", name = "Side", type = "choice", options = ["left", "right"], default = "left" },
  { id = "tint", name = "Tint", type = "color", default = "accent" },
]
"##;
    const LAYOUT: &str = "type = \"text\"\ntext = \"{time:h:mm}\"\n";

    fn folder(name: &str, manifest: &str, layout: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("cd-widget-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("test");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("widget.toml"), manifest).unwrap();
        std::fs::write(folder.join("a.toml"), layout).unwrap();
        folder
    }

    fn mistake(name: &str, manifest: &str, layout: &str) -> String {
        load(&folder(name, manifest, layout)).unwrap_err().to_string()
    }

    #[test]
    fn a_good_widget_loads() {
        let widget = load(&folder("good", MANIFEST_TEXT, LAYOUT)).unwrap();
        assert_eq!((widget.id.as_str(), widget.look("missing").id.as_str()), ("test", "a"));
        assert_eq!(widget.settings.len(), 4);
    }

    #[test]
    fn saved_settings_are_checked() {
        let widget = load(&folder("saved", MANIFEST_TEXT, LAYOUT)).unwrap();
        let saved = "big = \"what\"\ncount = 50\nside = \"right\"\ntint = \"nope\"\nold = 1".parse().unwrap();
        let wanted = [
            ("big", true.into()),
            ("count", 9.0.into()),
            ("side", "right".into()),
            ("tint", "accent".into()),
        ];
        assert_eq!(widget.settings_value(&saved), Value::map(wanted));
    }

    #[test]
    fn mistakes_in_widget_toml_are_explained() {
        let with = |from: &str, to: &str| {
            assert!(MANIFEST_TEXT.contains(from));
            mistake("manifest", &MANIFEST_TEXT.replace(from, to), LAYOUT)
        };
        assert_eq!(
            with("\"test\"", "\"other\""),
            "Widget test, widget.toml, id: must be the same as the folder name, \"test\""
        );
        for (from, to, wanted) in [
            ("format = 1", "format = 2", "newer version"),
            ("[\"time\"]", "[\"files\"]", "needs: expected a list with any of"),
            ("[100, 100]", "[900, 100]", "size.default: must lie between"),
            ("\"a.toml\"", "\"../a.toml\"", "own folder"),
            ("\"a.toml\"", "\"b.toml\"", "looks[0].file: there is no file"),
            ("name = \"Big\", ", "", "settings[0].name: is missing"),
            ("name = \"Test\"", "nam = \"Test\"", "name: is missing"),
            ("default = 3", "default = 30", "settings[1].default: expected a number from 1 to 9"),
            ("format = 1", "format = ", "line 2"),
        ] {
            let text = with(from, to);
            assert!(text.contains(wanted), "{text}");
        }
    }

    #[test]
    fn mistakes_in_a_layout_are_explained() {
        for (layout, wanted) in [
            (
                "type = \"column\"\nchildren = [{ type = \"text\", text = \"a\", colour = \"text\" }]",
                "Widget test, a.toml, children[0].colour: is not known here. Possible names: type",
            ),
            ("type = \"text\"\ntext = \"{weather.temp}\"", "does not list it in needs"),
            ("type = \"text\"\ntext = \"{settings.x}\"", "no setting \"x\""),
            ("type = \"text\"\ntext = \"{item.x}\"", "only works inside a repeat"),
            ("type = \"text\"\ntext = \"{time:\"", "brace"),
            ("type = \"image\"\nimage = \"../../secret.png\"", "own folder"),
            ("type = \"image\"\nimage = \"a.toml\"", "must end with"),
            ("type = \"icon\"\nicon = \"nope\"", "icon: expected one of"),
            ("type = \"shape\"\nfill = \"#ff0000\"", "fill: expected a theme colour (text,"),
            ("type = \"button\"", "type: expected one of"),
            ("type = \"shape\"\naction = \"next\"", "only works with \"media\""),
            ("type = \"shape\"\naction = \"run\"", "action: expected one of: tick"),
        ] {
            let text = mistake("layout", MANIFEST_TEXT, layout);
            assert!(text.contains(wanted), "{text}");
        }
        let large = format!("# {}\n{LAYOUT}", "x".repeat(300_000));
        assert!(mistake("layout", MANIFEST_TEXT, &large).contains("too large"));
    }

    #[test]
    fn very_deep_layouts_are_refused() {
        let deep = |depth: usize| {
            let (open, close) = ("{ type = \"stack\", children = [".repeat(depth), "] }".repeat(depth));
            format!("type = \"stack\"\nchildren = [{open}{close}]")
        };
        assert!(mistake("deep", MANIFEST_TEXT, &deep(25)).contains("too much"));
        mistake("deep", MANIFEST_TEXT, &deep(5000));
    }

    #[test]
    fn one_broken_widget_does_not_stop_the_others() {
        let good = folder("several", MANIFEST_TEXT, LAYOUT);
        let root = good.parent().unwrap();
        std::fs::create_dir_all(root.join("broken")).unwrap();
        std::fs::write(root.join("notes.txt"), "not a widget").unwrap();
        let loaded = load_all(root);
        assert_eq!(loaded.len(), 2);
        assert!(loaded[0].is_err() && loaded[1].is_ok());
        assert!(load_all(&root.join("missing")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_folder_is_refused() {
        let folder = folder("link", MANIFEST_TEXT, LAYOUT);
        std::fs::rename(folder.join("a.toml"), folder.join("../outside.toml")).unwrap();
        std::os::unix::fs::symlink("../outside.toml", folder.join("a.toml")).unwrap();
        assert!(load(&folder).unwrap_err().message.contains("not a normal file"));
    }
}
