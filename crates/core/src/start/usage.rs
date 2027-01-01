//! Learns what gets opened. Kept in one small file on this PC and never sent anywhere.
//!
//! Every open adds one point, and points fade to half in two weeks. That makes one number say both
//! how often and how recently. Everything fades equally fast, so waiting never changes the order.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const HALF_LIFE: f64 = 14.0 * 24.0 * 60.0 * 60.0;
/// More than anyone uses, and it keeps the file small.
const LIMIT: usize = 500;
const HEADER: &str = "# What you opened from the Start menu: points, last time, app. Safe to delete.\n";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Opened {
    points: f64,
    /// Seconds since 1970.
    last: u64,
}

impl Opened {
    fn at(self, now: u64) -> f64 {
        self.points * 0.5f64.powf(now.saturating_sub(self.last) as f64 / HALF_LIFE)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    opened: HashMap<String, Opened>,
}

/// Seconds since 1970, for the `now` that everything here asks for.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

impl Usage {
    /// Call this each time something is opened, then `save`.
    pub fn opened(&mut self, id: &str, now: u64) {
        let points = self.points(id, now) + 1.0;
        self.opened.insert(id.to_owned(), Opened { points, last: now });
        self.trim(now);
    }

    /// Zero for something never opened.
    pub fn points(&self, id: &str, now: u64) -> f64 {
        self.opened.get(id).map_or(0.0, |opened| opened.at(now))
    }

    /// Most used first. `keep` leaves out what is pinned or no longer installed.
    pub fn most_used(&self, now: u64, limit: usize, keep: impl Fn(&str) -> bool) -> Vec<&str> {
        let mut list: Vec<_> = self.ranked(now).into_iter().filter(|id| keep(id)).collect();
        list.truncate(limit);
        list
    }

    /// Last opened first.
    pub fn recent(&self, limit: usize, keep: impl Fn(&str) -> bool) -> Vec<&str> {
        let mut list: Vec<_> = self.opened.iter().filter(|(id, _)| keep(id)).collect();
        list.sort_by(|a, b| b.1.last.cmp(&a.1.last).then(a.0.cmp(b.0)));
        list.into_iter().take(limit).map(|(id, _)| id.as_str()).collect()
    }

    fn ranked(&self, now: u64) -> Vec<&str> {
        let mut list: Vec<_> = self.opened.iter().map(|(id, opened)| (opened.at(now), id.as_str())).collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        list.into_iter().map(|(_, id)| id).collect()
    }

    fn trim(&mut self, now: u64) {
        if self.opened.len() > LIMIT {
            let extra: Vec<_> = self.ranked(now).split_off(LIMIT).into_iter().map(str::to_owned).collect();
            for id in extra {
                self.opened.remove(&id);
            }
        }
    }

    /// A damaged line costs only itself. A time in the future, from a wrong clock, becomes now.
    pub fn parse(text: &str, now: u64) -> Self {
        let mut usage = Self::default();
        for line in text.lines() {
            let mut fields = line.splitn(3, '\t');
            let (Some(points), Some(last), Some(id)) = (fields.next(), fields.next(), fields.next()) else {
                continue;
            };
            let (Ok(points), Ok(last)) = (points.parse::<f64>(), last.parse::<u64>()) else { continue };
            if points.is_finite() && points > 0.0 && !id.is_empty() {
                // Fading keeps real points below this.
                let opened = Opened { points: points.min(1e6), last: last.min(now) };
                usage.opened.insert(id.to_owned(), opened);
            }
        }
        usage.trim(now);
        usage
    }

    pub fn to_text(&self, now: u64) -> String {
        let mut text = HEADER.to_owned();
        for id in self.ranked(now) {
            let Opened { points, last } = self.opened[id];
            if !id.contains(['\n', '\r']) {
                text += &format!("{points:.3}\t{last}\t{id}\n");
            }
        }
        text
    }

