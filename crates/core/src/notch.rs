//! What the notch shows and when. No drawing and no Windows here.
//!
//! Nothing runs by itself. Report what happened with the time it happened, and sleep until
//! `next_wake`, then call `tick`. Every call returns true when the picture has to change.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::alerts::Alert;
use crate::clocks::Ring;
use crate::lists::Page;
use crate::private::Private;

/// How long things take. The defaults are meant to stay out of the way.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub message_for: Duration,
    pub song_for: Duration,
    /// A device, the charger or the battery, and the volume after its last change.
    pub alert_for: Duration,
    pub volume_for: Duration,
    /// How long the files stay open after one was put down there.
    pub after_drop: Duration,
    /// New messages keep their pop-up alive, but never longer than this in total.
    pub longest: Duration,
    /// A song has to stay this long before it is shown, so quick skips only show the last one.
    pub song_settle: Duration,
    /// A song that plays again after a longer pause than this is shown again.
    pub long_pause: Duration,
    /// The cursor has to rest this long before the notch opens. Passing through does nothing.
    pub hover_open: Duration,
    /// How long the cursor may leave an open notch before it closes.
    pub leave_close: Duration,
    /// A pop-up stays at least this long after the cursor leaves it.
    pub leave_popup: Duration,
    /// A message that could not be shown within this time is not news any more.
    pub stale_after: Duration,
    /// More waiting chats than this and the oldest is dropped.
    pub most_waiting: usize,
    /// Hovering while music plays shows the small player instead of the quick settings.
    pub player_on_hover: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            message_for: Duration::from_secs(5),
            song_for: Duration::from_secs(3),
            alert_for: Duration::from_secs(4),
            volume_for: Duration::from_millis(1500),
            after_drop: Duration::from_secs(3),
            longest: Duration::from_secs(12),
            song_settle: Duration::from_millis(400),
            long_pause: Duration::from_secs(5),
            hover_open: Duration::from_millis(350),
            leave_close: Duration::from_millis(400),
            leave_popup: Duration::from_secs(1),
            stale_after: Duration::from_secs(20),
            most_waiting: 3,
            player_on_hover: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The app it came from, such as Discord.
    pub app: String,
    /// Who or where it is from. Messages with the same app and chat share one pop-up.
    pub chat: Private,
    pub text: Private,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub title: Private,
    pub artist: Private,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    /// The newest message of a chat, and how many arrived for this pop-up.
    Message {
        message: Message,
        count: u32,
    },
    Song(Song),
    Alert(Alert),
}

