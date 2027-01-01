//! Turns an iCalendar feed (.ics) into a list of events.
//!
//! Supported: all-day events, exact times, times in a zone the feed describes, daily, weekly,
//! monthly and yearly repeats, and single occurrences that were moved, changed or cancelled.
//!
//! Anything that cannot be worked out for certain is left out and counted in `Feed::skipped`,
//! because a missing event is better than one at the wrong time.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::io::{self, BufRead};

use super::date::{DAY, Date};
use super::lines::{Lines, Property, plain};
use super::rule::Rule;
use super::stamp::{Stamp, duration, to_utc};
use super::zone::{Change, LocalZone, Zone, offset};

const MAX_KEPT: usize = 20_000;

const BAD_DATE: &str = "a date that could not be read";
const BAD_ZONE: &str = "a time zone that the feed does not describe";
const REST_OF_SERIES: &str = "a change to all later repeats";
const TOO_MANY: &str = "too many events at once";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum When {
    /// Whole days, including the last one.
    Days { first: Date, last: Date },
    /// Seconds since 1970, UTC.
    Time { start: i64, end: i64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub title: String,
    pub location: String,
    pub when: When,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    /// The calendar's own name, if the feed gives one. This can be an email address.
    pub name: String,
    /// In order of time.
    pub events: Vec<Event>,
    /// Why events were left out, and how many. Safe to log: it holds no titles.
    pub skipped: BTreeMap<&'static str, usize>,
}

/// None of these hold the address, or anything else from the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedError {
    NotACalendar,
    CutShort,
    TooLarge,
    Unreadable(io::ErrorKind),
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotACalendar => {
                f.write_str("The address did not give a calendar. Check that you copied all of it")
            }
            Self::CutShort => f.write_str("The calendar stopped halfway. It will be tried again later"),
            Self::TooLarge => f.write_str("The calendar is too large"),
            Self::Unreadable(kind) => write!(f, "The calendar could not be read: {kind}"),
        }
    }
}

impl From<io::Error> for FeedError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::FileTooLarge => Self::TooLarge,
            // Only the kind, since the full message could hold the address.
            kind => Self::Unreadable(kind),
        }
    }
}

impl When {
    /// Start and end in seconds since 1970, for sorting and for "is it over yet".
    pub fn span(&self, local: &dyn LocalZone) -> (i64, i64) {
        match self {
            Self::Time { start, end } => (*start, *end),
            Self::Days { first, last } => {
                let midnight = |day: i64| to_utc(day * DAY, |utc| local.offset_at(utc));
                (midnight(first.days()), midnight(last.days() + 1))
            }
        }
    }
}

/// An event as written in the feed.
#[derive(Clone, Default)]
struct Draft {
    id: String,
    title: String,
    location: String,
    start: Option<Stamp>,
    end: Option<Stamp>,
    length: Option<i64>,
    rule: Option<Rule>,
    except: Vec<Stamp>,
    also: Vec<Stamp>,
    /// Set when this replaces one occurrence of a repeating event.
    replaces: Option<Stamp>,
    revision: i64,
    cancelled: bool,
    problem: Option<&'static str>,
}

