//! Which monitor the dock and the notch are on. No Windows in here.
//!
//! Each has its own order of monitors and goes to the first one that no game or film fills.
//! Report what is on screen whenever that changes, and sleep until `next_wake`.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::dock::Layout;
use crate::screen::{Busy, Edges, Seen, how_busy};

/// A better monitor has to stay free for this long before anything moves back to it.
const RETURN: Duration = Duration::from_secs(1);
/// How much smaller the dock is on an upright or narrow monitor.
const COMPACT: f32 = 0.85;
/// In units of 100 % scale.
const NARROW: f32 = 1100.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// Belongs to the hardware, and stays the same when other monitors come and go.
    pub id: String,
    /// What is printed on it, such as `LG ULTRAGEAR`.
    pub name: String,
    pub area: Edges,
    /// 1.5 means 150 %.
    pub scale: f32,
    pub primary: bool,
}

impl Monitor {
    fn width(&self) -> i64 {
        i64::from(self.area[2] - self.area[0])
    }

    fn height(&self) -> i64 {
        i64::from(self.area[3] - self.area[1])
    }

    fn is_upright(&self) -> bool {
        self.height() > self.width()
    }

    fn is_above_or_beside(&self, main: &Self) -> bool {
        let overlap =
            |side: usize| self.area[side] < main.area[side + 2] && main.area[side] < self.area[side + 2];
        self.area[3] <= main.area[1] && overlap(0) || overlap(1)
    }
}

/// Which monitors to use, best first, by their name or id. Part of the name will do. Monitors that
/// are not listed come after those, and listed ones may be switched off.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Order {
    /// Empty starts with the main monitor.
    pub dock: Vec<String>,
    /// Empty starts with a monitor above or beside the main one.
    pub notch: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Dock,
    Notch,
}

/// `GSM5BBF` in `\\?\DISPLAY#GSM5BBF#5&1234&0&UID4353#{...}`. The rest changes with the socket.
pub fn model(id: &str) -> Option<&str> {
    id.split('#').nth(1).filter(|model| !model.is_empty())
}

/// What to write in the settings file for this monitor: its name, unless another one has the same.
pub fn label<'a>(monitor: &'a Monitor, all: &[Monitor]) -> &'a str {
    let same = all.iter().filter(|other| other.name.eq_ignore_ascii_case(&monitor.name)).count();
    if monitor.name.is_empty() || same > 1 { &monitor.id } else { &monitor.name }
}

impl Order {
    /// Every monitor that is there, best first.
    pub fn sort<'a>(&self, part: Part, monitors: &'a [Monitor]) -> Vec<&'a Monitor> {
        let (found, left) = self.find(part, monitors);
        found.into_iter().flatten().chain(left).collect()
    }

    /// The monitor for each entry, and then those that are not listed.
    pub fn find<'a>(
        &self,
        part: Part,
        monitors: &'a [Monitor],
    ) -> (Vec<Option<&'a Monitor>>, Vec<&'a Monitor>) {
        let wishes = match part {
            Part::Dock => &self.dock,
            Part::Notch => &self.notch,
        };
        let mut left = usual(part, monitors);
        let mut found: Vec<Option<&Monitor>> = vec![None; wishes.len()];
        // Exact matches first, so that one of two equal monitors is not mistaken for the other.
        let ways: [fn(&str, &Monitor) -> bool; 4] = [
            |wish, monitor| wish.eq_ignore_ascii_case(&monitor.id),
            |wish, monitor| wish.eq_ignore_ascii_case(&monitor.name),
            |wish, monitor| model(wish).is_some() && model(wish) == model(&monitor.id),
            |wish, monitor| monitor.name.to_lowercase().contains(&wish.to_lowercase()),
        ];
        for fits in ways {
            for (wish, found) in wishes.iter().zip(&mut found).filter(|(_, found)| found.is_none()) {
                let wish = wish.trim();
                if !wish.is_empty()
                    && let Some(index) = left.iter().position(|monitor| fits(wish, monitor))
                {
                    *found = Some(left.remove(index));
                }
            }
        }
        (found, left)
    }
}