#[derive(Debug, PartialEq)]
pub enum View<'a> {
    /// Resting. Only the clock.
    Clock,
    Popup(&'a Popup),
    /// A timer or a reminder is due. Stays until it is answered.
    Ring(&'a Ring),
    /// The small music player.
    Player,
    /// The quick settings are open.
    Expanded,
    /// A list inside the quick settings.
    List(Page),
    /// Nothing at all, because something is fullscreen.
    Hidden,
}

enum Now {
    Clock,
    Popup {
        popup: Popup,
        since: Instant,
        until: Instant,
    },
    /// The first of `rings`.
    Ring,
    /// Pinned means it was clicked, so it stays open when the cursor leaves.
    Expanded {
        player: bool,
        /// The list that is open.
        page: Option<Page>,
        pinned: bool,
        close_at: Option<Instant>,
    },
}

struct Waiting {
    message: Message,
    count: u32,
    since: Instant,
}

pub struct Notch {
    rules: Rules,
    now: Now,
    waiting: VecDeque<Waiting>,
    /// Alerts that could not be shown yet.
    alerts: VecDeque<(Alert, Instant)>,
    rings: VecDeque<Ring>,
    /// The song he already knows about. `None` until the first report after starting.
    known: Option<Option<Song>>,
    /// Whether music plays right now, whatever song it is.
    playing: bool,
    /// Whether anything has played since the start that he has been told about.
    heard: bool,
    silent_since: Option<Instant>,
    settling: Option<(Song, Instant)>,
    hovered: bool,
    open_at: Option<Instant>,
    fullscreen: bool,
    do_not_disturb: bool,
    /// Goes up whenever the picture changes.
    version: u64,
}

impl Notch {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            now: Now::Clock,
            waiting: VecDeque::new(),
            alerts: VecDeque::new(),
            rings: VecDeque::new(),
            known: None,
            playing: false,
            heard: false,
            silent_since: None,
            settling: None,
            hovered: false,
            open_at: None,
            fullscreen: false,
            do_not_disturb: false,
            version: 0,
        }
    }

    /// After the user changed the settings. Anything already on screen keeps its old timing.
    pub fn set_rules(&mut self, rules: Rules) {
        self.rules = rules;
    }

    pub fn view(&self) -> View<'_> {
        match &self.now {
            _ if self.fullscreen => View::Hidden,
            Now::Clock => View::Clock,
            Now::Ring => self.rings.front().map_or(View::Clock, View::Ring),
            Now::Popup { popup, .. } => View::Popup(popup),
            Now::Expanded { player: true, .. } => View::Player,
            Now::Expanded { page: Some(page), .. } => View::List(*page),
            Now::Expanded { .. } => View::Expanded,
        }
    }

    /// Whether a click opened it, so that it stays until a click somewhere else.
    pub fn is_pinned(&self) -> bool {
        !self.fullscreen && matches!(self.now, Now::Expanded { pinned: true, .. })
    }

    /// When to call `tick`, or `None` to sleep until something happens. The minute changing on
    /// the clock is not included.
    pub fn next_wake(&self) -> Option<Instant> {
        let shown = match &self.now {
            Now::Popup { until, .. } if !self.hovered => Some(*until),
            Now::Expanded { close_at, .. } => *close_at,
            _ => None,
        };
        let settled = self.settling.as_ref().map(|(_, at)| *at);
        [shown, settled, self.open_at].into_iter().flatten().min()
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        self.change(now, |_| {})
    }

    pub fn message(&mut self, now: Instant, message: Message) -> bool {
        self.change(now, |notch| notch.add_message(now, message))
    }

    /// Something happened to the PC. Nothing of it is shown later than `stale_after`.
    pub fn alert(&mut self, now: Instant, alert: Alert) -> bool {
        self.change(now, |notch| notch.add_alert(now, alert))
    }

    /// Something is due. It waits for the end of a game and until he is done with an open notch.
    pub fn ring(&mut self, now: Instant, rings: impl IntoIterator<Item = Ring>) -> bool {
        self.change(now, |notch| notch.rings.extend(rings))
    }

    /// He clicked the alert away. Returns what it was about.
    pub fn answer(&mut self, now: Instant) -> Option<Ring> {
        let mut answered = None;
        self.change(now, |notch| {
            if matches!(notch.now, Now::Ring) {
                answered = notch.rings.pop_front();
                notch.show(Now::Clock);
            }
        });
        answered
    }

    /// Files are held over the notch. Opens the place for them.
    pub fn drag_over(&mut self, now: Instant) -> bool {
        self.change(now, |notch| {
            notch.open_at = None;
            match &mut notch.now {
                _ if notch.fullscreen => {}
                Now::Expanded { page: Some(Page::Files), close_at, .. } => *close_at = None,
                _ => {
                    let page = Some(Page::Files);
                    notch.show(Now::Expanded { player: false, page, pinned: false, close_at: None })
                }
            }
        })
    }

    /// They went away, or he let go of them here. Then there is time to see them arrive.
    pub fn drag_over_ended(&mut self, now: Instant, dropped: bool) -> bool {
        self.change(now, |notch| {
            // Windows does not tell about the mouse during a drag.
            notch.hovered = false;
            let wait = if dropped { notch.rules.after_drop } else { notch.rules.leave_close };
            if let Now::Expanded { page: Some(Page::Files), pinned: false, close_at, .. } = &mut notch.now {
                *close_at = Some(now + wait);
            }
        })
    }

    /// Call for every media change, also for pausing and for nothing playing. Shows a song that is
    /// new to him and really playing, and one he starts again after a longer pause. The first call
    /// only says what was already on.
    pub fn now_playing(&mut self, now: Instant, song: Option<Song>, playing: bool) -> bool {
        self.change(now, |notch| notch.add_song(now, song, playing))
    }

    pub fn cursor_entered(&mut self, now: Instant) -> bool {
        self.change(now, |notch| {
            if notch.fullscreen || notch.hovered {
                return;
            }
            notch.hovered = true;
            match &mut notch.now {
                Now::Clock => notch.open_at = Some(now + notch.rules.hover_open),
                // Resting on a song opens the player. A message stays readable instead.
                Now::Popup { popup: Popup::Song(_) | Popup::Alert(_), .. } => {
                    notch.open_at = Some(now + notch.rules.hover_open)
                }
                Now::Popup { .. } | Now::Ring => {}
                Now::Expanded { close_at, .. } => *close_at = None,
            }
        })
    }

    pub fn cursor_left(&mut self, now: Instant) -> bool {
        self.change(now, |notch| {
            if !notch.hovered {
                return;
            }
            notch.hovered = false;
            notch.open_at = None;
            match &mut notch.now {
                Now::Clock | Now::Ring => {}
                Now::Popup { until, .. } => *until = (*until).max(now + notch.rules.leave_popup),
                Now::Expanded { pinned: false, close_at, .. } => {
                    *close_at = Some(now + notch.rules.leave_close)
                }
                Now::Expanded { .. } => {}
            }
        })
    }

    /// A click on the notch itself, not on a button in it. Opens the quick settings, also from the
    /// player. Keeps them open if hovering opened them, and closes them if a click opened them.
    pub fn clicked(&mut self, now: Instant) -> bool {
        self.change(now, |notch| {
            if notch.fullscreen {
                return;
            }
            notch.open_at = None;
            match &mut notch.now {
                // A click between two rows or next to a button is a miss.
                Now::Expanded { page: Some(_), .. } | Now::Ring => {}
                Now::Expanded { pinned: true, .. } => notch.show(Now::Clock),
                Now::Expanded { player: false, pinned, close_at, .. } => (*pinned, *close_at) = (true, None),
                _ => notch.show(Now::Expanded { player: false, page: None, pinned: true, close_at: None }),
            }
        })
    }

    /// Opens one of the lists, which stays open when the cursor leaves.
    pub fn open_list(&mut self, now: Instant, page: Page) -> bool {
        self.change(now, |notch| {
            if matches!(notch.now, Now::Expanded { .. }) && !notch.fullscreen {
                notch.open_at = None;
                notch.show(Now::Expanded { player: false, page: Some(page), pinned: true, close_at: None });
            }
        })
    }

    /// From a list to the quick settings, and from there to the clock.
    pub fn back(&mut self, now: Instant) -> bool {
        if matches!(self.now, Now::Expanded { page: None, .. }) {
            return self.dismiss(now);
        }
        self.change(now, |notch| {
            if matches!(notch.now, Now::Expanded { .. }) {
                notch.show(Now::Expanded { player: false, page: None, pinned: true, close_at: None });
            }
        })
    }

    /// Back to the clock: Escape, a click somewhere else, or a click that closes a pop-up.
    pub fn dismiss(&mut self, now: Instant) -> bool {
        self.change(now, |notch| {
            notch.open_at = None;
            if !matches!(notch.now, Now::Clock) {
                notch.show(Now::Clock);
            }
        })
    }

    pub fn set_fullscreen(&mut self, now: Instant, on: bool) -> bool {
        self.change(now, |notch| {
            if notch.fullscreen == on {
                return;
            }
            notch.fullscreen = on;
            notch.version += 1;
            notch.hush();
            // Windows does not always tell us that the cursor left a window that was hidden.
            notch.hovered = false;
            notch.open_at = None;
            notch.now = Now::Clock;
        })
    }

    /// No messages. Songs still show, because he starts those himself.
    pub fn set_do_not_disturb(&mut self, now: Instant, on: bool) -> bool {
        self.change(now, |notch| {
            if notch.do_not_disturb == on {
                return;
            }
            notch.do_not_disturb = on;
            notch.waiting.clear();
            if matches!(notch.now, Now::Popup { popup: Popup::Message { .. }, .. }) {
                notch.show(Now::Clock);
            }
        })
    }

    /// Deals with anything that was due before and after the event itself.
    fn change(&mut self, now: Instant, event: impl FnOnce(&mut Self)) -> bool {
        let before = self.version;
        self.advance(now);
        event(self);
        self.advance(now);
        self.version != before
    }

    fn advance(&mut self, now: Instant) {
        if self.open_at.is_some_and(|at| at <= now) {
            self.open_at = None;
            let player = self.playing && self.rules.player_on_hover;
            self.show(Now::Expanded { player, page: None, pinned: false, close_at: None });
        }
        let over = match &self.now {
            Now::Popup { until, .. } => !self.hovered && *until <= now,
            Now::Expanded { close_at, .. } => close_at.is_some_and(|at| at <= now),
            Now::Clock | Now::Ring => false,
        };
        if over {
            self.show(Now::Clock);
        }
        if self.settling.as_ref().is_some_and(|(_, at)| *at <= now)
            && let Some((song, _)) = self.settling.take()
        {
            self.show_song(now, song);
        }
        let stale_after = self.rules.stale_after;
        self.waiting.retain(|waiting| now.saturating_duration_since(waiting.since) < stale_after);
        self.alerts.retain(|(_, since)| now.saturating_duration_since(*since) < stale_after);
        let free = match &self.now {
            Now::Clock => self.open_at.is_none(),
            Now::Popup { popup, .. } => is_light(popup),
            Now::Expanded { page, .. } => *page == Some(Page::Timers),
            Now::Ring => false,
        };
        if free && !self.fullscreen && !self.rings.is_empty() {
            self.show(Now::Ring);
        }
        if matches!(self.now, Now::Clock)
            && self.open_at.is_none()
            && let Some((alert, _)) = self.alerts.pop_front()
        {
            self.pop_up(now, Popup::Alert(alert), self.rules.alert_for);
        }
        // A pop-up would pull the notch away from a cursor that is about to open it.
        if matches!(self.now, Now::Clock)
            && self.open_at.is_none()
            && let Some(Waiting { message, count, .. }) = self.waiting.pop_front()
        {
            self.pop_up(now, Popup::Message { message, count }, self.rules.message_for);
        }
    }

    fn add_message(&mut self, now: Instant, new: Message) {
        if self.fullscreen || self.do_not_disturb {
            return;
        }
        if let Now::Popup { popup: Popup::Message { message, count }, since, until } = &mut self.now
            && same_chat(message, &new)
        {
            *message = new;
            *count += 1;
            let latest = *since + self.rules.longest;
            *until = (now + self.rules.message_for).min(latest).max(*until);
            self.version += 1;
            return;
        }
        if let Some(waiting) = self.waiting.iter_mut().find(|waiting| same_chat(&waiting.message, &new)) {
            waiting.message = new;
            waiting.count += 1;
            waiting.since = now;
            return;
        }
        self.waiting.push_back(Waiting { message: new, count: 1, since: now });
        while self.waiting.len() > self.rules.most_waiting.max(1) {
            self.waiting.pop_front();
        }
    }

    fn add_alert(&mut self, now: Instant, new: Alert) {
        if self.fullscreen {
            return;
        }
        let volume = matches!(new, Alert::Volume { .. });
        let length = if volume { self.rules.volume_for } else { self.rules.alert_for };
        if let Now::Popup { popup: Popup::Alert(shown), until, .. } = &mut self.now
            && new.continues(shown)
        {
            *shown = new;
            *until = (*until).max(now + length);
            self.version += 1;
            return;
        }
        if let Some((waiting, since)) = self.alerts.iter_mut().find(|(known, _)| new.continues(known)) {
            (*waiting, *since) = (new, now);
            return;
        }
        let free = match &self.now {
            Now::Clock => self.open_at.is_none(),
            Now::Popup { popup, .. } => is_light(popup),
            _ => false,
        };
        if free {
            self.pop_up(now, Popup::Alert(new), length);
        } else if !volume {
            // The volume is only worth showing while it changes.
            self.alerts.push_back((new, now));
        }
    }

    fn add_song(&mut self, now: Instant, song: Option<Song>, playing: bool) {
        self.playing = playing && song.is_some();
        // Pausing leaves the player open, so he can press play again. Closing the app does not.
        if song.is_none() && matches!(self.now, Now::Expanded { player: true, .. }) {
            self.show(Now::Clock);
        }
        let Some(known) = &self.known else {
            self.known = Some(song);
            self.heard = self.playing;
            return;
        };
        let Some(song) = song.filter(|_| playing) else {
            // Stopped before it was shown, so it is still news the next time.
            if self.settling.take().is_some() {
                self.heard = false;
            }
            self.silent_since.get_or_insert(now);
            return;
        };
        if self.settling.as_ref().is_some_and(|(next, _)| *next == song) {
            return;
        }
        let silence = self.silent_since.take().map(|since| now.saturating_duration_since(since));
        let again = !self.heard || silence.is_some_and(|silence| silence >= self.rules.long_pause);
        self.heard = true;
        if self.fullscreen {
            self.known = Some(Some(song));
        } else if again || known.as_ref() != Some(&song) {
            self.settling = Some((song, now + self.rules.song_settle));
        } else {
            self.settling = None;
        }
    }

    fn show_song(&mut self, now: Instant, song: Song) {
        self.known = Some(Some(song.clone()));
        match self.now {
            // A message matters more, and an open notch already shows the song.
            Now::Ring | Now::Expanded { .. } => {}
            Now::Popup { ref popup, .. } if !is_light(popup) => {}
            Now::Clock if self.open_at.is_some() => {}
            _ => self.pop_up(now, Popup::Song(song), self.rules.song_for),
        }
    }

    fn pop_up(&mut self, now: Instant, popup: Popup, length: Duration) {
        self.show(Now::Popup { popup, since: now, until: now + length });
    }

    fn show(&mut self, now: Now) {
        self.now = now;
        self.version += 1;
    }

    /// Forgets everything that was still going to be shown, so nothing bursts out later.
    fn hush(&mut self) {
        self.waiting.clear();
        self.alerts.clear();
        if let Some((song, _)) = self.settling.take() {
            self.known = Some(Some(song));
        }
    }
}

