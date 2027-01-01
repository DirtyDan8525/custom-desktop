//! Calendar data: the month grid, and events from calendar feeds.
//!
//! How to use it: keep each address as a `FeedAddress`, download it every 15 minutes or so, give
//! the download to `read`, and give all calendars to `values` to fill the calendar widgets.

mod address;
mod date;
mod feed;
mod lines;
mod rule;
mod stamp;
mod values;
mod zone;

pub use address::FeedAddress;
pub use date::{DAY, Date, MONTHS, WEEKDAYS, Wall, days_in_month};
pub use feed::{Event, Feed, FeedError, When, read};
pub use stamp::{to_utc, to_wall};
pub use values::{Calendar, values, window};
pub use zone::LocalZone;

/// The 42 days, six weeks, that show a month. `first_weekday` is 0 for Monday up to 6 for Sunday.
pub fn month_grid(year: i32, month: u8, first_weekday: u8) -> [Date; 42] {
    let month = month.clamp(1, 12);
    let first = Date { year, month, day: 1 };
    let before = (first.weekday() + 7 - first_weekday % 7) % 7;
    std::array::from_fn(|at| first.plus(at as i64 - i64::from(before)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_starts_on_the_chosen_day() {
        for first_weekday in 0..7 {
            for month in 1..=12 {
                let grid = month_grid(2027, month, first_weekday);
                assert_eq!(grid[0].weekday(), first_weekday);
                let inside = grid.iter().filter(|date| date.month == month).count();
                assert_eq!(inside, usize::from(days_in_month(2027, month)));
                assert!(grid[..7].iter().any(|date| date.day == 1 && date.month == month));
            }
        }
    }

    #[test]
    fn january_2027_from_sunday() {
        let grid = month_grid(2027, 1, 6);
        assert_eq!(grid[0], Date { year: 2026, month: 12, day: 27 });
        assert_eq!(grid[5], Date { year: 2027, month: 1, day: 1 });
    }
}