/// The order that nobody chose.
fn usual(part: Part, monitors: &[Monitor]) -> Vec<&Monitor> {
    let mut sorted: Vec<_> = monitors.iter().collect();
    sorted.sort_by_key(|monitor| {
        let size = monitor.width() * monitor.height();
        (!monitor.primary, monitor.is_upright(), -size, monitor.area[1], monitor.area[0])
    });
    if part == Part::Notch
        && let Some(main) = sorted.first().copied()
        && let Some(index) = sorted.iter().skip(1).position(|other| other.is_above_or_beside(main))
    {
        let best = sorted.remove(index + 1);
        sorted.insert(0, best);
    }
    sorted
}

/// Where one of the two is.
#[derive(Debug, Default)]
struct Home {
    /// `None` while every monitor is busy.
    at: Option<String>,
    /// A better monitor, and when it will have been free for long enough.
    next: Option<(String, Instant)>,
}

impl Home {
    fn look(&mut self, now: Instant, hurry: bool, monitors: &[(&Monitor, Busy)]) -> bool {
        // Of equal ones this is the first.
        let best = monitors.iter().filter(|(_, busy)| *busy != Busy::Covered).min_by_key(|(_, busy)| *busy);
        let here = monitors.iter().find(|(monitor, _)| self.at.as_ref() == Some(&monitor.id));
        let (wanted, at_once) = match (best, here) {
            (None, _) => (None, true),
            (Some((best, _)), None) => (Some(best), true),
            (Some((best, free)), Some((_, busy))) => (Some(best), hurry || free < busy),
        };
        let wanted = wanted.map(|monitor| monitor.id.clone());
        if wanted == self.at {
            self.next = None;
            return false;
        }
        if !at_once && let Some(wanted) = &wanted {
            let known = self.next.take().filter(|(id, _)| id == wanted);
            let (_, at) = known.unwrap_or_else(|| (wanted.clone(), now + RETURN));
            if at > now {
                self.next = Some((wanted.clone(), at));
                return false;
            }
        }
        (self.at, self.next) = (wanted, None);
        true
    }
}

#[derive(Debug, Default)]
pub struct Homes {
    dock: Home,
    notch: Home,
    /// Monitors that a window filled while it was in front, and that window.
    filled: Vec<(String, isize)>,
}

impl Homes {
    /// `windows` go from front to back, with a number that stays the same for each. `hurry` skips
    /// the wait, for when somebody just changed the order. Returns whether something has to move.
    pub fn look(
        &mut self,
        now: Instant,
        hurry: bool,
        order: &Order,
        monitors: &[Monitor],
        windows: &[(isize, Seen)],
    ) -> bool {
        // For a moment while monitors are being switched there are none at all.
        if monitors.is_empty() {
            return false;
        }
        let before = std::mem::take(&mut self.filled);
        let busy: Vec<Busy> = monitors
            .iter()
            .map(|monitor| {
                let (busy, window) = how_busy(monitor.area, windows);
                let Some(window) = window else { return Busy::Free };
                let filled = (monitor.id.clone(), window);
                // Something that never was in front is no game, but some invisible helper.
                if busy == Busy::Behind && !before.contains(&filled) {
                    return Busy::Free;
                }
                self.filled.push(filled);
                busy
            })
            .collect();
        let sorted = |part| -> Vec<(&Monitor, Busy)> {
            let index = |monitor: &Monitor| monitors.iter().position(|other| std::ptr::eq(other, monitor));
            order
                .sort(part, monitors)
                .into_iter()
                .map(|monitor| (monitor, index(monitor).map_or(Busy::Free, |index| busy[index])))
                .collect()
        };
        let dock = self.dock.look(now, hurry, &sorted(Part::Dock));
        let notch = self.notch.look(now, hurry, &sorted(Part::Notch));
        dock || notch
    }

    /// The id of its monitor, or `None` to hide.
    pub fn at(&self, part: Part) -> Option<&str> {
        match part {
            Part::Dock => self.dock.at.as_deref(),
            Part::Notch => self.notch.at.as_deref(),
        }
    }

    /// The windows that fill a monitor right now.
    pub fn filling(&self) -> impl Iterator<Item = isize> {
        self.filled.iter().map(|(_, window)| *window)
    }

