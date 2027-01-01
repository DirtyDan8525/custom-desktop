//! Turns events into the named values that calendar widgets show. See docs/widgets.md.

use super::date::{DAY, Date, MONTHS, WEEKDAYS};
use super::feed::{Event, When};
use super::month_grid;
use super::stamp::{to_utc, to_wall};
use super::zone::LocalZone;
use crate::widget::Value;

const MOST_EVENTS: usize = 50;
const DAYS_AHEAD: i64 = 60;

/// One calendar, as the person set it up.
pub struct Calendar {
    pub name: String,
    /// A colour from the theme, or `#rrggbb`.
    pub color: String,
    pub events: Vec<Event>,
}

/// The time to ask `read` for: everything on this month's page, and the coming two months.
pub fn window(now: i64, first_weekday: u8, local: &dyn LocalZone) -> (i64, i64) {
    let today = to_wall(now, |utc| local.offset_at(utc)).date;
    let grid = month_grid(today.year, today.month, first_weekday);
    let midnight = |day: i64| to_utc(day * DAY, |utc| local.offset_at(utc));
    (midnight(grid[0].days()), midnight(grid[41].days().max(today.days() + DAYS_AHEAD) + 1))
}

/// Everything under `calendar`. Cheap enough to call every minute.
pub fn values(calendars: &[Calendar], now: i64, first_weekday: u8, local: &dyn LocalZone) -> Value {
    let today = to_wall(now, |utc| local.offset_at(utc)).date;
    let mut all: Vec<(i64, i64, &Event, &Calendar)> = calendars
        .iter()
        .flat_map(|calendar| calendar.events.iter().map(move |event| (event, calendar)))
        .map(|(event, calendar)| {
            let (start, end) = event.when.span(local);
            (start, end, event, calendar)
        })
        .collect();
    all.sort_by_key(|(start, end, event, _)| (*start, *end, event.title.as_str()));

    let upcoming = all.iter().filter(|(start, end, ..)| (*end).max(start + 1) > now);
    let events =
        upcoming.take(MOST_EVENTS).map(|(_, _, event, calendar)| describe(event, calendar, today, local));
    Value::map([
        ("events", Value::List(events.collect())),
        ("month", month(&all, today, first_weekday, local)),
    ])
}

fn day_name(day: Date, today: Date) -> String {
    match day.days() - today.days() {
        ..=0 => "Today".into(),
        1 => "Tomorrow".into(),
        2..=6 => WEEKDAYS[usize::from(day.weekday())].into(),
        _ => format!(
            "{} {} {}",
            &WEEKDAYS[usize::from(day.weekday())][..3],
            &MONTHS[usize::from(day.month) - 1][..3],
            day.day
        ),
    }
}

fn describe(event: &Event, calendar: &Calendar, today: Date, local: &dyn LocalZone) -> Value {
    let wall = |utc| to_wall(utc, |utc| local.offset_at(utc));
    // `start` is only there when a time of day makes sense, and `note` says why when it is not.
    let (day, start, end, note) = match event.when {
        When::Days { first, .. } => (first, Value::Nothing, Value::Nothing, "All day"),
        When::Time { start, end } if wall(start).date < today => {
            (today, Value::Nothing, Value::Time(wall(end)), "Ongoing")
        }
        When::Time { start, end } => (wall(start).date, Value::Time(wall(start)), Value::Time(wall(end)), ""),
    };
    let title = if event.title.is_empty() { "No title" } else { &event.title };
    Value::map([
        ("title", title.into()),
        ("location", event.location.as_str().into()),
        ("day", day_name(day, today).into()),
        ("start", start),
        ("end", end),
        ("note", note.into()),
        ("calendar", calendar.name.as_str().into()),
        ("color", calendar.color.as_str().into()),
    ])
}