    /// Never fails. Without a readable file it simply starts learning again.
    pub fn load(path: &Path, now: u64) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => Self::parse(&String::from_utf8_lossy(&bytes), now),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log::warn!("could not read what was opened before: {error}");
                }
                Self::default()
            }
        }
    }

    /// Writes to a second file first, so a crash halfway cannot leave half a file.
    pub fn save(&self, path: &Path, now: u64) -> io::Result<()> {
        let draft = path.with_extension("new");
        std::fs::write(&draft, self.to_text(now))?;
        std::fs::rename(&draft, path)
    }

    /// Forgets everything, on disk too.
    pub fn clear(&mut self, path: &Path) -> io::Result<()> {
        self.opened.clear();
        for file in [path.with_extension("new"), path.to_owned()] {
            match std::fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;
    const NOW: u64 = 1_800_000_000;

    fn temp(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("cd-usage-{}-{name}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    fn all(usage: &Usage, now: u64) -> Vec<&str> {
        usage.most_used(now, 10, |_| true)
    }

    #[test]
    fn points_halve_in_two_weeks() {
        let mut usage = Usage::default();
        assert_eq!(usage.points("a", NOW), 0.0);
        usage.opened("a", NOW);
        usage.opened("a", NOW);
        assert_eq!(usage.points("a", NOW), 2.0);
        assert!((usage.points("a", NOW + 14 * DAY) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_new_habit_overtakes_an_old_one() {
        let mut usage = Usage::default();
        (0..30).for_each(|_| usage.opened("old", NOW));
        (0..5).for_each(|day| usage.opened("new", NOW + (80 + day) * DAY));
        assert_eq!(all(&usage, NOW + 85 * DAY), ["new", "old"]);
    }

    #[test]
    fn waiting_never_changes_the_order() {
        let mut usage = Usage::default();
        (0..3).for_each(|_| usage.opened("often", NOW));
        usage.opened("recent", NOW + 20 * DAY);
        let before = all(&usage, NOW + 20 * DAY);
        assert_eq!(all(&usage, NOW + 90 * DAY), before);
    }

    #[test]
    fn most_used_leaves_out_what_is_pinned() {
        let mut usage = Usage::default();
        for id in ["a", "a", "a", "b", "b", "c"] {
            usage.opened(id, NOW);
        }
        assert_eq!(usage.most_used(NOW, 5, |id| id != "a"), ["b", "c"]);
        assert_eq!(usage.most_used(NOW, 1, |_| true), ["a"]);
    }

    #[test]
    fn recent_is_about_time_only() {
        let mut usage = Usage::default();
        (0..9).for_each(|_| usage.opened("often", NOW));
        usage.opened("later", NOW + 60);
        usage.opened("gone", NOW + 90);
        assert_eq!(usage.recent(5, |id| id != "gone"), ["later", "often"]);
    }

    #[test]
    fn survives_a_restart_and_can_be_cleared() {
        let path = temp("restart");
        let mut usage = Usage::load(&path, NOW);
        usage.opened("{GUID}\\Some App\\app.exe", NOW);
        usage.opened("ms-settings:display", NOW);
        usage.save(&path, NOW).unwrap();
        assert_eq!(Usage::load(&path, NOW), usage);
        usage.clear(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(usage, Usage::default());
        usage.clear(&path).unwrap();
    }

    #[test]
    fn a_damaged_file_keeps_its_good_lines() {
        let path = temp("damaged");
        let mut bytes = b"\xff\xfe\0junk\nNaN\t5\tx\n-1\t5\ty\n2\toops\tz\n3\t5\n".to_vec();
        bytes.extend(format!("2.000\t{NOW}\tgood\n1e99\t99999999999999\tfuture\n4.0\t17").bytes());
        std::fs::write(&path, bytes).unwrap();
        let usage = Usage::load(&path, NOW);
        assert_eq!(usage.opened.len(), 2);
        assert_eq!(usage.points("good", NOW), 2.0);
        assert_eq!(usage.opened["future"].last, NOW);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_file_stays_small() {
        let mut usage = Usage::default();
        usage.opened("favourite", NOW);
        usage.opened("favourite", NOW);
        (0..LIMIT as u64 * 2).for_each(|number| usage.opened(&number.to_string(), NOW + number));
        assert_eq!(usage.opened.len(), LIMIT);
        assert!(usage.points("favourite", NOW) > 1.0);
    }
}
