//! Turns the settings into what the window shows. Rows are updated in place, so that a switch
//! slides to its new side instead of being replaced.

use std::rc::Rc;

use cd_core::monitors::{self, Monitor, Part};
use cd_core::settings::Settings;
use cd_core::{dock, tint};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use crate::rows::{COLORS, Kind as RowKind, PAGES, Page, Row, offered};
use crate::store::{Store, lookup};
use crate::{
    Actions, Chip, Group, Kind, PageView, RowView, Scene, SettingsWindow, Swatch, platform, preview,
};

/// The dock in the preview has this many apps.
const SAMPLE_APPS: usize = 5;
const WINDOWS_FONT: &str = "Same as Windows";

pub struct View {
    pub wallpaper: tint::Color,
    pub monitors: Vec<Monitor>,
    pages: Rc<VecModel<PageView>>,
    rows: Vec<Shown>,
    /// What can be picked as a font. The first is the one of Windows.
    fonts: Rc<VecModel<SharedString>>,
}

/// One row on the screen and where it is.
struct Shown {
    row: &'static Row,
    group: Rc<VecModel<RowView>>,
    place: usize,
    chips: Rc<VecModel<Chip>>,
}

impl View {
    pub fn new(window: &SettingsWindow) -> Self {
        let mut rows = Vec::new();
        let fonts = Rc::new(VecModel::from(vec![WINDOWS_FONT.into()]));
        let pages: VecModel<PageView> = PAGES.iter().map(|page| build(page, &mut rows, &fonts)).collect();
        let pages = Rc::new(pages);
        window.set_pages(pages.clone().into());
        let swatches: VecModel<Swatch> = COLORS
            .iter()
            .map(|(color, name)| Swatch {
                name: (*name).into(),
                color: solid(tint::parse(color).unwrap_or(tint::NEUTRAL)),
            })
            .collect();
        window.global::<Actions>().set_swatches(ModelRc::new(swatches));
        window.set_time("10:24".into());
        window.set_date("Thu, Jun 12".into());
        Self { wallpaper: tint::NEUTRAL, monitors: Vec::new(), pages, rows, fonts }
    }

    pub fn set_fonts(&self, names: Vec<String>) {
        let names = names.into_iter().map(Into::into);
        self.fonts.set_vec([WINDOWS_FONT.into()].into_iter().chain(names).collect::<Vec<_>>());
    }

    /// The name to write for this place in the list.
    pub fn font(&self, index: usize) -> Option<String> {
        if index == 0 { Some("auto".into()) } else { self.fonts.row_data(index).map(Into::into) }
    }

    /// The font of Windows is used for one that is not installed.
    fn font_index(&self, name: &str) -> usize {
        self.fonts
            .iter()
            .skip(1)
            .position(|font| font.eq_ignore_ascii_case(name.trim()))
            .map_or(0, |at| at + 1)
    }

    pub fn show(&self, window: &SettingsWindow, store: &Store) {
        let settings = store.settings();
        for shown in &self.rows {
            self.show_row(shown, settings);
        }
        for (index, page) in PAGES.iter().enumerate() {
            let changed = store.changed(page.rows().map(|row| row.key));
            if let Some(view) = self.pages.row_data(index).filter(|view| view.changed != changed) {
                self.pages.set_row_data(index, PageView { changed, ..view });
            }
        }
        window.set_can_undo(store.can_undo() && store.problem().is_none());
        window.set_can_redo(store.can_redo() && store.problem().is_none());
        window.set_problem(store.problem().map(explain).unwrap_or_default().into());
        window.set_scene(self.scene(settings));
    }