fn month(
    all: &[(i64, i64, &Event, &Calendar)],
    today: Date,
    first_weekday: u8,
    local: &dyn LocalZone,
) -> Value {
    let midnight = |date: Date| to_utc(date.days() * DAY, |utc| local.offset_at(utc));
    let days = month_grid(today.year, today.month, first_weekday).map(|date| {
        let (from, to) = (midnight(date), midnight(date.plus(1)));
        let event = all.iter().find(|(start, end, ..)| *start < to && (*end).max(start + 1) > from);
        Value::map([
            ("number", f64::from(date.day).into()),
            ("today", (date == today).into()),
            ("other", (date.month != today.month).into()),
            ("busy", event.is_some().into()),
            ("color", event.map_or(Value::Nothing, |(.., calendar)| calendar.color.as_str().into())),
        ])
    });
    let weekdays = (0..7).map(|day| WEEKDAYS[(day + usize::from(first_weekday)) % 7][..2].into());
    Value::map([
        ("name", MONTHS[usize::from(today.month) - 1].into()),
        ("year", f64::from(today.year).into()),
        ("weekdays", Value::List(weekdays.collect())),
        ("days", Value::List(days.into())),
    ])
}

#[cfg(test)]
mod tests {
    use super::super::stamp::Stamp;
    use super::*;

    fn time(text: &str) -> i64 {
        Stamp::parse(text, None).unwrap().written()
    }

    fn timed(title: &str, start: &str, end: &str) -> Event {
        let when = When::Time { start: time(start), end: time(end) };
        Event { title: title.into(), location: String::new(), when }
    }

    fn text(value: &Value, path: &str) -> String {
        match value.at(path).as_deref() {
            Some(Value::Text(text)) => text.clone(),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn events_from_several_calendars_are_in_order() {
        let day = Date::new(2027, 1, 7).unwrap();
        let work = vec![
            timed("Over", "20270105T080000Z", "20270105T090000Z"),
            timed("Late", "20270105T180000Z", "20270105T190000Z"),
            timed("Long", "20270104T080000Z", "20270105T230000Z"),
        ];
        let home = vec![
            timed("", "20270106T180000Z", "20270106T180000Z"),
            Event {
                title: "Trip".into(),
                location: String::new(),
                when: When::Days { first: day, last: day.plus(1) },
            },
        ];
        let calendars = [
            Calendar { name: "Work".into(), color: "#ff0000".into(), events: work },
            Calendar { name: "Home".into(), color: "accent".into(), events: home },
        ];
        let now = time("20270105T120000Z");
        let value = values(&calendars, now, 6, &|_: i64| 0);
        let titles: Vec<String> = (0..4).map(|at| text(&value, &format!("events.{at}.title"))).collect();
        assert_eq!(titles, ["Long", "Late", "No title", "Trip"]);
        assert_eq!(text(&value, "events.0.note"), "Ongoing");
        assert_eq!(text(&value, "events.1.day"), "Today");
        assert_eq!(text(&value, "events.2.day"), "Tomorrow");
        assert_eq!(text(&value, "events.3.day"), "Thursday");
        assert_eq!(text(&value, "events.3.color"), "accent");
        assert!(value.at("events.4").is_none());
        // The grid starts on 27 December, so 5 January is the tenth square.
        assert_eq!(value.at("month.days.9.today").as_deref(), Some(&Value::Bool(true)));
        assert_eq!(value.at("month.days.9.busy").as_deref(), Some(&Value::Bool(true)));
        assert_eq!(value.at("month.days.10.busy").as_deref(), Some(&Value::Bool(true)));
        assert_eq!(value.at("month.days.14.busy").as_deref(), Some(&Value::Bool(false)));
        assert_eq!(text(&value, "month.weekdays.0"), "Su");
    }

    #[test]
    fn the_window_covers_the_page_and_the_weeks_after() {
        let (from, to) = window(time("20270105T120000Z"), 0, &|_: i64| 0);
        assert_eq!(from, time("20261228T000000Z"));
        assert!(to >= time("20270305T000000Z"));
    }
}
