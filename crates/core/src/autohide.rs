//! When the dock gets out of the way. No Windows in here.
//!
//! Report what happened with the time it happened, and sleep until `next_wake`.

use std::time::{Duration, Instant};

use crate::screen::{Edges, Seen};

/// Time to get from the edge of the screen to the dock.
const REACH: Duration = Duration::from_millis(900);
/// Time to come back after leaving the dock by accident.
const LEAVE: Duration = Duration::from_millis(450);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// On screen.
    Out,
    /// Below the edge of the screen, and back when the mouse touches that.
    Tucked,
    /// A game or a film fills the screen. Nothing brings the dock back before that ends.
    Gone,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AutoHide {
    /// Get out of the way of windows.
    pub enabled: bool,
    pub fullscreen: bool,
    /// A window wants to be where the dock is.
    crowded: bool,
    hovered: bool,
    menu: bool,
    /// Stays at least until then.
    until: Option<Instant>,
}

impl AutoHide {
    pub fn place(&self, now: Instant) -> Place {
        let wanted = self.hovered || self.menu || self.until.is_some_and(|until| until > now);
        match () {
            _ if self.fullscreen => Place::Gone,
            _ if self.enabled && self.crowded && !wanted => Place::Tucked,
            _ => Place::Out,
        }
    }

    /// When `place` changes by itself.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let counts = self.enabled && self.crowded && !self.hovered && !self.menu && !self.fullscreen;
        self.until.filter(|until| counts && *until > now)
    }

    pub fn set_crowded(&mut self, crowded: bool) {
        self.crowded = crowded;
    }

    /// The mouse touched the edge of the screen that the dock is behind.
    pub fn edge_touched(&mut self, now: Instant) {
        if !self.fullscreen {
            self.until = Some(now + REACH);
        }
    }

    pub fn mouse_entered(&mut self) {
        self.hovered = true;
    }

    pub fn mouse_left(&mut self, now: Instant) {
        if std::mem::take(&mut self.hovered) {
            self.until = Some(now + LEAVE);
        }
    }

    pub fn set_menu(&mut self, now: Instant, open: bool) {
        if std::mem::replace(&mut self.menu, open) && !open {
            self.until = Some(now + LEAVE);
        }
    }
}

/// Whether any of these windows lies over the place where the dock rests.
pub fn is_crowded(dock: Edges, windows: &[Seen]) -> bool {
    windows.iter().any(|window| {
        let [left, top, right, bottom] = window.place;
        left < dock[2] && right > dock[0] && top < dock[3] && bottom > dock[1]
    })
}

/// What the dock stands on: the edge of the screen, or the Windows taskbar if that is on the same
/// edge. An automatically hidden taskbar keeps a thin line on screen, which does not count.
pub fn floor(whole: Edges, free: Edges, taskbar: Option<Edges>) -> i32 {
    const THIN: i32 = 6;
    let on_this_edge = |bar: &Edges| {
        let wide = bar[2] - bar[0] > bar[3] - bar[1];
        let here = bar[0] < whole[2] && bar[2] > whole[0] && bar[1] < whole[3] && bar[3] >= whole[3];
        wide && here && whole[3] - bar[1] > THIN
    };
    taskbar.filter(on_this_edge).map_or(free[3], |bar| bar[1].min(free[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Edges = [0, 0, 2560, 1440];
    const DOCK: Edges = [1100, 1356, 1460, 1428];
    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn seen(place: Edges) -> Seen {
        Seen { place, maximized: false, on_top: false }
    }

    fn crowded() -> AutoHide {
        AutoHide { enabled: true, crowded: true, ..Default::default() }
    }

    #[test]
    fn stays_out_until_a_window_needs_the_room() {
        let now = Instant::now();
        let mut dock = AutoHide { enabled: true, ..Default::default() };
        assert_eq!(dock.place(now), Place::Out);
        dock.set_crowded(true);
        assert_eq!((dock.place(now), dock.next_wake(now)), (Place::Tucked, None));
        dock.set_crowded(false);
        assert_eq!(dock.place(now), Place::Out);
    }

    #[test]
    fn can_be_switched_off() {
        let dock = AutoHide { enabled: false, ..crowded() };
        assert_eq!(dock.place(Instant::now()), Place::Out);
    }

    #[test]
    fn touching_the_edge_brings_it_back_for_a_moment() {
        let now = Instant::now();
        let mut dock = crowded();
        dock.edge_touched(now);
        assert_eq!(dock.place(now), Place::Out);
        let wake = dock.next_wake(now).unwrap();
        assert_eq!(dock.place(wake), Place::Tucked);
        assert_eq!(dock.next_wake(wake), None, "nothing may keep ticking while it is away");
    }

    #[test]
    fn stays_while_hovered_and_a_little_longer() {
        let now = Instant::now();
        let mut dock = crowded();
        dock.edge_touched(now);
        dock.mouse_entered();
        assert_eq!((dock.place(now + MS(60_000)), dock.next_wake(now)), (Place::Out, None));
        let left = now + MS(60_000);
        dock.mouse_left(left);
        assert_eq!(dock.place(left + MS(200)), Place::Out);
        assert_eq!(dock.place(left + MS(500)), Place::Tucked);
    }

    #[test]
    fn stays_while_its_menu_is_open() {
        let now = Instant::now();
        let mut dock = crowded();
        dock.mouse_entered();
        dock.set_menu(now, true);
        dock.mouse_left(now);
        assert_eq!(dock.place(now + MS(30_000)), Place::Out);
        dock.set_menu(now + MS(30_000), false);
        assert_eq!(dock.place(now + MS(30_100)), Place::Out);
        assert_eq!(dock.place(now + MS(31_000)), Place::Tucked);
    }

    #[test]
    fn nothing_brings_it_back_during_a_game() {
        let now = Instant::now();
        let mut dock = AutoHide { fullscreen: true, ..crowded() };
        dock.edge_touched(now);
        assert_eq!((dock.place(now), dock.next_wake(now)), (Place::Gone, None));
        dock.fullscreen = false;
        assert_eq!(dock.place(now), Place::Tucked, "the touch during the game does not count");
    }

    #[test]
    fn only_windows_over_the_dock_count() {
        assert!(!is_crowded(DOCK, &[seen([0, 0, 2560, 1356]), seen([0, 1300, 1100, 1440])]));
        assert!(is_crowded(DOCK, &[seen([80, 80, 500, 500]), seen(SCREEN)]));
        assert!(is_crowded(DOCK, &[seen([1400, 900, 2000, 1360])]));
        // A maximized window on the screen to the right.
        assert!(!is_crowded(DOCK, &[seen([2560, 0, 4480, 1080])]));
    }

    #[test]
    fn stands_on_the_taskbar_if_there_is_one() {
        let free = [0, 0, 2560, 1392];
        assert_eq!(floor(SCREEN, free, Some([0, 1392, 2560, 1440])), 1392);
        assert_eq!(floor(SCREEN, SCREEN, None), 1440);
        // Hidden automatically, and then called back by the mouse.
        assert_eq!(floor(SCREEN, SCREEN, Some([0, 1438, 2560, 1486])), 1440);
        assert_eq!(floor(SCREEN, SCREEN, Some([0, 1392, 2560, 1440])), 1392);
        // On the left, and on another screen.
        assert_eq!(floor(SCREEN, [60, 0, 2560, 1440], Some([0, 0, 60, 1440])), 1440);
        assert_eq!(floor(SCREEN, SCREEN, Some([2560, 1392, 4480, 1440])), 1440);
    }
}