    fn show_row(&self, shown: &Shown, settings: &Settings) {
        let key = shown.row.key;
        let (Some(old), Some(value)) = (shown.group.row_data(shown.place), lookup(settings, key)) else {
            return;
        };
        let mut new = old.clone();
        match &shown.row.kind {
            RowKind::Toggle => new.on = value.as_bool().unwrap_or_default(),
            RowKind::Number { .. } => new.number = value.as_integer().unwrap_or_default() as i32,
            RowKind::Choice(choices) => {
                let index = choices.iter().position(|(name, _)| Some(*name) == value.as_str());
                new.number = index.unwrap_or_default() as i32;
            }
            RowKind::Font => new.number = self.font_index(value.as_str().unwrap_or_default()) as i32,
            RowKind::Items => {
                let on = items(settings, key);
                new.chips_on = on.len() as i32;
                let mut rest = on.len();
                for (index, (name, _)) in offered(key).iter().enumerate() {
                    let place = on.iter().position(|known| known == name);
                    let Some(chip) = shown.chips.row_data(index) else { continue };
                    let at = place.unwrap_or_else(|| {
                        rest += 1;
                        rest - 1
                    });
                    let moved = Chip { on: place.is_some(), place: at as i32, ..chip.clone() };
                    if moved != chip {
                        shown.chips.set_row_data(index, moved);
                    }
                }
            }
            RowKind::Monitors => {
                let sorted = monitors_in_order(settings, key, &self.monitors);
                new.chips_on = sorted.len() as i32;
                let place = |chip: &Chip| sorted.iter().position(|known| *known.name == *chip.name);
                let same = shown.chips.row_count() == sorted.len()
                    && shown.chips.iter().all(|c| place(&c).is_some());
                if !same {
                    let chips = sorted.iter().map(|known| Chip {
                        name: known.name.as_str().into(),
                        on: true,
                        ..Chip::default()
                    });
                    shown.chips.set_vec(chips.collect::<Vec<_>>());
                }
                // Each chip keeps its number, so that it slides to its new place.
                for (index, chip) in shown.chips.iter().enumerate() {
                    let at = place(&chip).unwrap_or_default() as i32;
                    if at != chip.place || !same {
                        shown.chips.set_row_data(index, Chip { place: at, ..chip });
                    }
                }
            }
            RowKind::Color => {
                let text = value.as_str().unwrap_or_default();
                let own = tint::parse(text);
                new.on = own.is_some();
                if let Some(color) = own {
                    new.color = solid(color);
                    new.color_text = text.trim().to_lowercase().into();
                }
            }
        }
        if new != old {
            shown.group.set_row_data(shown.place, new);
        }
    }

    /// What to write when this chip of a list of monitors goes to another place.
    pub fn move_monitor(
        &self,
        settings: &Settings,
        key: &str,
        index: usize,
        place: usize,
    ) -> Option<Vec<String>> {
        let chip = self.rows.iter().find(|shown| shown.row.key == key)?.chips.row_data(index)?;
        let mut sorted = monitors_in_order(settings, key, &self.monitors);
        let from = sorted.iter().position(|known| *known.name == *chip.name)?;
        let moved = sorted.remove(from);
        sorted.insert(place.min(sorted.len()), moved);
        (from != place).then(|| sorted.into_iter().map(|known| known.write).collect())
    }

    fn scene(&self, settings: &Settings) -> Scene {
        let app = dock::Item {
            app: dock::AppId::default(),
            name: String::new(),
            launch: String::new(),
            pinned: true,
            windows: Vec::new(),
            active: false,
        };
        let layout = dock::Layout::new(&settings.dock, 1.0, &vec![app; SAMPLE_APPS]);
        let (look, notch) = (&settings.look, &settings.notch);
        let glass = |darker| {
            let [red, green, blue, alpha] = preview::glass(look, self.wallpaper, darker);
            slint::Color::from_argb_u8(alpha, red, green, blue)
        };
        let shown = items(settings, "notch.resting");
        let music = shown.contains(&"music");
        // The preview pretends that something plays.
        let names = shown.into_iter().filter(|name| !(music && *name == "battery")).map(Into::into);
        let font = self.font_index(&look.font);
        Scene {
            font: if font == 0 {
                platform::font().into()
            } else {
                self.fonts.row_data(font).unwrap_or_default()
            },
            dock: settings.dock.enabled,
            icon: layout.icon as f32,
            cell: layout.cell as f32,
            edge: layout.edge as f32,
            gap: layout.gap as f32,
            dock_radius: layout.radius as f32,
            dock_glass: glass(0.0),
            notch: notch.enabled,
            notch_width: notch.width as f32,
            notch_height: notch.height as f32,
            notch_zoom: cd_core::notch_layout::resting_zoom(notch),
            notch_radius: notch.corner_radius as f32,
            notch_glass: glass(preview::NOTCH_DARKER),
            notch_items: ModelRc::new(names.collect::<VecModel<_>>()),
            blur: preview::blurs(look),
        }
    }
}

fn build(page: &'static Page, rows: &mut Vec<Shown>, fonts: &Rc<VecModel<SharedString>>) -> PageView {
    let groups = page.groups.iter().map(|group| {
        let model = Rc::new(VecModel::<RowView>::default());
        for (place, row) in group.iter().enumerate() {
            let names =
                offered(row.key).iter().map(|(_, name)| Chip { name: (*name).into(), ..Default::default() });
            let chips = Rc::new(names.collect::<VecModel<_>>());
            if matches!(row.kind, RowKind::Monitors) {
                chips.clear();
            }
            let mut view = RowView {
                key: row.key.into(),
                title: row.title.into(),
                note: row.note.into(),
                chips: chips.clone().into(),
                ..Default::default()
            };
            view.kind = match row.kind {
                RowKind::Toggle => Kind::Toggle,
                RowKind::Number { low, high, unit } => {
                    (view.low, view.high, view.unit) = (low as i32, high as i32, unit.into());
                    Kind::Number
                }
                RowKind::Choice(choices) => {
                    let names = choices.iter().map(|(_, name)| (*name).into());
                    view.options = ModelRc::new(names.collect::<VecModel<_>>());
                    Kind::Choice
                }
                RowKind::Font => {
                    view.options = fonts.clone().into();
                    Kind::Font
                }
                RowKind::Items | RowKind::Monitors => Kind::Items,
                RowKind::Color => Kind::Color,
            };
            model.push(view);
            rows.push(Shown { row, group: model.clone(), place, chips });
        }
        Group { rows: model.into() }
    });
    let groups = ModelRc::new(groups.collect::<VecModel<_>>());
    PageView { title: page.title.into(), groups, changed: false }
}