    /// When to look again even if nothing happens.
    pub fn next_wake(&self) -> Option<Instant> {
        [&self.dock, &self.notch].into_iter().filter_map(|home| Some(home.next.as_ref()?.1)).min()
    }
}

/// The dock in the size for this monitor. Always fits, however many apps there are. `make` gets the
/// scale to use.
pub fn dock_layout(area: Edges, scale: f32, make: impl Fn(f32) -> Layout) -> Layout {
    let (width, height) = (area[2] - area[0], area[3] - area[1]);
    let compact = height > width || (width as f32) < NARROW * scale;
    let mut size = if compact { scale * COMPACT } else { scale };
    let mut layout = make(size);
    while layout.width() + 2 * layout.gap > width && layout.icon > 8 {
        size *= 0.97;
        layout = make(size);
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::{AppId, Item};
    use crate::settings;

    const LG: &str = r"\\?\DISPLAY#GSM5BBF#5&1&0&UID1#{g}";
    const ACER: &str = r"\\?\DISPLAY#ACR0001#5&1&0&UID2#{g}";
    const SAMSUNG: &str = r"\\?\DISPLAY#SAM0001#5&1&0&UID3#{g}";

    fn monitor(id: &str, name: &str, area: Edges, primary: bool) -> Monitor {
        Monitor { id: id.into(), name: name.into(), area, scale: 1.0, primary }
    }

    /// The main one, one above it, and an upright one to the left.
    fn three() -> Vec<Monitor> {
        vec![
            monitor(SAMSUNG, "Samsung", [-1080, -300, 0, 1620], false),
            monitor(ACER, "Acer", [320, -1080, 2240, 0], false),
            monitor(LG, "LG ULTRAGEAR", [0, 0, 2560, 1440], true),
        ]
    }

    fn window(number: isize, place: Edges) -> (isize, Seen) {
        (number, Seen { place, maximized: false, on_top: false })
    }

    struct Desk {
        homes: Homes,
        order: Order,
        now: Instant,
        monitors: Vec<Monitor>,
        windows: Vec<(isize, Seen)>,
    }

    impl Desk {
        fn new(monitors: Vec<Monitor>) -> Self {
            let (homes, order) = (Homes::default(), Order::default());
            let mut desk = Self { homes, order, now: Instant::now(), monitors, windows: Vec::new() };
            desk.look();
            desk
        }

        fn look(&mut self) -> bool {
            self.homes.look(self.now, false, &self.order, &self.monitors, &self.windows)
        }

        /// After `windows` have been like this for some time.
        fn show(&mut self, windows: &[(isize, Seen)], millis: u64) {
            self.windows = windows.to_vec();
            self.look();
            self.now += Duration::from_millis(millis);
            if self.homes.next_wake().is_some_and(|at| at <= self.now) {
                self.look();
            }
        }

        fn area(&self, id: &str) -> Edges {
            self.monitors.iter().find(|monitor| monitor.id == id).unwrap().area
        }

        fn game(&self, id: &str) -> (isize, Seen) {
            let number = self.monitors.iter().position(|monitor| monitor.id == id).unwrap();
            window(number as isize + 1, self.area(id))
        }

        fn at(&self) -> (Option<&str>, Option<&str>) {
            (self.homes.at(Part::Dock), self.homes.at(Part::Notch))
        }
    }

    fn ids(order: &Order, part: Part, monitors: &[Monitor]) -> Vec<String> {
        order.sort(part, monitors).into_iter().map(|monitor| monitor.id.clone()).collect()
    }

    #[test]
    fn every_row_with_three_monitors() {
        let rows: [(&[&str], Option<&str>, Option<&str>); 8] = [
            (&[], Some(LG), Some(ACER)),
            (&[LG], Some(ACER), Some(ACER)),
            (&[ACER], Some(LG), Some(LG)),
            (&[SAMSUNG], Some(LG), Some(ACER)),
            (&[LG, ACER], Some(SAMSUNG), Some(SAMSUNG)),
            (&[LG, SAMSUNG], Some(ACER), Some(ACER)),
            (&[ACER, SAMSUNG], Some(LG), Some(LG)),
            (&[LG, ACER, SAMSUNG], None, None),
        ];
        for (games, dock, notch) in rows {
            let mut desk = Desk::new(three());
            let games: Vec<_> = games.iter().map(|id| desk.game(id)).collect();
            desk.show(&games, 0);
            assert_eq!(desk.at(), (dock, notch), "{games:?}");
            desk.show(&[], 1000);
            assert_eq!(desk.at(), (Some(LG), Some(ACER)));
            assert_eq!(desk.homes.next_wake(), None, "nothing may keep ticking");
        }
    }

    #[test]
    fn a_maximized_window_moves_nothing() {
        let mut desk = Desk::new(three());
        let maximized = Seen { place: [-8, -8, 2568, 1448], maximized: true, on_top: false };
        desk.show(&[(1, maximized)], 5000);
        assert_eq!(desk.at(), (Some(LG), Some(ACER)));
    }

    #[test]
    fn comes_back_a_second_after_the_game() {
        let mut desk = Desk::new(three());
        desk.show(&[desk.game(LG)], 60_000);
        desk.show(&[], 900);
        assert_eq!(desk.at().0, Some(ACER));
        assert!(desk.homes.next_wake().is_some());
        desk.now += Duration::from_millis(100);
        assert!(desk.look());
        assert_eq!(desk.at().0, Some(LG));
    }

    #[test]
    fn switching_windows_during_a_game_moves_nothing() {
        let mut desk = Desk::new(three());
        let game = desk.game(LG);
        let (small, elsewhere) = (window(8, [200, 200, 900, 800]), window(9, [400, -900, 900, -300]));
        desk.show(&[game], 1000);
        // A small window in front of it, a click on another monitor, and back.
        for windows in [&[small, game][..], &[elsewhere, game], &[small, elsewhere, game], &[game]] {
            desk.show(windows, 5000);
            assert_eq!(desk.at(), (Some(ACER), Some(ACER)));
        }
        // Minimized for only a moment, twice.
        for windows in [&[small][..], &[game], &[small], &[game]] {
            desk.show(windows, 700);
            assert_eq!(desk.at().0, Some(ACER));
        }
        // Something as big as the monitor hides the game.
        let maximized = Seen { place: [0, 0, 2560, 1392], maximized: true, on_top: false };
        desk.show(&[(7, maximized), game], 1000);
        assert_eq!(desk.at().0, Some(LG));
    }

    #[test]
    fn a_helper_that_never_was_in_front_is_no_game() {
        let mut desk = Desk::new(three());
        let (small, helper) = (window(8, [200, 200, 900, 800]), window(9, [0, 0, 2560, 1440]));
        desk.show(&[small, helper], 1000);
        assert_eq!(desk.at().0, Some(LG));
        // Also not after a real game.
        desk.show(&[desk.game(LG), small, helper], 1000);
        assert_eq!(desk.at().0, Some(ACER));
        desk.show(&[small, helper], 1000);
        assert_eq!(desk.at().0, Some(LG));
    }

    #[test]
    fn with_one_monitor_it_hides_and_comes_back_at_once() {
        let mut desk = Desk::new(vec![monitor(LG, "LG", [0, 0, 1920, 1080], true)]);
        let (game, small) = (desk.game(LG), window(8, [200, 200, 900, 800]));
        assert_eq!(desk.at(), (Some(LG), Some(LG)));
        desk.show(&[game], 0);
        assert_eq!(desk.at(), (None, None));
        desk.show(&[small, game], 0);
        assert_eq!(desk.at(), (Some(LG), Some(LG)));
        desk.show(&[game], 0);
        desk.show(&[], 0);
        assert_eq!(desk.at(), (Some(LG), Some(LG)));
    }

    #[test]
    fn when_all_are_busy_it_shows_where_something_lies_over_the_game() {
        let mut desk = Desk::new(three());
        let games = [desk.game(LG), desk.game(ACER), desk.game(SAMSUNG)];
        desk.show(&games, 1000);
        let small = window(8, [400, -900, 900, -300]);
        desk.show(&[&[small], &games[..]].concat(), 0);
        assert_eq!(desk.at(), (Some(ACER), Some(ACER)));
    }

    /// The main monitor is switched off, so another one becomes the main one and all numbers change.
    #[test]
    fn a_monitor_that_is_switched_off_and_on() {
        let mut desk = Desk::new(three());
        desk.monitors = vec![
            monitor(ACER, "Acer", [0, 0, 1920, 1080], true),
            monitor(SAMSUNG, "Samsung", [-1400, 780, -320, 2700], false),
        ];
        assert!(desk.look());
        assert_eq!(desk.homes.at(Part::Dock), Some(ACER));
        desk.monitors.clear();
        assert!(!desk.look(), "no monitors at all is only a moment");
        desk.monitors = three();
        desk.show(&[], 1000);
        assert_eq!(desk.at(), (Some(LG), Some(ACER)));
    }

    #[test]
    fn a_chosen_order_survives_numbers_sockets_and_missing_monitors() {
        let order = |dock: &[&str]| Order {
            dock: dock.iter().map(|wish| wish.to_string()).collect(),
            notch: vec!["ultragear".into()],
        };
        let chosen = order(&["samsung", r"\\?\DISPLAY#DEL0001#1#{g}", "", ACER]);
        let mut monitors = three();
        assert_eq!(ids(&chosen, Part::Dock, &monitors), [SAMSUNG, ACER, LG]);
        assert_eq!(ids(&chosen, Part::Notch, &monitors)[0], LG);
        // In another socket it has another id, but it is still the only one of its model.
        monitors[0].id = r"\\?\DISPLAY#SAM0001#9&9&0&UID7#{g}".into();
        assert_eq!(ids(&order(&[SAMSUNG]), Part::Dock, &monitors)[0], monitors[0].id);
        // Two of the same model: the exact one wins, wherever it is in the list.
        let twin = r"\\?\DISPLAY#SAM0001#9&9&0&UID8#{g}";
        let both = [monitors[0].clone(), monitor(SAMSUNG, "Samsung", [5000, 0, 6000, 900], false)];
        assert_eq!(ids(&order(&[twin, SAMSUNG]), Part::Dock, &both), [both[0].id.as_str(), SAMSUNG]);
        assert_eq!((label(&both[1], &both), label(&monitors[1], &monitors)), (SAMSUNG, "Acer"));
    }

    #[test]
    fn a_new_order_counts_at_once() {
        let mut desk = Desk::new(three());
        desk.order.dock = vec!["samsung".into()];
        assert!(desk.homes.look(desk.now, true, &desk.order, &desk.monitors, &[]));
        assert_eq!(desk.at().0, Some(SAMSUNG));
    }

    #[test]
    fn usual_order_on_other_computers() {
        let usual = Order::default();
        let laptop = monitor("laptop", "", [0, 0, 1920, 1200], true);
        let below = monitor("below", "", [0, 1200, 2560, 2640], false);
        let right = monitor("right", "", [1920, 0, 3840, 1080], false);
        let pair = [laptop.clone(), below.clone()];
        assert_eq!(ids(&usual, Part::Dock, &pair), ["laptop", "below"]);
        assert_eq!(ids(&usual, Part::Notch, &pair), ["laptop", "below"], "the one below is no place");
        let all = [right, below, laptop];
        assert_eq!(ids(&usual, Part::Dock, &all), ["laptop", "below", "right"]);
        assert_eq!(ids(&usual, Part::Notch, &all), ["right", "laptop", "below"]);
    }

    #[test]
    fn the_dock_always_fits() {
        let settings = settings::Dock::default();
        let app = Item {
            app: AppId::default(),
            name: String::new(),
            launch: String::new(),
            pinned: false,
            windows: Vec::new(),
            active: false,
        };
        let width = |area: Edges, scale: f32, apps: usize| {
            let layout =
                dock_layout(area, scale, |scale| Layout::new(&settings, scale, &vec![app.clone(); apps]));
            assert!(layout.width() <= area[2] - area[0], "{apps} apps in {area:?}");
            layout.icon
        };
        let (wide, upright) = ([0, 0, 2560, 1440], [-1080, -300, 0, 1620]);
        assert_eq!(width(wide, 1.0, 12), 36);
        assert_eq!(width(wide, 1.5, 12), 54);
        assert_eq!(width(upright, 1.0, 12), 31);
        assert!(width(upright, 1.5, 30) < 31);
        width(wide, 1.0, 80);
    }
}
