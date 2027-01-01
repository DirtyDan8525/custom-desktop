//! What the dock shows and what a click does. No drawing and no Windows calls in here.

use crate::settings;

/// How we tell which windows belong to which app. Windows apps give an id, older ones only have
/// the path of their program. Both are kept in lower case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppId {
    pub id: Option<String>,
    pub exe: Option<String>,
}

impl AppId {
    pub fn new(id: Option<String>, exe: Option<String>) -> Self {
        let tidy = |text: Option<String>| text.map(|t| t.to_lowercase()).filter(|t| !t.is_empty());
        Self { id: tidy(id), exe: tidy(exe) }
    }

    /// Two ids that differ are different apps even in the same program, which is how a website
    /// installed as an app stays separate from its browser.
    pub fn same_app(&self, other: &Self) -> bool {
        match (&self.id, &other.id) {
            (Some(a), Some(b)) => a == b,
            _ => self.exe.is_some() && self.exe == other.exe,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub app: AppId,
    pub name: String,
    /// What to open: a shortcut, a program, or `shell:AppsFolder\...`.
    pub launch: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub handle: isize,
    pub app: AppId,
    pub name: String,
    pub launch: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub app: AppId,
    pub name: String,
    pub launch: String,
    pub pinned: bool,
    pub windows: Vec<isize>,
    pub active: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    Launch,
    Activate(isize),
    Minimize(isize),
    /// Several windows are open, so let the user pick.
    Choose,
}

impl Item {
    pub fn click(&self) -> Click {
        match self.windows[..] {
            [] => Click::Launch,
            [only] if self.active => Click::Minimize(only),
            [only] => Click::Activate(only),
            _ => Click::Choose,
        }
    }
}

/// Keeps windows in the order they first appeared, so icons never jump around when you switch.
#[derive(Default)]
pub struct Model {
    order: Vec<isize>,
    items: Vec<Item>,
}

impl Model {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Returns whether anything the user can see has changed.
    pub fn update(&mut self, pins: &[Pin], windows: &[Window], active: Option<isize>) -> bool {
        self.order.retain(|handle| windows.iter().any(|window| window.handle == *handle));
        for window in windows {
            if !self.order.contains(&window.handle) {
                self.order.push(window.handle);
            }
        }
        let mut items: Vec<Item> = pins
            .iter()
            .map(|pin| Item {
                app: pin.app.clone(),
                name: pin.name.clone(),
                launch: pin.launch.clone(),
                pinned: true,
                windows: Vec::new(),
                active: false,
            })
            .collect();
        for handle in &self.order {
            let Some(window) = windows.iter().find(|window| window.handle == *handle) else { continue };
            let index = items.iter().position(|item| item.app.same_app(&window.app)).unwrap_or_else(|| {
                items.push(Item {
                    app: window.app.clone(),
                    name: window.name.clone(),
                    launch: window.launch.clone(),
                    pinned: false,
                    windows: Vec::new(),
                    active: false,
                });
                items.len() - 1
            });
            items[index].windows.push(*handle);
            items[index].active |= active == Some(*handle);
        }
        let changed = items != self.items;
        self.items = items;
        changed
    }
}

/// Sizes in real pixels for one monitor's scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub icon: i32,
    pub cell: i32,
    pub edge: i32,
    pub gap: i32,
    pub radius: i32,
    /// Extra room between pinned apps and the rest.
    pub divider: i32,
    pinned: i32,
    count: i32,
}

impl Layout {
    pub fn new(settings: &settings::Dock, scale: f32, items: &[Item]) -> Self {
        let px = |value: u32| (value as f32 * scale).round() as i32;
        let pinned = items.iter().filter(|item| item.pinned).count() as i32;
        let count = items.len() as i32;
        let icon = px(settings.icon_size);
        let split = pinned > 0 && pinned < count;
        Self {
            icon,
            cell: icon + px(14),
            edge: px(7),
            gap: px(settings.gap),
            radius: px(settings.corner_radius),
            divider: if split { px(11) } else { 0 },
            pinned,
            count,
        }
    }

    pub fn width(&self) -> i32 {
        self.edge * 2 + self.cell * self.count + self.divider
    }

    pub fn height(&self) -> i32 {
        self.edge * 2 + self.cell
    }

    /// Height of the strip of screen kept free for the dock.
    pub fn strip(&self) -> i32 {
        self.height() + self.gap + self.gap / 2
    }

