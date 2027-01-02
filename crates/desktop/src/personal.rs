//! What only this person should be able to read, and the weather, which everything shares: one
//! place for the widgets and the notch. The file is encrypted for this Windows account.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, Once, PoisonError};

use cd_core::fetch::FetchError;
use cd_core::paths::Paths;
use cd_core::weather::{LocateError, Location, Place, State, Units, Weather};
use cd_core::widget::Value;
use cd_core::widget::secrets::{Link, Secrets};
use cd_win::http::Http;
use cd_win::{location, secret, wake};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::widget_menu::{self as menu, Entry};
use crate::{app, notch, widget_data, widget_editor as editor, widgets};

/// Sent to the app's main window: new weather, the PC woke up, and a search is done.
pub const WEATHER: u32 = WM_APP + 4;
pub const WOKE: u32 = WM_APP + 5;
pub const FOUND: u32 = WM_APP + 6;

type Found = Result<Vec<Place>, FetchError>;

static PLACES: Mutex<Option<Found>> = Mutex::new(None);

struct Personal {
    paths: Paths,
    secrets: Secrets,
    units: Units,
    weather: Option<Weather>,
    /// Whether a widget and the notch show the weather.
    widgets: bool,
    notch: bool,
}

thread_local! {
    static PERSONAL: RefCell<Option<Personal>> = const { RefCell::new(None) };
}

/// What the menus about the weather lead to.
pub enum Choice {
    Place,
    Follow,
    Units(Units),
    /// A web page.
    Open(&'static str),
}

fn with<R>(act: impl FnOnce(&mut Personal) -> R) -> Option<R> {
    PERSONAL
        .with(|personal| personal.try_borrow_mut().ok().and_then(|mut personal| personal.as_mut().map(act)))
}

/// Safe from any thread.
fn post(message: u32) {
    let _ = unsafe { PostMessageW(app::main_window(), message, WPARAM(0), LPARAM(0)) };
}

fn read(paths: &Paths) -> Secrets {
    let Ok(locked) = std::fs::read(paths.secrets()) else { return Secrets::default() };
    let open = secret::unlock(&locked).ok().and_then(|text| String::from_utf8(text).ok());
    open.and_then(|text| Secrets::parse(&text)).unwrap_or_else(|| {
        log::error!("the saved place and calendars cannot be read by this account");
        Secrets::default()
    })
}

/// Call first, and whenever the settings changed.
pub fn apply(paths: &Paths, notch_shows_weather: bool) {
    if PERSONAL.with_borrow(Option::is_none) {
        let secrets = read(paths);
        let units = secrets.units.unwrap_or_else(widget_data::units);
        let personal =
            Personal { paths: paths.clone(), secrets, units, weather: None, widgets: false, notch: false };
        PERSONAL.set(Some(personal));
    }
    with(|personal| {
        personal.notch = notch_shows_weather;
        personal.start_or_stop();
    });
    tell_notch();
}

/// Whether a widget shows the weather.
pub fn widgets_show_weather(yes: bool) {
    with(|personal| {
        if personal.widgets != yes {
            personal.widgets = yes;
            personal.start_or_stop();
        }
    });
}

impl Personal {
    fn start_or_stop(&mut self) {
        let wanted = self.widgets || self.notch;
        if !wanted || self.secrets.place == Location::NotSet {
            // Nothing goes online before there is a place.
            self.weather = None;
        } else {
            self.start();
        }
    }

    fn start(&mut self) {
        if self.weather.is_some() {
            return;
        }
        let http = match Http::new() {
            Ok(http) => Arc::new(http),
            Err(error) => return log::error!("no weather without the internet functions: {error}"),
        };
        let place = self.secrets.place.clone();
        match Weather::start(&self.paths, place, http, Box::new(location::Windows), || post(WEATHER)) {
            Ok(weather) => self.weather = Some(weather),
            Err(error) => log::error!("could not start the weather: {error}"),
        }
        notice_waking();
    }

    fn save(&self) {
        let locked = secret::lock(self.secrets.to_text().as_bytes());
        let saved = locked
            .map_err(|error| std::io::Error::other(error.message()))
            .and_then(|locked| std::fs::write(self.paths.secrets(), locked));
        if let Err(error) = saved {
            log::error!("could not save the place and the calendars: {error}");
        }
    }