impl Draft {
    fn read(&mut self, property: &Property, cut: bool) {
        let stamp = |text: &str| Stamp::parse(text, property.zone);
        let stamps = |text: &str| -> Option<Vec<Stamp>> { text.split(',').map(stamp).collect() };
        let value = property.value;
        let fine = match property.name.as_str() {
            "UID" => {
                value.clone_into(&mut self.id);
                true
            }
            "SUMMARY" => {
                self.title = plain(value);
                true
            }
            "LOCATION" => {
                self.location = plain(value);
                true
            }
            "STATUS" => {
                self.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED");
                true
            }
            "SEQUENCE" => {
                self.revision = value.trim().parse().unwrap_or(0);
                true
            }
            "DTSTART" => {
                self.start = stamp(value);
                self.start.is_some()
            }
            "DTEND" => {
                self.end = stamp(value);
                self.end.is_some()
            }
            "DURATION" => {
                self.length = duration(value);
                self.length.is_some()
            }
            "RECURRENCE-ID" => {
                self.replaces = stamp(value);
                if property.range {
                    self.problem = Some(REST_OF_SERIES);
                }
                self.replaces.is_some()
            }
            "RRULE" => {
                let second = self.rule.is_some();
                match Rule::parse(value) {
                    Ok(rule) => self.rule = Some(rule),
                    Err(problem) => self.problem = Some(problem),
                }
                if second || cut {
                    self.problem = Some(super::rule::UNSUPPORTED);
                }
                true
            }
            "EXRULE" => {
                self.problem = Some(super::rule::UNSUPPORTED);
                true
            }
            "EXDATE" | "RDATE" => match stamps(value).filter(|_| !cut) {
                Some(found) if property.name == "EXDATE" => {
                    self.except.extend(found);
                    true
                }
                Some(found) => {
                    self.also.extend(found);
                    true
                }
                None => false,
            },
            _ => true,
        };
        if !fine {
            self.problem.get_or_insert(BAD_DATE);
        }
    }

    /// A rough check that drops most of a large feed right away. Zones are not known yet, so
    /// it allows two days of slack.
    fn may_matter(&self, from: i64, to: i64) -> bool {
        let (from, to) = (from - 2 * DAY, to + 2 * DAY);
        let Some(start) = self.start.as_ref().map(Stamp::written) else { return true };
        let end = self.end.as_ref().map_or(start + self.length.unwrap_or(0) + DAY, Stamp::written);
        let inside = |at: i64| at <= to && at + (end - start).max(0) >= from;
        if self.rule.is_some() || !self.also.is_empty() {
            let until = self.rule.as_ref().and_then(|rule| rule.until.as_ref());
            let over = until.is_some_and(|until| !inside(until.written() + DAY) && until.written() < to);
            return start <= to && (!over || self.also.iter().any(|stamp| inside(stamp.written())));
        }
        inside(start) || self.replaces.as_ref().is_some_and(|stamp| inside(stamp.written()))
    }
}

/// Where in the file we are. Alarms inside events have their own times, which are ignored.
enum Inside {
    Calendar,
    Event(Box<Draft>),
    Zone(String, Zone),
    Change(String, Zone, Change, bool),
}

struct Reader<'a> {
    zones: HashMap<String, Zone>,
    local: &'a dyn LocalZone,
    from: i64,
    to: i64,
    feed: Feed,
}

/// Reads the events that overlap `from` to `to`, in seconds since 1970. `local` is the zone the
/// computer is in. Only those events are kept in memory.
pub fn read(input: impl BufRead, from: i64, to: i64, local: &dyn LocalZone) -> Result<Feed, FeedError> {
    let mut reader = Reader { zones: HashMap::new(), local, from, to, feed: Feed::default() };
    let drafts = reader.drafts(&mut Lines::new(input))?;
    reader.resolve(drafts);
    let mut feed = reader.feed;
    feed.events.sort_by_cached_key(|event| (event.when.span(local), event.title.clone()));
    Ok(feed)
}