    pub fn cell_left(&self, index: usize) -> i32 {
        let index = index as i32;
        self.edge + self.cell * index + if index >= self.pinned { self.divider } else { 0 }
    }

    /// Where the line between pinned and other apps goes.
    pub fn divider_x(&self) -> Option<i32> {
        (self.divider > 0).then(|| self.edge + self.cell * self.pinned + self.divider / 2)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if y < 0 || y >= self.height() {
            return None;
        }
        (0..self.count as usize).find(|&index| {
            let left = self.cell_left(index);
            (left..left + self.cell).contains(&x)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, exe: &str) -> AppId {
        let some = |text: &str| Some(text.to_string());
        AppId::new(some(id), some(exe))
    }

    fn pin(name: &str, app: AppId) -> Pin {
        Pin { app, name: name.into(), launch: format!("{name}.lnk") }
    }

    fn window(handle: isize, app: AppId) -> Window {
        Window { handle, app, name: format!("app {handle}"), launch: String::new() }
    }

    #[test]
    fn apps_match_by_id_then_by_program() {
        assert!(app("MSEdge", "a.exe").same_app(&app("msedge", "b.exe")));
        assert!(!app("edge", "edge.exe").same_app(&app("edge.youtube", "edge.exe")));
        assert!(app("", "C:\\Steam.exe").same_app(&app("steam", "c:\\steam.exe")));
        assert!(!AppId::default().same_app(&AppId::default()));
    }

    #[test]
    fn running_windows_join_their_pin() {
        let mut model = Model::default();
        let pins = [pin("Steam", app("", "steam.exe")), pin("Discord", app("", "discord.exe"))];
        let windows = [window(1, app("", "discord.exe")), window(2, app("", "notepad.exe"))];
        assert!(model.update(&pins, &windows, Some(1)));
        let items = model.items();
        assert_eq!(items.len(), 3);
        assert_eq!((items[0].windows.len(), items[1].windows.len()), (0, 1));
        assert!(items[1].active && !items[2].active && !items[2].pinned);
    }

    #[test]
    fn switching_windows_never_reorders_icons() {
        let mut model = Model::default();
        let (a, b) = (window(1, app("", "a.exe")), window(2, app("", "b.exe")));
        model.update(&[], &[a.clone(), b.clone()], Some(1));
        // Windows lists them front to back, so the order flips when you switch.
        assert!(model.update(&[], &[b.clone(), a.clone()], Some(2)));
        let handles: Vec<_> = model.items().iter().map(|item| item.windows[0]).collect();
        assert_eq!(handles, [1, 2]);
        assert!(!model.update(&[], &[b, a], Some(2)), "nothing changed, so nothing to redraw");
    }

    #[test]
    fn closing_an_app_removes_it_unless_pinned() {
        let mut model = Model::default();
        let pins = [pin("A", app("", "a.exe"))];
        model.update(&pins, &[window(1, app("", "a.exe")), window(2, app("", "b.exe"))], None);
        model.update(&pins, &[], None);
        assert_eq!(model.items().len(), 1);
        assert_eq!(model.items()[0].click(), Click::Launch);
    }

    #[test]
    fn clicks() {
        let mut model = Model::default();
        let a = || app("", "a.exe");
        model.update(&[], &[window(1, a())], Some(1));
        assert_eq!(model.items()[0].click(), Click::Minimize(1));
        model.update(&[], &[window(1, a())], None);
        assert_eq!(model.items()[0].click(), Click::Activate(1));
        model.update(&[], &[window(1, a()), window(2, a())], None);
        assert_eq!(model.items()[0].click(), Click::Choose);
    }

    #[test]
    fn every_icon_can_be_hit_at_any_scale() {
        let mut model = Model::default();
        let pins = [pin("A", app("", "a.exe")), pin("B", app("", "b.exe"))];
        model.update(&pins, &[window(1, app("", "c.exe"))], None);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let layout = Layout::new(&settings::Dock::default(), scale, model.items());
            for index in 0..3 {
                let x = layout.cell_left(index) + layout.cell / 2;
                assert_eq!(layout.hit(x, layout.height() / 2), Some(index));
            }
            assert_eq!(layout.hit(layout.width() - 1, 5), None);
            assert_eq!(layout.hit(layout.divider_x().unwrap(), 5), None);
            assert!(layout.cell_left(2) + layout.cell <= layout.width() - layout.edge);
        }
    }
}