    fn set_place(&mut self, place: Location) {
        self.secrets.place = place.clone();
        self.save();
        self.start_or_stop();
        if let Some(weather) = &self.weather {
            weather.set_location(place);
        }
    }
}

/// From now on, `WOKE` comes when the PC wakes up or the internet is back.
pub fn notice_waking() {
    static WATCH: Once = Once::new();
    WATCH.call_once(|| wake::watch(|| post(WOKE)));
}

pub fn units() -> Units {
    with(|personal| personal.units).unwrap_or_default()
}

/// What is under `weather` in docs/widgets.md.
pub fn weather_values() -> Value {
    with(|personal| {
        let Some(weather) = &personal.weather else { return Value::Nothing };
        let status = match weather.state() {
            State::Ready(_) => return weather.values(personal.units),
            // The widget then asks for a place by itself.
            State::NotSet => return Value::Nothing,
            State::Loading => "Getting the weather",
            State::NoLocation(LocateError::Denied) => "Windows does not share the location",
            State::NoLocation(LocateError::Unavailable) => "The location is not known",
        };
        Value::map([("status", status.into())])
    })
    .unwrap_or_default()
}

fn tell_notch() {
    let now = with(|personal| {
        let weather = personal.weather.as_ref().filter(|_| personal.notch)?;
        let State::Ready(report) = weather.state() else { return None };
        let now = report.current;
        Some((now.condition.icon(now.is_day), format!("{}\u{b0}", personal.units.degrees(now.temp))))
    });
    notch::weather_changed(now.flatten());
}

/// The weather changed, or how it is shown.
pub fn weather_arrived() {
    tell_notch();
    widgets::refresh_all();
}

pub fn woke() {
    with(|personal| personal.weather.as_ref().map(Weather::wake));
    widgets::woke();
}

pub fn calendars() -> Vec<Link> {
    with(|personal| personal.secrets.calendars.clone()).unwrap_or_default()
}

pub fn change_calendars(change: impl FnOnce(&mut Secrets)) {
    with(|personal| {
        change(&mut personal.secrets);
        personal.save();
    });
}

/// The lines about the weather, for the menu of a widget and the one next to the clock.
pub fn menu() -> Vec<Entry<Choice>> {
    with(|personal| {
        let units = [("Fahrenheit", Units::Fahrenheit), ("Celsius", Units::Celsius)]
            .map(|(name, unit)| Entry::Item(name.into(), unit == personal.units, Choice::Units(unit)));
        let follows = personal.secrets.place == Location::FollowDevice;
        let mut entries = vec![
            Entry::item("Choose a place...", Choice::Place),
            Entry::Item("Follow this PC".into(), follows, Choice::Follow),
            Entry::Menu("Temperature".into(), units.into()),
        ];
        // The services ask for this next to their weather.
        let credits = personal.weather.as_ref().map(Weather::credits).unwrap_or_default();
        entries.extend(credits.into_iter().map(|(words, link)| Entry::item(words, Choice::Open(link))));
        entries
    })
    .unwrap_or_default()
}

pub fn choose(choice: Choice) {
    match choice {
        Choice::Place => ask_place(),
        Choice::Follow => {
            with(|personal| personal.set_place(Location::FollowDevice));
            if let Err(error) = location::ask(|_| post(WOKE)) {
                log::error!("could not ask for the location: {error}");
            }
            weather_arrived();
        }
        Choice::Units(units) => {
            with(|personal| {
                (personal.secrets.units, personal.units) = (Some(units), units);
                personal.save();
            });
            weather_arrived();
        }
        Choice::Open(link) => app::open_page(link),
    }
}

pub fn ask_place() {
    editor::ask("Town or postcode for the weather", |text| {
        let text = text.trim().to_owned();
        with(|personal| {
            if text.is_empty() {
                return;
            }
            // Searching needs the service, even before there is a place.
            personal.start();
            if let Some(weather) = &personal.weather {
                weather.search(&text, |found| {
                    *PLACES.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
                    post(FOUND);
                });
            }
        });
    });
}

/// Lets somebody pick from what the search found.
pub fn places_found() {
    let found = PLACES.lock().unwrap_or_else(PoisonError::into_inner).take();
    let (Some(found), Some(window)) = (found, app::main_window()) else { return };
    let entries = match found {
        Ok(places) if places.is_empty() => vec![Entry::Words("No such place found".into())],
        Ok(places) => places.into_iter().map(|place| Entry::Item(place.label(), false, place)).collect(),
        Err(_) => {
            log::warn!("the search for a place failed");
            vec![Entry::Words("The search did not work. Is there internet?".into())]
        }
    };
    if let Some(place) = menu::show(window, entries) {
        log::info!("a place for the weather was chosen");
        with(|personal| personal.set_place(Location::Place(place)));
        weather_arrived();
    }
}