impl Reader<'_> {
    fn skip(&mut self, why: &'static str) {
        *self.feed.skipped.entry(why).or_default() += 1;
    }

    fn drafts(&mut self, lines: &mut Lines<impl BufRead>) -> Result<Vec<Draft>, FeedError> {
        let first = lines.next()?.ok_or(FeedError::NotACalendar)?;
        if !first.text.trim_start_matches('\u{feff}').trim().eq_ignore_ascii_case("BEGIN:VCALENDAR") {
            return Err(FeedError::NotACalendar);
        }
        let mut drafts = vec![];
        let mut inside = Inside::Calendar;
        // How deep we are in parts that are not used, such as alarms and tasks.
        let mut ignored = 0;
        loop {
            let line = lines.next()?.ok_or(FeedError::CutShort)?;
            let Some(property) = Property::parse(&line.text) else { continue };
            let block = property.value.trim().to_ascii_uppercase();
            match (property.name.as_str(), block.as_str()) {
                ("BEGIN", _) if ignored > 0 => ignored += 1,
                ("END", _) if ignored > 0 => ignored -= 1,
                _ if ignored > 0 => {}
                ("BEGIN", _) => {
                    inside = match (inside, block.as_str()) {
                        (Inside::Calendar, "VEVENT") => Inside::Event(Box::default()),
                        (Inside::Calendar, "VTIMEZONE") => Inside::Zone(String::new(), Zone::default()),
                        (Inside::Zone(name, zone), "STANDARD" | "DAYLIGHT") => {
                            let change = Change { first: 0, from: 0, to: 0, rule: None, also: vec![] };
                            Inside::Change(name, zone, change, true)
                        }
                        (other, _) => {
                            ignored = 1;
                            other
                        }
                    }
                }
                ("END", _) => {
                    inside = match inside {
                        Inside::Calendar if block == "VCALENDAR" => return Ok(drafts),
                        Inside::Calendar => Inside::Calendar,
                        Inside::Event(draft) => {
                            if draft.may_matter(self.from, self.to) {
                                if drafts.len() < MAX_KEPT {
                                    drafts.push(*draft)
                                } else {
                                    self.skip(TOO_MANY)
                                }
                            }
                            Inside::Calendar
                        }
                        Inside::Zone(name, zone) => {
                            if !zone.changes.is_empty() {
                                self.zones.insert(name, zone);
                            }
                            Inside::Calendar
                        }
                        Inside::Change(name, mut zone, change, fine) => {
                            // A zone that is only half understood would give wrong times.
                            let name =
                                if fine && change.usable() { name } else { format!("{name} (unusable)") };
                            zone.changes.push(change);
                            Inside::Zone(name, zone)
                        }
                    }
                }
                _ => match &mut inside {
                    Inside::Calendar if property.name == "X-WR-CALNAME" => {
                        self.feed.name = plain(property.value)
                    }
                    Inside::Calendar => {}
                    Inside::Event(draft) => draft.read(&property, line.cut),
                    Inside::Zone(name, _) if property.name == "TZID" => property.value.clone_into(name),
                    Inside::Zone(..) => {}
                    Inside::Change(_, _, change, fine) => *fine &= read_change(change, &property).is_some(),
                },
            }
        }
    }

    fn utc(&self, stamp: &Stamp) -> Result<i64, &'static str> {
        match stamp {
            Stamp::Utc(utc) => Ok(*utc),
            Stamp::Zoned(wall, name) => {
                let zone = self.zones.get(name).ok_or(BAD_ZONE)?;
                Ok(to_utc(*wall, |utc| zone.offset_at(utc)))
            }
            Stamp::Day(_) | Stamp::Floating(_) => {
                Ok(to_utc(stamp.written(), |utc| self.local.offset_at(utc)))
            }
        }
    }

    fn resolve(&mut self, drafts: Vec<Draft>) {
        let mut series: HashMap<String, Draft> = HashMap::new();
        let mut changed: HashMap<String, Vec<Draft>> = HashMap::new();
        let mut single = vec![];
        for draft in drafts {
            if draft.replaces.is_some() {
                changed.entry(draft.id.clone()).or_default().push(draft);
            } else if draft.id.is_empty() {
                single.push(draft);
            } else if series.get(&draft.id).is_none_or(|old| old.revision <= draft.revision) {
                series.insert(draft.id.clone(), draft);
            }
        }
        for draft in series.values().chain(&single) {
            let replaced = changed.get(&draft.id).map_or(&[][..], Vec::as_slice);
            if let Err(why) = self.expand(draft, replaced) {
                self.skip(why);
            }
        }
        for mut versions in changed.into_values() {
            versions.sort_by_key(|draft| -draft.revision);
            let mut done = vec![];
            for draft in versions {
                if done.contains(&draft.replaces) {
                    continue;
                }
                if let Err(why) = self.occurrence(&draft, draft.start.as_ref()) {
                    self.skip(why);
                }
                done.push(draft.replaces);
            }
        }
    }

    /// Adds every occurrence of an event, except those that were cancelled or replaced.
    fn expand(&mut self, draft: &Draft, replaced: &[Draft]) -> Result<(), &'static str> {
        if draft.cancelled {
            return Ok(());
        }
        if let Some(why) = draft.problem {
            return Err(why);
        }
        if replaced.iter().any(|other| other.problem == Some(REST_OF_SERIES)) {
            return Ok(());
        }
        let start = draft.start.as_ref().ok_or(BAD_DATE)?;
        let length = self.length(draft)?;
        let mut gone_days = BTreeSet::new();
        let mut gone_times = BTreeSet::new();
        for stamp in draft.except.iter().chain(replaced.iter().filter_map(|other| other.replaces.as_ref())) {
            if matches!((start, stamp), (Stamp::Day(_), _) | (_, Stamp::Day(_))) {
                gone_days.insert(stamp.day());
            } else {
                gone_times.insert(self.utc(stamp)?);
            }
        }

        let days = match &draft.rule {
            None => vec![start.day()],
            Some(rule) => {
                let until = match &rule.until {
                    Some(stamp @ Stamp::Utc(_)) if !matches!(start, Stamp::Day(_)) => Some(self.utc(stamp)?),
                    _ => None,
                };
                let allowed = |day: i64| match (&rule.until, until) {
                    (_, Some(until)) => self.utc(&start.on_day(day)).is_ok_and(|utc| utc <= until),
                    (Some(Stamp::Day(last)), _) => day <= *last,
                    (Some(stamp), _) if matches!(start, Stamp::Day(_)) => day <= stamp.day(),
                    (Some(stamp), _) => start.on_day(day).written() <= stamp.written(),
                    (None, _) => true,
                };
                let from = (self.from - length).div_euclid(DAY) - 2;
                rule.days(start.day(), from, self.to.div_euclid(DAY) + 2, allowed)?
            }
        };
        let mut starts: Vec<Stamp> = days.into_iter().map(|day| start.on_day(day)).collect();
        starts.extend(
            draft
                .also
                .iter()
                .filter(|stamp| matches!(stamp, Stamp::Day(_)) == matches!(start, Stamp::Day(_)))
                .cloned(),
        );
        let mut seen = BTreeSet::new();
        for stamp in starts {
            let utc = self.utc(&stamp)?;
            if !seen.insert(utc) || gone_days.contains(&stamp.day()) || gone_times.contains(&utc) {
                continue;
            }
            self.occurrence(draft, Some(&stamp))?;
        }
        Ok(())
    }

    /// How long an event takes, in seconds. Whole days for an all-day event.
    fn length(&self, draft: &Draft) -> Result<i64, &'static str> {
        let start = draft.start.as_ref().ok_or(BAD_DATE)?;
        let all_day = matches!(start, Stamp::Day(_));
        let length = match (&draft.end, draft.length) {
            (Some(end), _) if all_day => end.written() - start.written(),
            (Some(end), _) => self.utc(end)? - self.utc(start)?,
            (None, Some(length)) => length,
            (None, None) => 0,
        };
        Ok(length.max(if all_day { DAY } else { 0 }))
    }

    fn occurrence(&mut self, draft: &Draft, start: Option<&Stamp>) -> Result<(), &'static str> {
        if draft.cancelled {
            return Ok(());
        }
        if let Some(why) = draft.problem {
            return Err(why);
        }
        let start = start.ok_or(BAD_DATE)?;
        let length = self.length(draft)?;
        let when = match start {
            Stamp::Day(day) => When::Days {
                first: Date::from_days(*day),
                last: Date::from_days(day + length.div_euclid(DAY) - 1),
            },
            timed => {
                let start = self.utc(timed)?;
                When::Time { start, end: start + length }
            }
        };
        let (begins, ends) = when.span(self.local);
        // An event without a length still counts at the moment it starts.
        if begins < self.to && ends.max(begins + 1) > self.from {
            if self.feed.events.len() >= MAX_KEPT {
                return Err(TOO_MANY);
            }
            let (title, location) = (draft.title.clone(), draft.location.clone());
            self.feed.events.push(Event { title, location, when });
        }
        Ok(())
    }
}