#[derive(Debug, PartialEq)]
struct Entry {
    /// Different for each.
    name: String,
    /// For the settings file.
    write: String,
}

/// Those in the file, also when they are switched off, and then all others.
fn monitors_in_order(settings: &Settings, key: &str, monitors: &[Monitor]) -> Vec<Entry> {
    let order = &settings.monitors;
    let (part, written) = match key {
        "monitors.dock" => (Part::Dock, &order.dock),
        _ => (Part::Notch, &order.notch),
    };
    let (found, left) = order.find(part, monitors);
    let listed = written.iter().zip(found).filter(|(wish, _)| !wish.trim().is_empty());
    let mut entries: Vec<Entry> = Vec::new();
    let all =
        listed.map(|(wish, found)| (Some(wish), found)).chain(left.into_iter().map(|m| (None, Some(m))));
    for (wish, monitor) in all {
        let id = monitor.map_or(wish.map_or("", |wish| wish.trim()), |monitor| &monitor.id);
        let name = match monitor {
            Some(monitor) if !monitor.name.is_empty() => &monitor.name,
            _ => monitors::model(id).unwrap_or(id),
        };
        let twins = entries.iter().filter(|other| other.name.starts_with(name)).count();
        entries.push(Entry {
            name: if twins == 0 { name.into() } else { format!("{name} ({})", twins + 1) },
            write: match (wish, monitor) {
                (Some(wish), _) => wish.clone(),
                (None, Some(monitor)) => monitors::label(monitor, monitors).into(),
                (None, None) => continue,
            },
        });
    }
    entries
}

/// The names of the notch items in this list, without any we do not know.
pub fn items(settings: &Settings, key: &str) -> Vec<&'static str> {
    let list = lookup(settings, key);
    let entries = list.as_ref().and_then(|list| list.as_array()).into_iter().flatten();
    let name =
        |entry: &toml::Value| offered(key).iter().map(|(name, _)| *name).find(|n| Some(*n) == entry.as_str());
    entries.filter_map(name).collect()
}

pub fn picture(from: &image::RgbaImage) -> Image {
    let pixels =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(from.as_raw(), from.width(), from.height());
    Image::from_rgba8(pixels)
}

fn solid(color: tint::Color) -> slint::Color {
    slint::Color::from_rgb_u8(color.r, color.g, color.b)
}

/// The parser draws a picture of the mistake. The line number and the last line say enough.
fn explain(problem: &str) -> String {
    let place = problem.lines().next().unwrap_or_default();
    let place =
        place.strip_prefix("TOML parse error at ").map(|place| place.split(',').next().unwrap_or(place));
    let reason = problem.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default();
    match place {
        Some(place) => {
            format!("The settings file has a mistake on {place}: {reason}. Fix it there to go on.")
        }
        None => reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistake_is_explained_in_one_line() {
        let problem = Settings::parse("[dock]\ngap = 'wide'\n").unwrap_err();
        let text = explain(&problem);
        assert!(text.starts_with("The settings file has a mistake on line 2: "), "{text}");
        assert!(!text.contains('\n'));
    }

    #[test]
    fn monitors_keep_their_order_and_their_names() {
        let monitor = |id: &str, name: &str, left: i32, primary: bool| Monitor {
            id: format!(r"\\?\DISPLAY#{id}#{left}#x"),
            name: name.into(),
            area: [left, 0, left + 1920, 1080],
            primary,
        };
        let there = [
            monitor("A", "One", 0, true),
            monitor("B", "Two", 1920, false),
            monitor("B", "Two", 3840, false),
        ];
        let names = |file: &str| {
            let settings = Settings::parse(file).unwrap();
            let sorted = monitors_in_order(&settings, "monitors.dock", &there);
            sorted.into_iter().map(|entry| entry.name).collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["One", "Two", "Two (2)"]);
        assert_eq!(names("[monitors]\ndock = ['Off', 'two', 'one']"), ["Off", "Two", "One", "Two (2)"]);
        let sorted = monitors_in_order(&Settings::default(), "monitors.dock", &there);
        assert_eq!([&sorted[0].write, &sorted[2].write], ["One", &there[2].id]);
    }

    #[test]
    fn items_keep_their_order() {
        let settings = Settings::parse("[notch]\nresting = ['wifi', 'teleporter', 'clock']").unwrap();
        assert_eq!(items(&settings, "notch.resting"), ["wifi", "clock"]);
    }
}