/// Nothing is lost when something else takes its place.
fn is_light(popup: &Popup) -> bool {
    match popup {
        Popup::Message { .. } | Popup::Alert(Alert::LowBattery { .. }) => false,
        Popup::Song(_) | Popup::Alert(_) => true,
    }
}

fn same_chat(a: &Message, b: &Message) -> bool {
    a.app == b.app && a.chat == b.chat
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A notch with a clock that only moves when told to.
    struct Desk {
        notch: Notch,
        now: Instant,
    }

    impl Desk {
        fn new() -> Self {
            let mut desk = Self { notch: Notch::new(Rules::default()), now: Instant::now() };
            desk.pauses("first");
            desk
        }

        fn wait(&mut self, millis: u64) -> bool {
            self.now += Duration::from_millis(millis);
            self.notch.tick(self.now)
        }

        fn message(&mut self, chat: &str, text: &str) -> bool {
            let message = Message { app: "Chat".into(), chat: chat.into(), text: text.into() };
            self.notch.message(self.now, message)
        }

        fn plays(&mut self, title: &str) -> bool {
            self.notch.now_playing(self.now, Some(song(title)), true)
        }

        fn pauses(&mut self, title: &str) -> bool {
            self.notch.now_playing(self.now, Some(song(title)), false)
        }

        /// What is on screen, in a few words.
        fn sees(&self) -> String {
            match self.notch.view() {
                View::Clock => "clock".into(),
                View::Expanded => "expanded".into(),
                View::Player => "player".into(),
                View::List(page) => format!("{page:?}"),
                View::Hidden => "hidden".into(),
                View::Ring(ring) => format!("ring {}", ring.text.0),
                View::Popup(Popup::Alert(Alert::Volume { level, .. })) => format!("volume {level}"),
                View::Popup(Popup::Alert(alert)) => alert.words().0,
                View::Popup(Popup::Song(song)) => format!("song {}", song.title.0),
                View::Popup(Popup::Message { message, count }) => {
                    format!("{} {} x{count}", message.chat.0, message.text.0)
                }
            }
        }
    }

    fn song(title: &str) -> Song {
        Song { title: title.into(), artist: "someone".into() }
    }

    fn volume(level: f32) -> Alert {
        Alert::Volume { level, muted: false }
    }

    fn ring(text: &str) -> Ring {
        Ring { kind: crate::clocks::Kind::Timer, text: text.into(), late: Duration::ZERO }
    }

    #[test]
    fn the_volume_stays_while_it_changes() {
        let mut desk = Desk::new();
        for step in 0..5 {
            assert!(desk.notch.alert(desk.now, volume(step as f32)));
            assert!(!desk.wait(1_000));
        }
        assert_eq!(desk.sees(), "volume 4");
        assert!(desk.wait(500));
        assert_eq!((desk.sees().as_str(), desk.notch.next_wake()), ("clock", None));
    }

    #[test]
    fn the_volume_never_covers_a_message_or_a_low_battery() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        desk.notch.alert(desk.now, volume(0.5));
        desk.notch.alert(desk.now, Alert::LowBattery { percent: 10 });
        assert_eq!(desk.sees(), "ann hi x1");
        desk.wait(5_000);
        desk.notch.alert(desk.now, volume(0.5));
        assert_eq!(desk.sees(), "Battery is low");
        desk.wait(4_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn nothing_pops_up_in_a_game_or_right_after_it() {
        let mut desk = Desk::new();
        desk.notch.set_fullscreen(desk.now, true);
        desk.notch.alert(desk.now, volume(0.5));
        desk.notch.alert(desk.now, Alert::LowBattery { percent: 10 });
        assert!(!desk.notch.drag_over(desk.now));
        desk.notch.set_fullscreen(desk.now, false);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_timer_rings_until_it_is_answered() {
        let mut desk = Desk::new();
        desk.plays("second");
        desk.wait(400);
        desk.notch.ring(desk.now, [ring("tea"), ring("eggs")]);
        desk.wait(600_000);
        desk.notch.cursor_entered(desk.now);
        desk.notch.clicked(desk.now);
        desk.message("ann", "hi");
        desk.wait(1_000);
        assert_eq!(desk.sees(), "ring tea");
        assert_eq!(desk.notch.answer(desk.now), Some(ring("tea")));
        assert_eq!(desk.sees(), "ring eggs");
        desk.notch.answer(desk.now);
        assert_eq!(desk.sees(), "ann hi x1");
        assert_eq!(desk.notch.answer(desk.now), None);
    }

    #[test]
    fn a_timer_waits_for_the_end_of_a_game_and_for_an_open_list() {
        let mut desk = Desk::new();
        desk.notch.set_fullscreen(desk.now, true);
        desk.notch.ring(desk.now, [ring("tea")]);
        assert_eq!(desk.sees(), "hidden");
        desk.notch.set_fullscreen(desk.now, false);
        assert_eq!(desk.sees(), "ring tea");
        desk.notch.answer(desk.now);
        desk.notch.clicked(desk.now);
        desk.notch.open_list(desk.now, Page::Wifi);
        desk.notch.ring(desk.now, [ring("eggs")]);
        assert_eq!(desk.sees(), "Wifi");
        desk.notch.open_list(desk.now, Page::Timers);
        assert_eq!(desk.sees(), "ring eggs");
    }

    #[test]
    fn files_open_their_place_and_it_closes_again() {
        let mut desk = Desk::new();
        desk.notch.cursor_entered(desk.now);
        assert!(desk.notch.drag_over(desk.now));
        assert!(!desk.notch.drag_over(desk.now));
        desk.wait(10_000);
        assert_eq!(desk.sees(), "Files");
        desk.notch.drag_over_ended(desk.now, false);
        desk.wait(400);
        assert_eq!(desk.sees(), "clock");
        desk.notch.drag_over(desk.now);
        desk.notch.drag_over_ended(desk.now, true);
        desk.wait(2_900);
        desk.notch.cursor_entered(desk.now);
        desk.wait(10_000);
        assert_eq!(desk.sees(), "Files");
        desk.notch.cursor_left(desk.now);
        desk.wait(400);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn rests_as_a_clock_and_sleeps() {
        let mut desk = Desk::new();
        assert_eq!(desk.sees(), "clock");
        assert_eq!(desk.notch.next_wake(), None);
        assert!(!desk.wait(60_000));
    }

    #[test]
    fn a_message_pops_up_and_fades() {
        let mut desk = Desk::new();
        assert!(desk.message("ann", "hi"));
        assert_eq!(desk.sees(), "ann hi x1");
        assert_eq!(desk.notch.next_wake(), Some(desk.now + Duration::from_secs(5)));
        assert!(!desk.wait(4_999));
        assert!(desk.wait(1));
        assert_eq!(desk.sees(), "clock");
        assert_eq!(desk.notch.next_wake(), None);
    }

    #[test]
    fn five_messages_from_one_chat_are_one_popup() {
        let mut desk = Desk::new();
        for text in ["1", "2", "3", "4", "5"] {
            assert!(desk.message("ann", text));
        }
        assert_eq!(desk.sees(), "ann 5 x5");
        desk.wait(5_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_busy_chat_cannot_stay_forever() {
        let mut desk = Desk::new();
        desk.message("ann", "0");
        for _ in 0..11 {
            desk.wait(1_000);
            desk.message("ann", "more");
        }
        assert_eq!(desk.sees(), "ann more x12");
        desk.wait(1_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn chats_wait_their_turn_and_merge_while_waiting() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        assert!(!desk.message("bob", "1"));
        assert!(!desk.message("bob", "2"));
        desk.wait(5_000);
        assert_eq!(desk.sees(), "bob 2 x2");
        desk.wait(5_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn the_same_name_in_another_app_is_another_chat() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        let other = Message { app: "Phone".into(), chat: "ann".into(), text: "yo".into() };
        assert!(!desk.notch.message(desk.now, other));
        assert_eq!(desk.sees(), "ann hi x1");
    }

    #[test]
    fn a_flood_keeps_only_the_newest_chats() {
        let mut desk = Desk::new();
        for chat in ["a", "b", "c", "d", "e"] {
            desk.message(chat, "hi");
        }
        let mut seen = vec![desk.sees()];
        while desk.notch.next_wake().is_some() {
            desk.wait(5_000);
            seen.push(desk.sees());
        }
        assert_eq!(seen, ["a hi x1", "c hi x1", "d hi x1", "e hi x1", "clock"]);
    }

    #[test]
    fn old_messages_are_dropped() {
        let mut desk = Desk::new();
        desk.notch.clicked(desk.now);
        desk.message("ann", "hi");
        desk.wait(20_000);
        desk.notch.dismiss(desk.now);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_message_during_quick_settings_comes_right_after() {
        let mut desk = Desk::new();
        desk.notch.clicked(desk.now);
        assert!(!desk.message("ann", "hi"));
        desk.wait(2_000);
        desk.notch.dismiss(desk.now);
        assert_eq!(desk.sees(), "ann hi x1");
    }

    #[test]
    fn what_was_on_at_the_start_is_not_news() {
        let mut desk = Desk::new();
        desk.wait(1_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn the_first_song_after_silence_is_shown() {
        let mut notch = Notch::new(Rules::default());
        let now = Instant::now();
        notch.now_playing(now, None, false);
        notch.now_playing(now, Some(song("a")), true);
        assert!(notch.tick(now + Duration::from_millis(400)));
        assert_eq!(notch.view(), View::Popup(&Popup::Song(song("a"))));
    }

    #[test]
    fn a_skip_shows_the_new_song() {
        let mut desk = Desk::new();
        assert!(!desk.plays("second"));
        assert!(desk.wait(400));
        assert_eq!(desk.sees(), "song second");
        desk.wait(3_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn quick_skips_show_only_the_last_song() {
        let mut desk = Desk::new();
        for title in ["a", "b", "c", "d"] {
            desk.plays(title);
            desk.wait(200);
            assert_eq!(desk.sees(), "clock");
        }
        desk.wait(200);
        assert_eq!(desk.sees(), "song d");
    }

    #[test]
    fn repeated_reports_do_not_hold_a_song_back() {
        let mut desk = Desk::new();
        desk.plays("a");
        desk.wait(300);
        desk.plays("a");
        desk.wait(100);
        assert_eq!(desk.sees(), "song a");
    }

    #[test]
    fn skipping_while_a_song_shows_replaces_it() {
        let mut desk = Desk::new();
        desk.plays("a");
        desk.wait(400);
        desk.plays("b");
        desk.wait(400);
        assert_eq!(desk.sees(), "song b");
        desk.wait(2_999);
        assert_eq!(desk.sees(), "song b");
        desk.wait(1);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_short_pause_shows_nothing() {
        let mut desk = Desk::new();
        desk.plays("first");
        desk.wait(400);
        desk.wait(10_000);
        desk.pauses("first");
        assert!(!desk.wait(1_000));
        desk.plays("first");
        assert!(!desk.wait(1_000));
        desk.notch.now_playing(desk.now, None, false);
        desk.plays("first");
        assert!(!desk.wait(1_000));
    }

    #[test]
    fn playing_again_after_a_long_pause_shows_the_song() {
        let mut desk = Desk::new();
        desk.plays("first");
        desk.wait(10_000);
        desk.pauses("first");
        desk.wait(3_000);
        // Players often say the same thing twice.
        desk.pauses("first");
        desk.wait(2_000);
        desk.plays("first");
        desk.wait(200);
        desk.plays("first");
        assert!(desk.wait(200));
        assert_eq!(desk.sees(), "song first");
        desk.wait(3_000);
        desk.plays("first");
        assert!(!desk.wait(10_000));
    }

    #[test]
    fn the_first_play_since_the_start_shows_the_song() {
        let mut desk = Desk::new();
        desk.wait(1_000);
        desk.plays("first");
        // Stopped before it was shown.
        desk.wait(200);
        desk.pauses("first");
        assert!(!desk.wait(1_000));
        desk.plays("first");
        desk.wait(400);
        assert_eq!(desk.sees(), "song first");
    }

    #[test]
    fn what_already_played_at_the_start_is_not_news() {
        let mut notch = Notch::new(Rules::default());
        let now = Instant::now();
        notch.now_playing(now, Some(song("a")), true);
        notch.now_playing(now, Some(song("a")), true);
        assert_eq!((notch.next_wake(), notch.view()), (None, View::Clock));
    }

    #[test]
    fn a_song_picked_while_paused_shows_once_it_plays() {
        let mut desk = Desk::new();
        desk.pauses("second");
        desk.wait(1_000);
        assert_eq!(desk.sees(), "clock");
        desk.plays("second");
        desk.wait(400);
        assert_eq!(desk.sees(), "song second");
    }

    #[test]
    fn a_message_replaces_nothing_and_a_song_never_covers_it() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        desk.plays("second");
        desk.wait(400);
        assert_eq!(desk.sees(), "ann hi x1");
        desk.wait(4_600);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_hovered_popup_stays_until_the_cursor_leaves() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        desk.wait(4_900);
        desk.notch.cursor_entered(desk.now);
        assert_eq!(desk.notch.next_wake(), None);
        desk.wait(60_000);
        assert_eq!(desk.sees(), "ann hi x1");
        desk.notch.cursor_left(desk.now);
        desk.wait(999);
        assert_eq!(desk.sees(), "ann hi x1");
        desk.wait(1);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn brushing_past_a_new_popup_does_not_cut_it_short() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        desk.notch.cursor_entered(desk.now);
        desk.notch.cursor_left(desk.now);
        desk.wait(4_999);
        assert_eq!(desk.sees(), "ann hi x1");
        desk.wait(1);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn passing_through_does_not_open_it() {
        let mut desk = Desk::new();
        for _ in 0..10 {
            assert!(!desk.notch.cursor_entered(desk.now));
            desk.wait(200);
            assert!(!desk.notch.cursor_left(desk.now));
            desk.wait(200);
        }
        assert_eq!(desk.sees(), "clock");
        assert_eq!(desk.notch.next_wake(), None);
    }

    #[test]
    fn resting_opens_it_and_leaving_closes_it() {
        let mut desk = Desk::new();
        desk.notch.cursor_entered(desk.now);
        assert!(desk.wait(350));
        assert_eq!(desk.sees(), "expanded");
        desk.notch.cursor_left(desk.now);
        desk.wait(300);
        desk.notch.cursor_entered(desk.now);
        desk.wait(5_000);
        assert_eq!(desk.sees(), "expanded");
        desk.notch.cursor_left(desk.now);
        desk.wait(400);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn resting_while_music_plays_opens_the_small_player() {
        let mut desk = Desk::new();
        desk.plays("first");
        desk.notch.cursor_entered(desk.now);
        desk.wait(350);
        assert_eq!(desk.sees(), "player");
        // The pause button is on the player, so pausing must not take it away.
        desk.pauses("first");
        desk.plays("second");
        desk.wait(5_000);
        assert_eq!(desk.sees(), "player");
        desk.notch.cursor_left(desk.now);
        desk.wait(400);
        assert_eq!(desk.sees(), "clock");
        assert!(!desk.wait(5_000));
    }

    #[test]
    fn clicking_the_player_opens_the_quick_settings() {
        let mut desk = Desk::new();
        desk.plays("first");
        desk.notch.cursor_entered(desk.now);
        desk.wait(350);
        desk.notch.clicked(desk.now);
        desk.notch.cursor_left(desk.now);
        desk.wait(5_000);
        assert_eq!(desk.sees(), "expanded");
    }

    #[test]
    fn only_a_click_keeps_it_open() {
        let mut desk = Desk::new();
        desk.notch.cursor_entered(desk.now);
        desk.wait(350);
        assert!(!desk.notch.is_pinned());
        desk.notch.clicked(desk.now);
        assert!(desk.notch.is_pinned());
        desk.notch.dismiss(desk.now);
        assert!(!desk.notch.is_pinned());
    }

    #[test]
    fn closing_the_music_app_closes_the_player() {
        let mut desk = Desk::new();
        desk.plays("first");
        desk.notch.cursor_entered(desk.now);
        desk.wait(350);
        assert!(desk.notch.now_playing(desk.now, None, false));
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn the_player_can_be_switched_off() {
        let mut desk = Desk::new();
        desk.notch.set_rules(Rules { player_on_hover: false, ..Rules::default() });
        desk.plays("first");
        desk.notch.cursor_entered(desk.now);
        desk.wait(350);
        assert_eq!(desk.sees(), "expanded");
    }

    #[test]
    fn resting_on_a_new_song_turns_it_into_the_player() {
        let mut desk = Desk::new();
        desk.plays("second");
        desk.wait(400);
        desk.notch.cursor_entered(desk.now);
        desk.wait(349);
        assert_eq!(desk.sees(), "song second");
        desk.wait(1);
        assert_eq!(desk.sees(), "player");
    }

    #[test]
    fn a_popup_waits_for_a_cursor_that_is_about_to_open_it() {
        let mut desk = Desk::new();
        desk.notch.cursor_entered(desk.now);
        desk.message("ann", "hi");
        assert_eq!(desk.sees(), "clock");
        desk.notch.cursor_left(desk.now);
        assert_eq!(desk.sees(), "ann hi x1");
    }

    #[test]
    fn a_click_opens_at_once_and_stays_open() {
        let mut desk = Desk::new();
        desk.notch.cursor_entered(desk.now);
        assert!(desk.notch.clicked(desk.now));
        desk.notch.cursor_left(desk.now);
        desk.wait(60_000);
        assert_eq!(desk.sees(), "expanded");
        desk.notch.cursor_entered(desk.now);
        desk.notch.clicked(desk.now);
        // Still under the cursor, but it must not open again by itself.
        desk.wait(5_000);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_click_just_after_hovering_opened_it_keeps_it_open() {
        let mut desk = Desk::new();
        desk.notch.cursor_entered(desk.now);
        desk.wait(350);
        desk.notch.clicked(desk.now);
        desk.notch.cursor_left(desk.now);
        desk.wait(5_000);
        assert_eq!(desk.sees(), "expanded");
        assert!(desk.notch.dismiss(desk.now));
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn clicking_a_popup_opens_the_quick_settings() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        desk.notch.clicked(desk.now);
        assert_eq!(desk.sees(), "expanded");
        desk.notch.dismiss(desk.now);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_song_change_during_quick_settings_does_not_pop_up_later() {
        let mut desk = Desk::new();
        desk.notch.clicked(desk.now);
        desk.plays("second");
        desk.wait(400);
        desk.notch.dismiss(desk.now);
        assert!(!desk.wait(1_000));
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn nothing_over_a_fullscreen_game_and_no_burst_after() {
        let mut desk = Desk::new();
        desk.message("ann", "before");
        desk.message("bob", "before");
        assert!(desk.notch.set_fullscreen(desk.now, true));
        assert_eq!(desk.sees(), "hidden");
        desk.message("ann", "during");
        desk.plays("second");
        desk.notch.cursor_entered(desk.now);
        desk.notch.clicked(desk.now);
        assert!(!desk.wait(1_000));
        assert_eq!(desk.notch.next_wake(), None);
        desk.notch.set_fullscreen(desk.now, false);
        assert_eq!(desk.sees(), "clock");
        desk.plays("second");
        assert!(!desk.wait(5_000));
        assert!(desk.message("ann", "after"));
        assert_eq!(desk.sees(), "ann after x1");
    }

    #[test]
    fn fullscreen_closes_the_quick_settings() {
        let mut desk = Desk::new();
        desk.notch.clicked(desk.now);
        desk.notch.set_fullscreen(desk.now, true);
        desk.notch.set_fullscreen(desk.now, false);
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn a_song_cut_off_by_a_game_is_not_shown_afterwards() {
        let mut desk = Desk::new();
        desk.plays("second");
        desk.notch.set_fullscreen(desk.now, true);
        desk.notch.set_fullscreen(desk.now, false);
        desk.plays("second");
        assert!(!desk.wait(1_000));
    }

    #[test]
    fn do_not_disturb_only_stops_messages() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        assert!(desk.notch.set_do_not_disturb(desk.now, true));
        assert_eq!(desk.sees(), "clock");
        desk.message("bob", "hi");
        assert!(!desk.wait(1_000));
        desk.plays("second");
        desk.wait(400);
        assert_eq!(desk.sees(), "song second");
        desk.notch.clicked(desk.now);
        assert_eq!(desk.sees(), "expanded");
        desk.notch.dismiss(desk.now);
        desk.notch.set_do_not_disturb(desk.now, false);
        assert!(!desk.wait(1_000));
        assert_eq!(desk.sees(), "clock");
    }

    #[test]
    fn waking_up_late_shows_nothing_old() {
        let mut desk = Desk::new();
        desk.message("ann", "hi");
        desk.message("bob", "hi");
        desk.wait(3_600_000);
        assert_eq!(desk.sees(), "clock");
    }

    /// Sleeping until `next_wake` must never spin: each wake-up has to get something done.
    #[test]
    fn every_wake_up_moves_on() {
        let mut desk = Desk::new();
        for chat in ["a", "b", "c"] {
            desk.message(chat, "hi");
        }
        desk.plays("second");
        let mut wakes = 0;
        while let Some(at) = desk.notch.next_wake() {
            assert!(at > desk.now);
            desk.now = at;
            desk.notch.tick(at);
            wakes += 1;
        }
        assert_eq!(wakes, 4);
    }

    #[test]
    fn a_list_opens_inside_and_goes_back_one_step_at_a_time() {
        let now = Instant::now();
        let mut notch = Notch::new(Rules::default());
        assert!(!notch.open_list(now, Page::Wifi), "nothing is open yet");
        notch.clicked(now);
        assert!(notch.open_list(now, Page::Wifi) && notch.is_pinned());
        assert_eq!(notch.view(), View::List(Page::Wifi));
        assert!(!notch.clicked(now), "a click between two rows");
        notch.cursor_entered(now);
        notch.cursor_left(now);
        assert_eq!(notch.next_wake(), None);
        assert!(notch.back(now));
        assert_eq!(notch.view(), View::Expanded);
        assert!(notch.back(now));
        assert_eq!(notch.view(), View::Clock);
    }
}