fn read_change(change: &mut Change, property: &Property) -> Option<()> {
    match property.name.as_str() {
        "DTSTART" => change.first = Stamp::parse(property.value, None)?.written(),
        "TZOFFSETFROM" => change.from = offset(property.value)?,
        "TZOFFSETTO" => change.to = offset(property.value)?,
        "RRULE" => change.rule = Some(Rule::parse(property.value).ok()?),
        "RDATE" => {
            for part in property.value.split(',') {
                change.also.push(Stamp::parse(part, None)?.written());
            }
        }
        _ => {}
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::date::Wall;

    const ZONE: &str = "BEGIN:VTIMEZONE\nTZID:America/New_York\nX-LIC-LOCATION:America/New_York\n\
        BEGIN:DAYLIGHT\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nTZNAME:EDT\nDTSTART:19700308T020000\n\
        RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\nEND:DAYLIGHT\n\
        BEGIN:STANDARD\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nTZNAME:EST\nDTSTART:19701101T020000\n\
        RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\nEND:STANDARD\nEND:VTIMEZONE\n";

    fn time(text: &str) -> i64 {
        Stamp::parse(text, None).unwrap().written()
    }

    fn read_between(body: &str, from: &str, to: &str) -> Feed {
        let text = format!("BEGIN:VCALENDAR\nX-WR-CALNAME:Test\\, one\n{body}END:VCALENDAR\n");
        read(text.as_bytes(), time(from), time(to), &|_: i64| 0).unwrap()
    }

    /// Events in the first three months of 2027, as "title monthday hourminute".
    fn list(body: &str) -> Vec<String> {
        show(&read_between(body, "20270101T000000", "20270401T000000"))
    }

    fn show(feed: &Feed) -> Vec<String> {
        let show = |event: &Event| match event.when {
            When::Days { first, last } => {
                format!("{} {:02}{:02}-{:02}{:02}", event.title, first.month, first.day, last.month, last.day)
            }
            When::Time { start, .. } => {
                let wall = Wall::from_seconds(start);
                let date = wall.date;
                format!("{} {:02}{:02} {:02}{:02}", event.title, date.month, date.day, wall.hour, wall.minute)
            }
        };
        feed.events.iter().map(show).collect()
    }

    fn event(body: &str) -> String {
        format!("BEGIN:VEVENT\nUID:a@example.com\nSUMMARY:A\n{body}\nEND:VEVENT\n")
    }

    #[test]
    fn an_all_day_event_ends_the_day_before_its_end() {
        let one = event("DTSTART;VALUE=DATE:20270105\nDTEND;VALUE=DATE:20270106");
        assert_eq!(list(&one), ["A 0105-0105"]);
        let three = event("DTSTART;VALUE=DATE:20270105\nDTEND;VALUE=DATE:20270108");
        assert_eq!(list(&three), ["A 0105-0107"]);
        assert_eq!(list(&event("DTSTART;VALUE=DATE:20270105")), ["A 0105-0105"]);
    }

    #[test]
    fn a_repeat_in_a_zone_keeps_its_wall_clock_time_when_the_clocks_change() {
        let body = event(
            "DTSTART;TZID=America/New_York:20270307T090000\nDTEND;TZID=America/New_York:20270307T093000\n\
             RRULE:FREQ=WEEKLY;BYDAY=SU;UNTIL=20270322T035959Z",
        );
        assert_eq!(list(&format!("{ZONE}{body}")), ["A 0307 1400", "A 0314 1300", "A 0321 1300"]);
        // The zone may also come after the event.
        assert_eq!(list(&format!("{body}{ZONE}")).len(), 3);
    }

    #[test]
    fn an_unknown_zone_is_reported_instead_of_guessed() {
        let feed = read_between(
            &event("DTSTART;TZID=Made/Up:20270105T090000"),
            "20270101T000000",
            "20270201T000000",
        );
        assert!(feed.events.is_empty());
        assert_eq!(feed.skipped[BAD_ZONE], 1);
    }

    #[test]
    fn times_without_a_zone_follow_the_computer() {
        let text = format!("BEGIN:VCALENDAR\n{}END:VCALENDAR\n", event("DTSTART:20270105T090000"));
        let feed =
            read(text.as_bytes(), time("20270101T000000"), time("20270201T000000"), &|_: i64| 7200).unwrap();
        assert_eq!(show(&feed), ["A 0105 0700"]);
    }

    #[test]
    fn cancelled_and_moved_occurrences() {
        let master = event(
            "DTSTART:20270104T100000Z\nDTEND:20270104T110000Z\nRRULE:FREQ=WEEKLY;COUNT=5\nEXDATE:20270111T100000Z",
        );
        let moved = "BEGIN:VEVENT\nUID:a@example.com\nSUMMARY:Moved\nDTSTART:20270120T150000Z\n\
            RECURRENCE-ID:20270118T100000Z\nEND:VEVENT\n";
        let cancelled = "BEGIN:VEVENT\nUID:a@example.com\nSTATUS:CANCELLED\nDTSTART:20270125T100000Z\n\
            RECURRENCE-ID:20270125T100000Z\nEND:VEVENT\n";
        let wanted = ["A 0104 1000", "Moved 0120 1500", "A 0201 1000"];
        assert_eq!(list(&format!("{master}{moved}{cancelled}")), wanted);
        // Google writes the changed one first.
        assert_eq!(list(&format!("{moved}{cancelled}{master}")), wanted);
    }

    #[test]
    fn an_occurrence_moved_out_of_view_leaves_its_old_place() {
        let master = event("DTSTART:20270104T100000Z\nRRULE:FREQ=WEEKLY;COUNT=2");
        let moved = "BEGIN:VEVENT\nUID:a@example.com\nDTSTART:20280120T150000Z\n\
            RECURRENCE-ID:20270111T100000Z\nEND:VEVENT\n";
        assert_eq!(list(&format!("{master}{moved}")), ["A 0104 1000"]);
    }

    #[test]
    fn an_all_day_repeat_with_a_day_removed() {
        let body = event("DTSTART;VALUE=DATE:20200105\nRRULE:FREQ=MONTHLY\nEXDATE;VALUE=DATE:20270205");
        assert_eq!(list(&body), ["A 0105-0105", "A 0305-0305"]);
    }

    #[test]
    fn occurrences_without_their_series_are_shown() {
        // A calendar shared as free or busy looks like this.
        let body = event("DTSTART:20270105T100000Z\nRECURRENCE-ID:20270105T100000Z")
            + &event("DTSTART:20270112T100000Z\nRECURRENCE-ID:20270112T100000Z");
        assert_eq!(list(&body), ["A 0105 1000", "A 0112 1000"]);
    }

    #[test]
    fn only_the_newest_version_counts() {
        let body =
            event("DTSTART:20270105T100000Z\nSEQUENCE:2") + &event("DTSTART:20270106T100000Z\nSEQUENCE:1");
        assert_eq!(list(&body), ["A 0105 1000"]);
    }

    #[test]
    fn alarms_and_tasks_are_ignored() {
        let body = event(
            "DTSTART:20270105T100000Z\nBEGIN:VALARM\nSUMMARY:Wrong\nDURATION:PT9H\nEND:VALARM\nLOCATION:Room",
        ) + "BEGIN:VTODO\nDTSTART:20270107T100000Z\nSUMMARY:Task\nEND:VTODO\n";
        let feed = read_between(&body, "20270101T000000", "20270201T000000");
        assert_eq!(show(&feed), ["A 0105 1000"]);
        assert_eq!((feed.name.as_str(), feed.events[0].location.as_str()), ("Test, one", "Room"));
    }

    #[test]
    fn what_cannot_be_followed_is_counted() {
        let body = event("DTSTART:20270105T100000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=3")
            + "BEGIN:VEVENT\nUID:b\nDTSTART:nonsense\nEND:VEVENT\n";
        let feed = read_between(&body, "20270101T000000", "20270201T000000");
        assert!(feed.events.is_empty());
        assert_eq!(feed.skipped.values().sum::<usize>(), 2);
    }

    #[test]
    fn a_change_to_all_later_repeats_is_not_guessed() {
        let body = event("DTSTART:20270104T100000Z\nRRULE:FREQ=DAILY")
            + &event("DTSTART:20270106T120000Z\nRECURRENCE-ID;RANGE=THISANDFUTURE:20270106T100000Z");
        let feed = read_between(&body, "20270101T000000", "20270201T000000");
        assert!(feed.events.is_empty());
        assert_eq!(feed.skipped[REST_OF_SERIES], 1);
    }

    #[test]
    fn extra_dates() {
        let body = event("DTSTART:20270104T100000Z\nRDATE:20270106T120000Z,20270104T100000Z");
        assert_eq!(list(&body), ["A 0104 1000", "A 0106 1200"]);
    }

    #[test]
    fn an_event_still_going_on_is_kept() {
        let body = event("DTSTART:20261230T100000Z\nDTEND:20270102T100000Z");
        assert_eq!(list(&body), ["A 1230 1000"]);
        let repeating = event(
            "DTSTART:20261223T100000Z\nDTEND:20270102T100000Z\nRRULE:FREQ=MONTHLY;UNTIL=20261224T000000Z",
        );
        assert_eq!(list(&repeating), ["A 1223 1000"]);
    }

    #[test]
    fn a_page_or_half_a_feed_is_an_error() {
        let read = |text: &str| read(text.as_bytes(), 0, 1, &|_: i64| 0).map(|_| ());
        assert_eq!(read("<html>Sign in</html>"), Err(FeedError::NotACalendar));
        assert_eq!(read(""), Err(FeedError::NotACalendar));
        assert_eq!(read("BEGIN:VCALENDAR\nBEGIN:VEVENT\n"), Err(FeedError::CutShort));
        assert_eq!(read("BEGIN:VCALENDAR\nEND:VCALENDAR"), Ok(()));
    }

    #[test]
    fn a_large_feed_keeps_only_what_is_needed() {
        /// Writes old events on the fly, so the test itself does not hold them either.
        struct Endless(u32, io::Cursor<Vec<u8>>);
        impl io::Read for Endless {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let size = self.1.read(out)?;
                if size > 0 || self.0 == 0 {
                    return Ok(size);
                }
                self.0 -= 1;
                let text = match self.0 {
                    0 => "END:VCALENDAR\n".to_owned(),
                    n => format!(
                        "BEGIN:VEVENT\nUID:{n}\nDTSTART:20150101T000000Z\nDESCRIPTION:{}\nEND:VEVENT\n",
                        "x".repeat(300)
                    ),
                };
                self.1 = io::Cursor::new(text.into_bytes());
                self.1.read(out)
            }
        }
        let input = io::BufReader::new(Endless(100_000, io::Cursor::new(b"BEGIN:VCALENDAR\n".to_vec())));
        let mut reader = Reader {
            zones: HashMap::new(),
            local: &|_: i64| 0,
            from: time("20270101"),
            to: time("20270201"),
            feed: Feed::default(),
        };
        assert!(reader.drafts(&mut Lines::new(input)).unwrap().is_empty());
    }

    #[test]
    fn damaged_feeds_never_panic() {
        let good = format!(
            "BEGIN:VCALENDAR\n{ZONE}{}{}END:VCALENDAR\n",
            event(
                "DTSTART;TZID=America/New_York:20270307T090000\nDURATION:PT1H\nRRULE:FREQ=MONTHLY;BYDAY=2TU,-1FR;COUNT=9"
            ),
            event("DTSTART:20270106T120000Z\nRECURRENCE-ID:20270106T100000Z\nEXDATE:20270106T100000Z"),
        );
        let mut dice = 1u64;
        let mut roll = |below: usize| {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 33) as usize % below
        };
        for _ in 0..3000 {
            let mut bytes = good.clone().into_bytes();
            for _ in 0..=roll(4) {
                let at = roll(bytes.len());
                match roll(3) {
                    0 => bytes[at] = b"09-;:=,TZ\n \xff"[roll(12)],
                    1 => drop(bytes.drain(at..(at + 1 + roll(20)).min(bytes.len()))),
                    _ => bytes.insert(at, b"9-,\n\xc3"[roll(5)]),
                }
            }
            let _ = super::read(&bytes[..], time("20270101T000000"), time("20270401T000000"), &|_: i64| 0);
        }
    }
}
