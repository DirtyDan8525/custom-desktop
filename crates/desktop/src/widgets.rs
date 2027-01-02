//! The widgets on the desktop: one window each, and one hidden window that gets the news for all of
//! them. A widget is only drawn when something that it shows has changed, and not at all while
//! other windows cover it.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::Instant;

use cd_core::calendar::{self, Calendar, Wall, to_wall};
use cd_core::live::{Source, Update};
use cd_core::paths::Paths;
use cd_core::weather::{LocateError, Location, Place, State, Units, Weather};
use cd_core::widget::contents::Contents;
use cd_core::widget::placement::{self, Grip, Limits, Monitor, Placed, Position, arrange, monitor_at};
use cd_core::widget::secrets::Secrets;
use cd_core::widget::{
    Action, Background, Draw, Env, GAP, Hit, Picture, Rect, Rgba, SIZES, Scene, SettingKind, Size, Theme,
    Tint, Value, Wake, Widget, Widgets, builtin, load_all, sight, solve,
};
use cd_win::desktop_layer::{EXTRA_STYLE, OnDesktop, STYLE};
use cd_win::http::Http;
use cd_win::live::Live;
use cd_win::media::{Button, Media, Playing};
use cd_win::{local_time, location, secret, wake};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, IDC_ARROW, IDC_HAND, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, KillTimer, LoadCursorW, RegisterClassW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetTimer, SetWindowPos, ShowWindow, WM_APP, WM_CAPTURECHANGED,
    WM_DISPLAYCHANGE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMECHANGE,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::widget_data::{self, Feeds, Mailbox, News};
use crate::widget_editor::{self as editor, Look as EditorLook};
use crate::widget_menu::{self as menu, Entry};
use crate::widget_pictures::Pictures;
use crate::widget_view::WidgetView;
use crate::{app, glass, monitor, studio, widget_screens};

const CLASS: PCWSTR = w!("CustomDesktop.Widget");
const HOST: PCWSTR = w!("CustomDesktop.WidgetHost");
const NEWS: u32 = WM_APP + 1;
const PICTURES: u32 = WM_APP + 2;
const CLOCK_TIMER: usize = 1;
const SONG_TIMER: usize = 2;
/// How close an edge must be to catch, and how wide the border for resizing is, in units.
const SNAP: f32 = 9.0;
const EDGE: f32 = 9.0;
/// Moving the mouse less than this is still a click.
const CLICK: f32 = 4.0;

struct Drag {
    /// Where the mouse was, and where the widget was.
    from: (f32, f32),
    start: Rect,
    grip: Grip,
    moved: bool,
    /// The screen it is on now.
    monitor: String,
}

/// One widget on the desktop.
struct Item {
    placed: Placed,
    widget: Rc<Widget>,
    at: Position,
    view: WidgetView,
    scene: Scene,
    /// What it was drawn with.
    data: Value,
    settings: Value,
    /// Covered by other windows.
    hidden: bool,
    /// Something changed while it was covered.
    stale: bool,
    drag: Option<Drag>,
    window: HWND,
    _layer: OnDesktop,
}

struct Desk {
    host: HWND,
    module: HINSTANCE,
    paths: Paths,
    /// Everything that can be added.
    library: Vec<Rc<Widget>>,
    wanted: Widgets,
    items: Vec<Item>,
    monitors: Vec<Monitor>,
    theme: Theme,
    hour24: bool,
    units: Units,
    contents: Contents,
    secrets: Secrets,
    pictures: Pictures,
    mail: Mailbox,
    weather: Option<Weather>,
    live: Option<Live>,
    /// The newest of each kind.
    measured: Vec<(Source, Update)>,
    media: Option<Media>,
    playing: Option<Playing>,
    covers: u32,
    feeds: Option<Feeds>,
    calendars: Vec<Calendar>,
}

/// What a right-click can lead to.
enum Choice {
    Look(String),
    Size(f32),
    On(Background),
    Set(String, toml::Value),
    Lock,
    Snap,
    Remove,
    Do(Action),
    Follow,
    Units(Units),
    /// A web page.
    Open(&'static str),
    AddCalendar,
    ForgetCalendar(usize),
    RemoveDone,
    Add(usize),
}

enum Released {
    Moved(Placed),
    Click(u32, Hit),
}

thread_local! {
    static DESK: RefCell<Option<Desk>> = const { RefCell::new(None) };
}

/// Windows can call back into us in the middle of something. Those calls are skipped.
fn with<R>(act: impl FnOnce(&mut Desk) -> R) -> Option<R> {
    DESK.with(|desk| desk.try_borrow_mut().ok().and_then(|mut desk| desk.as_mut().map(act)))
}

fn report(what: &str, result: Result<()>) {
    if let Err(error) = result {
        log::error!("could not {what}: {error}");
    }
}

/// Puts exactly these widgets on the desktop.
pub fn apply(wanted: &Widgets, paths: &Paths) {
    if DESK.with_borrow(Option::is_none) {
        // Nothing runs and nothing is read until there is a widget.
        if wanted.placed.is_empty() {
            return;
        }
        open(paths);
    }
    with(|desk| desk.set(wanted));
}

fn open(paths: &Paths) {
    match Desk::new(paths) {
        Ok(desk) => DESK.set(Some(desk)),
        Err(error) => log::error!("could not start the widgets: {error}"),
    }
}

pub fn close() {
    editor::close(true);
    let Some(mut desk) = DESK.take() else { return };
    let windows: Vec<HWND> = desk.items.iter().map(|item| item.window).collect();
    let host = desk.host;
    desk.items.clear();
    drop(desk);
    for window in windows.into_iter().chain([host]) {
        let _ = unsafe { DestroyWindow(window) };
    }
}

/// The glass, the font or the graphics device changed.
pub fn redraw() {
    with(|desk| {
        desk.read_look();
        desk.draw_all();
    });
}

pub fn set_up_glass_again() {
    with(|desk| desk.items.iter().for_each(|item| item.view.set_up_glass_again()));
}

/// Other windows moved, so other widgets may be covered now.
pub fn windows_moved() {
    with(Desk::look_around);
}

/// The names for the menu of the tray icon.
pub fn names(paths: &Paths) -> Vec<String> {
    if DESK.with_borrow(Option::is_none) {
        open(paths);
    }
    with(|desk| desk.library.iter().map(|widget| widget.name.clone()).collect()).unwrap_or_default()
}

/// Adds the widget at this place in `names` to the screen with the mouse.
pub fn add(index: usize) {
    let Some(Some((widget, monitors))) =
        with(|desk| Some((desk.library.get(index)?.clone(), desk.monitors.clone())))
    else {
        return;
    };
    let (x, y) = mouse();
    let Some(on) = monitor_at(&monitors, x, y) else { return };
    log::info!("widget added: {}", widget.id);
    app::change_settings(|settings| {
        settings.widgets.add(&widget, &widget.looks[0].id, on, &monitors);
    });
}

fn mouse() -> (f32, f32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x as f32, at.y as f32)
}

fn edges(rect: Rect) -> [i32; 4] {
    [rect.x, rect.y, rect.right(), rect.bottom()].map(|edge| edge.round() as i32)
}

/// The accent colour of Windows, in the version for dark surfaces.
fn accent() -> Rgba {
    UISettings::new()
        .and_then(|settings| settings.GetColorValue(UIColorType::AccentLight2))
        .map_or(Rgba::new(122, 184, 255), |color| Rgba::new(color.R, color.G, color.B))
}

fn local_wall() -> (Wall, f64) {
    let now = local_time::now();
    let offset = local_time::offset_at(now as i64);
    (to_wall(now as i64, |_| offset), now + f64::from(offset))
}

fn read_secrets(paths: &Paths) -> Secrets {
    let Ok(locked) = std::fs::read(paths.secrets()) else { return Secrets::default() };
    let open = secret::unlock(&locked).ok().and_then(|text| String::from_utf8(text).ok());
    open.and_then(|text| Secrets::parse(&text)).unwrap_or_else(|| {
        log::error!("the saved place and calendars cannot be read by this account");
        Secrets::default()
    })
}

fn needs(widget: &Widget, what: &str) -> bool {
    widget.needs.iter().any(|need| need == what)
}

impl Desk {
    fn new(paths: &Paths) -> Result<Self> {
        static REGISTER: Once = Once::new();
        if let Err(error) = builtin::unpack(&paths.built_in_widgets()) {
            log::error!("could not write the built-in widgets: {error}");
        }
        let all = load_all(&paths.built_in_widgets()).into_iter().chain(load_all(&paths.own_widgets()));
        let mut library: Vec<Rc<Widget>> = Vec::new();
        for widget in all {
            match widget {
                // Somebody's own version of a widget goes before ours.
                Ok(widget) => {
                    library.retain(|other| other.id != widget.id);
                    library.push(Rc::new(widget));
                }
                Err(error) => log::error!("{error}"),
            }
        }
        library.sort_by(|a, b| a.name.cmp(&b.name));

        let module: HINSTANCE = unsafe { GetModuleHandleW(None) }?.into();
        REGISTER.call_once(|| unsafe {
            let class = WNDCLASSW { hInstance: module, ..Default::default() };
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(widget_proc), lpszClassName: CLASS, ..class });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(host_proc), lpszClassName: HOST, ..class });
        });
        let host = unsafe {
            let name = w!("Custom Desktop widgets");
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                HOST,
                name,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module),
                None,
            )
        }?;
        let mut desk = Self {
            host,
            module,
            library,
            wanted: Widgets::default(),
            items: Vec::new(),
            monitors: widget_screens::all(),
            theme: Theme::default(),
            hour24: false,
            units: Units::default(),
            contents: Contents::load(&paths.widget_contents()),
            secrets: read_secrets(paths),
            pictures: Pictures::new(host, PICTURES),
            mail: Mailbox::new(host, NEWS),
            weather: None,
            live: None,
            measured: Vec::new(),
            media: None,
            playing: None,
            covers: 0,
            feeds: None,
            calendars: Vec::new(),
            paths: paths.clone(),
        };
        desk.read_look();
        Ok(desk)
    }

    fn read_look(&mut self) {
        let (color, strength) = glass::color();
        let strength = strength as f32 / 100.0;
        self.theme = Theme::new(Tint { glass: color.into(), strength, accent: accent(), text: None });
        if let Ok(studio) = studio::get() {
            let [display, body] = studio.fonts.families();
            (self.theme.display_font, self.theme.body_font) = (display, body);
        }
        self.hour24 = widget_data::hour24();
        self.units = self.secrets.units.unwrap_or_else(widget_data::units);
    }

    fn set(&mut self, wanted: &Widgets) {
        self.wanted = wanted.clone();
        self.read_look();
        let before = self.items.len();
        let stays = |item: &Item| wanted.placed.iter().any(|placed| placed.id == item.placed.id);
        let (stay, gone) = std::mem::take(&mut self.items).into_iter().partition(stays);
        self.items = stay;
        let gone: Vec<Item> = gone;
        for item in gone {
            let window = item.window;
            drop(item);
            let _ = unsafe { DestroyWindow(window) };
        }
        let places = arrange(&wanted.placed, &self.monitors, GAP);
        for placed in &wanted.placed {
            let Some(at) = places.iter().find(|place| place.id == placed.id) else {
                log::warn!("widget {} has no place", placed.id);
                continue;
            };
            if let Some(index) = self.items.iter().position(|item| item.placed.id == placed.id) {
                self.items[index].placed = placed.clone();
                self.put(index, at.clone());
                self.draw(index);
                continue;
            }
            let Some(widget) = self.library.iter().find(|widget| widget.id == placed.widget).cloned() else {
                log::warn!("there is no widget called {}", placed.widget);
                continue;
            };
            match self.create(placed, widget, at) {
                Ok(item) => {
                    self.items.push(item);
                    let index = self.items.len() - 1;
                    // Before drawing, because this can already have data.
                    self.start_sources();
                    self.draw(index);
                    report("fade in a widget", self.items[index].view.arrive());
                }
                Err(error) => log::error!("could not make a widget: {error}"),
            }
        }
        if self.items.len() != before {
            log::info!("{} widgets on the desktop", self.items.len());
        }
        self.look_around();
    }

    fn create(&self, placed: &Placed, widget: Rc<Widget>, at: &Position) -> Result<Item> {
        let [left, top, right, bottom] = edges(at.rect);
        unsafe {
            let window = CreateWindowExW(
                EXTRA_STYLE,
                CLASS,
                &HSTRING::from(&widget.name),
                STYLE,
                left,
                top,
                right - left,
                bottom - top,
                None,
                None,
                Some(self.module),
                None,
            )?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let rest = || Ok((OnDesktop::new(window)?, WidgetView::new(window)?));
            let (layer, view) = rest().inspect_err(|_: &windows::core::Error| {
                let _ = DestroyWindow(window);
            })?;
            Ok(Item {
                placed: placed.clone(),
                widget,
                at: at.clone(),
                view,
                scene: Scene::default(),
                data: Value::Nothing,
                settings: Value::Nothing,
                hidden: false,
                stale: false,
                drag: None,
                window,
                _layer: layer,
            })
        }
    }

    /// Moves the window. Draws nothing.
    fn put(&mut self, index: usize, at: Position) {
        let item = &mut self.items[index];
        if item.at == at {
            return;
        }
        item.at = at;
        let [left, top, right, bottom] = edges(item.at.rect);
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        report("move a widget", unsafe {
            SetWindowPos(item.window, None, left, top, right - left, bottom - top, flags)
        });
    }

    /// The data that this widget asked for.
    fn data_for(&self, item: &Item) -> Value {
        let content = self.contents.of(item.placed.id);
        let value = |need: &str| match need {
            "time" => Value::Time(local_wall().0),
            "weather" => self.weather_values(),
            "pictures" => content.picture_values(),
            "notes" => content.note_values(),
            "tasks" => content.task_values(),
            "calendar" => calendar::values(
                &self.calendars,
                local_time::now() as i64,
                widget_data::first_weekday(),
                &local_time::offset_at,
            ),
            "media" => self.media_values(),
            _ => self
                .measured
                .iter()
                .find(|(source, _)| source.name() == need)
                .map_or(Value::Nothing, |(_, update)| update.values(self.units)),
        };
        Value::map(item.widget.needs.iter().map(|need| (need.as_str(), value(need))))
    }

    fn weather_values(&self) -> Value {
        let Some(weather) = &self.weather else { return Value::Nothing };
        let status = match weather.state() {
            State::Ready(_) => return weather.values(self.units),
            // The widget then asks for a place by itself.
            State::NotSet => return Value::Nothing,
            State::Loading => "Getting the weather",
            State::NoLocation(LocateError::Denied) => "Windows does not share the location",
            State::NoLocation(LocateError::Unavailable) => "The location is not known",
        };
        Value::map([("status", status.into())])
    }

    fn media_values(&self) -> Value {
        let Some(playing) = &self.playing else {
            return Value::map([("playing", Value::from(false)), ("idle", true.into())]);
        };
        let cover = playing.cover.as_ref().map_or(Value::Nothing, |_| Value::Image(self.cover_name()));
        let progress = playing.progress.map_or(Value::Nothing, |progress| {
            // In steps, so that a bar is not drawn again for less than a pixel.
            Value::Number((f64::from(progress.fraction(Instant::now())) * 400.0).floor() / 400.0)
        });
        Value::map([
            ("title", Value::from(playing.song.title.0.as_str())),
            ("artist", playing.song.artist.0.as_str().into()),
            ("cover", cover),
            ("progress", progress),
            ("playing", playing.playing.into()),
        ])
    }

    fn cover_name(&self) -> String {
        format!("cover {}", self.covers)
    }

    /// Draws a widget again, whatever has changed.
    fn draw(&mut self, index: usize) {
        let data = self.data_for(&self.items[index]);
        let studio = match studio::get() {
            Ok(studio) => studio,
            Err(error) => return log::error!("could not draw a widget: {error}"),
        };
        let item = &mut self.items[index];
        let settings = item.widget.settings_value(&item.placed.settings);
        let env = Env {
            data: &data,
            settings: &settings,
            theme: &self.theme,
            hour24: self.hour24,
            seed: item.placed.id.into(),
        };
        let size = item.at.rect.scaled(1.0 / item.at.scale).size();
        let look = item.widget.look(&item.placed.look);
        let mut scene = solve(&look.layout, size, item.at.scale, &env, &studio.fonts);
        scene.set_background(item.placed.background);
        let pictures = &self.pictures;
        let find = |picture: &Picture, side: f32| match picture {
            Picture::File(path) => pictures.get(&path.to_string_lossy(), side),
            Picture::Shared(name) => pictures.get(name, side),
        };
        report("draw a widget", item.view.draw(&scene, &find));
        (item.scene, item.data, item.settings, item.stale) = (scene, data, settings, false);
        if item.scene.has_meter() {
            self.show_sound();
        }
    }

    fn draw_all(&mut self) {
        for index in 0..self.items.len() {
            self.draw(index);
        }
        self.look_around();
    }

    /// Draws the widgets that show something else now. Only those that need `what`, if given.
    fn refresh(&mut self, what: Option<&str>) {
        for index in 0..self.items.len() {
            let item = &self.items[index];
            if what.is_some_and(|what| !needs(&item.widget, what)) {
                continue;
            }
            if item.hidden {
                self.items[index].stale = true;
                continue;
            }
            let data = self.data_for(item);
            let env = |data| Env {
                data,
                settings: &item.settings,
                theme: &self.theme,
                hour24: self.hour24,
                seed: item.placed.id.into(),
            };
            if item.scene.changed(&env(&item.data), &env(&data)) {
                self.draw(index);
            }
        }
        self.set_clock();
    }

    /// Wakes up when the next widget shows another time.
    fn set_clock(&self) {
        let seen = || self.items.iter().filter(|item| !item.hidden);
        let (_, second) = local_wall();
        let next = seen().map(|item| item.scene.wake()).max().unwrap_or(Wake::Never).wait(second);
        let playing = self.playing.as_ref();
        let moves = playing.is_some_and(|playing| playing.playing && playing.progress.is_some());
        let has_bar = |item: &Item| item.scene.uses.iter().any(|part| part.path == "media.progress");
        unsafe {
            if let Some(wait) = next {
                // A little later rather than a little too early.
                SetTimer(Some(self.host), CLOCK_TIMER, wait as u32 + 15, None);
            } else {
                let _ = KillTimer(Some(self.host), CLOCK_TIMER);
            }
            if moves && seen().any(has_bar) {
                SetTimer(Some(self.host), SONG_TIMER, 1_000, None);
            } else {
                let _ = KillTimer(Some(self.host), SONG_TIMER);
            }
        }
    }

    /// Finds out which widgets can be seen, and starts or stops what they need.
    fn look_around(&mut self) {
        if self.items.is_empty() {
            return self.start_sources();
        }
        let windows = monitor::windows();
        for item in &mut self.items {
            let hidden = sight::is_hidden(edges(item.at.rect), &windows);
            if item.hidden != hidden {
                item.hidden = hidden;
                log::debug!("widget {} is {}", item.placed.id, if hidden { "covered" } else { "in sight" });
            }
        }
        self.start_sources();
        for index in 0..self.items.len() {
            if self.items[index].stale && !self.items[index].hidden {
                self.draw(index);
            }
        }
        self.refresh(Some("time"));
    }

    fn needed(&self, what: &str, in_sight: bool) -> bool {
        self.items.iter().any(|item| !(in_sight && item.hidden) && needs(&item.widget, what))
    }

    /// Measures only what somebody can see.
    fn start_sources(&mut self) {
        if !self.needed("weather", false) {
            self.weather = None;
        } else if self.weather.is_none() {
            self.start_weather();
        }

        let wanted: Vec<Source> =
            Source::ALL.into_iter().filter(|source| self.needed(source.name(), true)).collect();
        if self.live.is_none() && !wanted.is_empty() {
            let mail = self.mail.clone();
            self.live = Some(Live::new(move |update| mail.put(News::Live(update))));
        }
        if let Some(live) = &mut self.live {
            live.want(wanted);
        }

        if !self.needed("media", false) {
            (self.media, self.playing) = (None, None);
        } else if self.media.is_none() {
            let mail = self.mail.clone();
            match Media::watch(move |playing| mail.put(News::Media(playing))) {
                Ok(media) => self.media = Some(media),
                Err(error) => log::error!("widgets cannot follow the music: {error}"),
            }
        }

        if !self.needed("calendar", false) || self.secrets.calendars.is_empty() {
            self.feeds = None;
        } else if self.feeds.is_none() {
            self.start_calendars();
        }
    }

    fn start_calendars(&mut self) {
        let http = match Http::with_limit(16 * 1024 * 1024) {
            Ok(http) => Arc::new(http),
            Err(error) => return log::error!("no calendars without the internet functions: {error}"),
        };
        match Feeds::start(self.secrets.calendars.clone(), http, self.mail.clone()) {
            Ok(feeds) => self.feeds = Some(feeds),
            Err(error) => log::error!("could not start reading calendars: {error}"),
        }
    }

    fn start_weather(&mut self) {
        static WATCH: Once = Once::new();
        let http = match Http::new() {
            Ok(http) => Arc::new(http),
            Err(error) => return log::error!("no weather without the internet functions: {error}"),
        };
        let mail = self.mail.clone();
        let changed = move || mail.put(News::Weather);
        let place = self.secrets.place.clone();
        match Weather::start(&self.paths, place, http, Box::new(location::Windows), changed) {
            Ok(weather) => self.weather = Some(weather),
            Err(error) => log::error!("could not start the weather: {error}"),
        }
        WATCH.call_once(|| {
            let mail = self.mail.clone();
            wake::watch(move || mail.put(News::Woke));
        });
    }

    /// Returns places to choose from, if that is what arrived.
    fn read_news(&mut self) -> Option<Vec<Place>> {
        let mut found = None;
        for news in self.mail.take() {
            match news {
                News::Weather => self.refresh(Some("weather")),
                News::Woke => {
                    if let Some(weather) = &self.weather {
                        weather.wake();
                    }
                    if let Some(feeds) = &self.feeds {
                        feeds.set(self.secrets.calendars.clone());
                    }
                    self.refresh(None);
                }
                News::Places(Ok(places)) => found = Some(places),
                News::Places(Err(_)) => {
                    log::warn!("the search for a place failed");
                    found = Some(Vec::new());
                }
                News::Live(update) => {
                    let source = update.source();
                    self.measured.retain(|(old, _)| *old != source);
                    self.measured.push((source, update));
                    if source == Source::Sound {
                        self.show_sound();
                    } else {
                        self.refresh(Some(source.name()));
                    }
                }
                News::Media(playing) => self.song_changed(playing),
                News::Calendars(calendars) => {
                    self.calendars = calendars;
                    self.refresh(Some("calendar"));
                }
            }
        }
        found
    }

    fn song_changed(&mut self, playing: Option<Playing>) {
        let cover = |playing: &Option<Playing>| playing.as_ref().and_then(|playing| playing.cover.clone());
        let new = cover(&playing);
        if new != cover(&self.playing) {
            self.covers += 1;
            if let Some(cover) = new {
                self.pictures.share(&self.cover_name(), cover.0);
            }
        }
        self.playing = playing;
        self.refresh(Some("media"));
        self.forget_pictures();
    }

    fn show_sound(&self) {
        let levels = self.measured.iter().find_map(|(_, update)| match update {
            Update::Sound(levels) => Some(levels.as_slice()),
            _ => None,
        });
        for item in self.items.iter().filter(|item| !item.hidden && item.scene.has_meter()) {
            report("move the bars of a widget", item.view.levels(levels.unwrap_or_default()));
        }
    }

    /// Pictures that nobody shows any more take no memory.
    fn forget_pictures(&mut self) {
        let mut names = BTreeSet::from([self.cover_name()]);
        for item in &self.items {
            names.extend(self.contents.of(item.placed.id).pictures.iter().map(|path| path.0.clone()));
        }
        self.pictures.keep(&names);
    }

    fn pictures_arrived(&mut self) {
        let names = self.pictures.collect();
        for index in 0..self.items.len() {
            let shows = self.items[index].scene.commands.iter().any(|command| match &command.draw {
                Draw::Image { image: Picture::Shared(name), .. } => names.contains(name),
                Draw::Image { image: Picture::File(path), .. } => names.contains(&*path.to_string_lossy()),
                _ => false,
            });
            if shows {
                self.draw(index);
            }
        }
    }

    fn screens_changed(&mut self) {
        let now = widget_screens::all();
        // For a moment there can be none at all.
        if now.is_empty() || now == self.monitors {
            return;
        }
        self.monitors = now;
        let wanted = self.wanted.clone();
        self.set(&wanted);
    }

    fn find(&self, window: HWND) -> Option<usize> {
        self.items.iter().position(|item| item.window == window)
    }

    /// What can be clicked under the mouse.
    fn hit(&self, index: usize) -> Option<&Hit> {
        let (item, (x, y)) = (&self.items[index], mouse());
        item.scene.hit(x - item.at.rect.x, y - item.at.rect.y)
    }

    fn grip(&self, index: usize) -> Grip {
        let (item, (x, y)) = (&self.items[index], mouse());
        Grip::at(item.at.rect, x, y, EDGE * item.at.scale)
    }

    fn cursor(&self, index: usize) -> PCWSTR {
        let item = &self.items[index];
        let grip = item.drag.as_ref().map_or_else(|| self.grip(index), |drag| drag.grip);
        match grip {
            Grip::Resize(x, y) if !item.placed.locked => match (x, y) {
                (0, _) => IDC_SIZENS,
                (_, 0) => IDC_SIZEWE,
                _ if x == y => IDC_SIZENWSE,
                _ => IDC_SIZENESW,
            },
            _ if self.hit(index).is_some() => IDC_HAND,
            _ => IDC_ARROW,
        }
    }

    fn press(&mut self, window: HWND) {
        let Some(index) = self.find(window) else { return };
        let grip = if self.items[index].placed.locked { Grip::Move } else { self.grip(index) };
        let item = &mut self.items[index];
        let monitor = item.at.monitor.clone();
        item.drag = Some(Drag { from: mouse(), start: item.at.rect, grip, moved: false, monitor });
        unsafe { SetCapture(window) };
    }

    fn drag(&mut self, window: HWND) {
        let Some(index) = self.find(window) else { return };
        let (x, y) = mouse();
        let here = monitor_at(&self.monitors, x, y).cloned();
        let snap = self.wanted.snap && unsafe { GetKeyState(VK_MENU.0.into()) } >= 0;
        let item = &mut self.items[index];
        let Some(drag) = &mut item.drag else { return };
        let far = (x - drag.from.0).hypot(y - drag.from.1);
        if item.placed.locked || !drag.moved && far < CLICK * item.at.scale {
            return;
        }
        drag.moved = true;
        if drag.grip == Grip::Move
            && let Some(here) = &here
            && here.key != drag.monitor
        {
            // As large as before for the eye, and with the mouse on the same spot of the widget.
            let old = self.monitors.iter().find(|monitor| monitor.key == drag.monitor);
            let factor = here.scale / old.map_or(here.scale, |old| old.scale);
            let (left, top) = (drag.from.0 - drag.start.x, drag.from.1 - drag.start.y);
            let size = drag.start.scaled(factor).size();
            drag.start = Rect::new(x - left * factor, y - top * factor, size.width, size.height);
            drag.from = (x, y);
            drag.monitor.clone_from(&here.key);
        }
        let Some(on) = self.monitors.iter().find(|monitor| monitor.key == drag.monitor) else { return };
        let (start, from, grip, id) = (drag.start, drag.from, drag.grip, item.placed.id);
        let scaled = |size: Size| Size::new(size.width * on.scale, size.height * on.scale);
        let (minimum, maximum) = (scaled(item.widget.minimum), scaled(item.widget.maximum));
        let others: Vec<Rect> = self
            .items
            .iter()
            .filter(|other| other.placed.id != id && other.at.monitor == on.key)
            .map(|other| other.at.rect)
            .collect();
        let limits = Limits {
            area: on.area,
            minimum,
            maximum,
            others: &others,
            snap: if snap { SNAP * on.scale } else { 0.0 },
            gap: GAP * on.scale,
        };
        let rect = placement::drag(start, grip, x - from.0, y - from.1, &limits);
        let at = Position { id, monitor: on.key.clone(), rect, scale: on.scale };
        let before = &self.items[index].at;
        let redraw = before.rect.size() != rect.size() || before.scale != at.scale;
        self.put(index, at);
        if redraw {
            self.draw(index);
        }
    }

    /// Ends a drag or a click. Gives the widget to save, or what was clicked.
    fn release(&mut self, window: HWND) -> Option<Released> {
        let index = self.find(window)?;
        let drag = self.items[index].drag.take()?;
        if !drag.moved {
            return self.hit(index).cloned().map(|hit| Released::Click(self.items[index].placed.id, hit));
        }
        let item = &mut self.items[index];
        let on = self.monitors.iter().find(|monitor| monitor.key == item.at.monitor)?;
        item.placed.put(item.at.rect, on, &self.monitors);
        Some(Released::Moved(item.placed.clone()))
    }

    fn save_contents(&mut self, need: &str) {
        if let Err(error) = self.contents.save(&self.paths.widget_contents()) {
            log::error!("could not save what is in the widgets: {}", error.kind());
        }
        self.refresh(Some(need));
        self.forget_pictures();
    }

    fn save_secrets(&mut self) {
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
        self.save_secrets();
        if let Some(weather) = &self.weather {
            weather.set_location(place);
        }
        self.refresh(Some("weather"));
    }

    fn set_calendars(&mut self) {
        self.save_secrets();
        if let Some(feeds) = &self.feeds {
            feeds.set(self.secrets.calendars.clone());
        }
        if self.secrets.calendars.is_empty() {
            self.calendars.clear();
        }
        self.start_sources();
        self.refresh(Some("calendar"));
    }

    /// The part of the menu that only some widgets have.
    fn own_menu(&self, item: &Item) -> Vec<Entry<Choice>> {
        let has = |need| needs(&item.widget, need);
        let content = self.contents.of(item.placed.id);
        let mut entries = Vec::new();
        if has("weather") {
            let units = [("Fahrenheit", Units::Fahrenheit), ("Celsius", Units::Celsius)]
                .map(|(name, unit)| Entry::Item(name.into(), unit == self.units, Choice::Units(unit)));
            let follows = self.secrets.place == Location::FollowDevice;
            entries.extend([
                Entry::item("Choose a place...", Choice::Do(Action::Choose)),
                Entry::Item("Follow this PC".into(), follows, Choice::Follow),
                Entry::Menu("Temperature".into(), units.into()),
            ]);
            // The services ask for this next to their weather.
            let credits = self.weather.as_ref().map(Weather::credits).unwrap_or_default();
            entries.extend(credits.into_iter().map(|(words, link)| Entry::item(words, Choice::Open(link))));
            entries.push(Entry::Line);
        }
        if has("pictures") {
            entries.push(Entry::item("Choose pictures...", Choice::Do(Action::Choose)));
            if content.pictures.len() > 1 {
                entries.push(Entry::item("Next picture", Choice::Do(Action::NextPicture)));
            }
            entries.push(Entry::Line);
        }
        if has("tasks") {
            entries.push(Entry::item("Add a task...", Choice::Do(Action::Add)));
            if content.tasks.iter().any(|task| task.done) {
                entries.push(Entry::item("Remove finished tasks", Choice::RemoveDone));
            }
            entries.push(Entry::Line);
        }
        if has("calendar") {
            entries.push(Entry::item("Add a calendar...", Choice::AddCalendar));
            let all = 0..self.secrets.calendars.len();
            let all =
                all.map(|at| Entry::Item(format!("Calendar {}", at + 1), false, Choice::ForgetCalendar(at)));
            let all: Vec<_> = all.collect();
            if !all.is_empty() {
                entries.push(Entry::Menu("Remove a calendar".into(), all));
            }
            entries.push(Entry::Line);
        }
        entries
    }

    fn menu(&self, index: usize) -> Vec<Entry<Choice>> {
        let item = &self.items[index];
        let (placed, widget) = (&item.placed, &item.widget);
        let mut entries = self.own_menu(item);
        if widget.looks.len() > 1 {
            let now = &widget.look(&placed.look).id;
            let looks = widget.looks.iter();
            let looks = looks
                .map(|look| Entry::Item(look.name.clone(), look.id == *now, Choice::Look(look.id.clone())));
            entries.push(Entry::Menu("Look".into(), looks.collect()));
        }
        let size = item.at.rect.scaled(1.0 / item.at.scale).size();
        let sizes = SIZES.map(|(name, factor)| {
            let wanted = widget.sized(&placed.look, factor);
            let same = (wanted.width - size.width).abs() < 1.5 && (wanted.height - size.height).abs() < 1.5;
            Entry::Item(name.into(), same, Choice::Size(factor))
        });
        entries.push(Entry::Menu("Size".into(), sizes.into()));
        let on = [("Glass", Background::Glass), ("Plain", Background::Plain), ("None", Background::None)]
            .map(|(name, on)| Entry::Item(name.into(), on == placed.background, Choice::On(on)));
        entries.push(Entry::Menu("Background".into(), on.into()));
        for setting in &widget.settings {
            let now = item.settings.at(&setting.id).map(std::borrow::Cow::into_owned).unwrap_or_default();
            let line = |name: &str, value: &str| {
                let choice = Choice::Set(setting.id.clone(), value.into());
                Entry::Item(name.into(), now == Value::from(value), choice)
            };
            match &setting.kind {
                SettingKind::Toggle { .. } => {
                    let choice = Choice::Set(setting.id.clone(), (!now.is_yes()).into());
                    entries.push(Entry::Item(setting.name.clone(), now.is_yes(), choice));
                }
                SettingKind::Choice { options, .. } => {
                    let options = options.iter().map(|option| line(option, option));
                    entries.push(Entry::Menu(setting.name.clone(), options.collect()));
                }
                SettingKind::Color { .. } => {
                    let colors = [
                        ("Text", "text"),
                        ("Accent", "accent"),
                        ("Warm", "warm"),
                        ("Cool", "cool"),
                        ("Dark", "ink"),
                    ];
                    let colors = colors.map(|(name, color)| line(name, color));
                    entries.push(Entry::Menu(setting.name.clone(), colors.into()));
                }
                // These need the settings window.
                SettingKind::Number { .. } | SettingKind::Text { .. } => {}
            }
        }
        let all = self.library.iter().enumerate();
        let all = all.map(|(at, widget)| Entry::item(&widget.name, Choice::Add(at)));
        entries.extend([
            Entry::Line,
            Entry::Item("Lock in place".into(), placed.locked, Choice::Lock),
            Entry::Item("Snap to edges".into(), self.wanted.snap, Choice::Snap),
            Entry::Menu("Add a widget".into(), all.collect()),
            Entry::Line,
            Entry::item("Remove", Choice::Remove),
        ]);
        entries
    }
}

/// Changes one widget in the settings file.
fn change(id: u32, change: impl FnOnce(&mut Placed)) {
    app::change_settings(|settings| {
        if let Some(placed) = settings.widgets.find(id) {
            change(placed);
        }
    });
}

fn resize(id: u32, look: Option<String>, factor: f32) {
    let planned = with(|desk| {
        let item = desk.items.iter().find(|item| item.placed.id == id)?;
        let on = desk.monitors.iter().find(|monitor| monitor.key == item.at.monitor)?;
        let size = item.widget.sized(look.as_deref().unwrap_or(&item.placed.look), factor);
        let (width, height) = (size.width * on.scale, size.height * on.scale);
        // The side nearest to the edge of the screen stays where it is.
        let rect = item.at.rect;
        let left = if rect.center().0 > on.area.center().0 { rect.right() - width } else { rect.x };
        let left = left.clamp(on.area.x, (on.area.right() - width).max(on.area.x));
        let top = rect.y.clamp(on.area.y, (on.area.bottom() - height).max(on.area.y));
        Some((Rect::new(left, top, width, height), on.clone(), desk.monitors.clone()))
    });
    let Some(Some((rect, on, monitors))) = planned else { return };
    change(id, |placed| {
        if let Some(look) = look {
            placed.look = look;
        }
        placed.put(rect, &on, &monitors);
    });
}

fn choose(id: u32, choice: Choice) {
    match choice {
        Choice::Look(look) => resize(id, Some(look), 1.0),
        Choice::Size(factor) => resize(id, None, factor),
        Choice::On(background) => change(id, |placed| placed.background = background),
        Choice::Set(name, value) => change(id, |placed| drop(placed.settings.insert(name, value))),
        Choice::Lock => change(id, |placed| placed.locked = !placed.locked),
        Choice::Snap => app::change_settings(|settings| settings.widgets.snap = !settings.widgets.snap),
        Choice::Remove => {
            log::info!("widget removed");
            app::change_settings(|settings| settings.widgets.remove(id));
            with(|desk| {
                desk.contents.remove(id);
                desk.save_contents("");
            });
        }
        Choice::Do(action) => act(id, action, ""),
        Choice::Follow => {
            let mail = with(|desk| {
                desk.set_place(Location::FollowDevice);
                desk.mail.clone()
            });
            if let Some(mail) = mail {
                report("ask for the location", location::ask(move |_| mail.put(News::Woke)));
            }
        }
        Choice::Units(units) => {
            with(|desk| {
                (desk.secrets.units, desk.units) = (Some(units), units);
                desk.save_secrets();
                desk.refresh(None);
            });
        }
        Choice::Open(link) => app::open_page(link),
        Choice::AddCalendar => ask_calendar(id, "Secret address in iCal format"),
        Choice::ForgetCalendar(at) => {
            with(|desk| {
                if at < desk.secrets.calendars.len() {
                    desk.secrets.calendars.remove(at);
                }
                desk.set_calendars();
            });
        }
        Choice::RemoveDone => {
            with(|desk| {
                desk.contents.change(id).remove_done();
                desk.save_contents("tasks");
            });
        }
        Choice::Add(at) => add(at),
    }
}

/// Carries out what a click asks for.
fn act(id: u32, action: Action, target: &str) {
    let press = |button| {
        with(|desk| desk.media.as_ref().map(|media| media.press(button)));
    };
    match action {
        Action::PlayPause => press(Button::PlayPause),
        Action::Next => press(Button::Next),
        Action::Previous => press(Button::Previous),
        Action::Tick => {
            with(|desk| {
                desk.contents.change(id).tick(target);
                desk.save_contents("tasks");
            });
        }
        Action::NextPicture => {
            with(|desk| {
                desk.contents.change(id).next_picture();
                desk.save_contents("pictures");
            });
        }
        Action::Add => ask(id, "New task", move |text| {
            with(|desk| {
                desk.contents.change(id).add_task(&text);
                desk.save_contents("tasks");
            });
        }),
        Action::Edit => write_note(id),
        Action::Choose => {
            let widget = with(|desk| {
                desk.items.iter().find(|item| item.placed.id == id).map(|item| item.widget.clone())
            });
            let Some(Some(widget)) = widget else { return };
            if needs(&widget, "weather") {
                ask_place(id);
            } else if needs(&widget, "calendar") {
                ask_calendar(id, "Secret address in iCal format");
            } else if needs(&widget, "pictures") {
                choose_pictures(id);
            }
        }
    }
}

fn ask_place(id: u32) {
    ask(id, "Town or postcode for the weather", |text| {
        with(|desk| {
            let mail = desk.mail.clone();
            if let Some(weather) = desk.weather.as_ref().filter(|_| !text.trim().is_empty()) {
                weather.search(text.trim(), move |found| mail.put(News::Places(found)));
            }
        });
    });
}

fn ask_calendar(id: u32, title: &str) {
    ask(id, title, move |text| {
        if text.trim().is_empty() {
            return;
        }
        let address = match calendar::FeedAddress::parse(&text) {
            Ok(address) => address,
            // Ask again, and say what was wrong.
            Err(problem) => return ask_calendar(id, problem),
        };
        with(|desk| {
            desk.secrets.add_calendar(address.reveal());
            desk.set_calendars();
        });
    });
}

fn choose_pictures(id: u32) {
    let host = with(|desk| desk.host);
    let chosen = match widget_screens::choose_pictures(host) {
        Ok(chosen) => chosen,
        Err(error) => return log::error!("could not open the window for choosing pictures: {error}"),
    };
    if chosen.is_empty() {
        return;
    }
    with(|desk| {
        desk.contents.change(id).pictures = chosen.into_iter().map(cd_core::private::Private).collect();
        desk.save_contents("pictures");
    });
}

/// Asks for one line of text, right at the widget.
fn ask(id: u32, title: &str, done: impl FnOnce(String) + 'static) {
    let look = with(|desk| {
        let item = desk.items.iter().find(|item| item.placed.id == id)?;
        let on = desk.monitors.iter().find(|monitor| monitor.key == item.at.monitor)?;
        let (scale, (x, y)) = (item.at.scale, item.at.rect.center());
        let (width, height) = (340.0 * scale, 78.0 * scale);
        let left = (x - width / 2.0).clamp(on.area.x, (on.area.right() - width).max(on.area.x));
        let top = (y - height / 2.0).clamp(on.area.y, (on.area.bottom() - height).max(on.area.y));
        let [left, top, right, bottom] = edges(Rect::new(left, top, width, height));
        Some(EditorLook {
            place: RECT { left, top, right, bottom },
            title: title.to_owned(),
            font: desk.theme.body_font.clone(),
            size: 15.0 * scale,
            text: [245, 246, 248],
            paper: [36, 38, 44],
            lines: false,
        })
    });
    if let Some(Some(look)) = look {
        report("open a box to type in", editor::open(look, "", done));
    }
}

fn write_note(id: u32) {
    let found = with(|desk| {
        let item = desk.items.iter().find(|item| item.placed.id == id)?;
        let hit = item.scene.hits.iter().find(|hit| hit.action == Action::Edit)?;
        let commands = &item.scene.commands;
        let font = commands.iter().find_map(|command| match &command.draw {
            Draw::Text { font, .. } => Some(font.clone()),
            _ => None,
        })?;
        let paper = commands.iter().find_map(|command| match &command.draw {
            Draw::Fill { color, .. } if color.alpha == 255 => Some(*color),
            _ => None,
        });
        let paint = |color: Rgba| [color.red, color.green, color.blue];
        let (text, paper) = match paper {
            Some(paper) => (paint(paper.readable()), paint(paper)),
            None => ([245, 246, 248], [36, 38, 44]),
        };
        let at = item.at.rect;
        let [left, top, right, bottom] =
            edges(Rect { x: at.x + hit.rect.x, y: at.y + hit.rect.y, ..hit.rect });
        let look = EditorLook {
            place: RECT { left, top, right, bottom },
            title: String::new(),
            font: font.family,
            size: font.size,
            text,
            paper,
            lines: true,
        };
        Some((look, desk.contents.of(id).note.0.clone()))
    });
    let Some(Some((look, note))) = found else { return };
    let done = move |text: String| {
        with(|desk| {
            desk.contents.change(id).note = cd_core::private::Private(text.trim_end().to_owned());
            desk.save_contents("notes");
        });
    };
    report("open a note", editor::open(look, &note, done));
}

fn mouse_point() -> POINT {
    let (x, y) = mouse();
    POINT { x: x as i32, y: y as i32 }
}

fn pick_place(places: Vec<Place>) {
    let Some(host) = with(|desk| desk.host) else { return };
    let entries = if places.is_empty() {
        vec![Entry::Words("No such place found".into())]
    } else {
        places.into_iter().map(|place| Entry::Item(place.label(), false, place)).collect()
    };
    if let Some(place) = menu::show(host, mouse_point(), entries) {
        log::info!("a place for the weather was chosen");
        with(|desk| desk.set_place(Location::Place(place)));
    }
}

fn right_click(window: HWND) {
    let found = with(|desk| {
        let index = desk.find(window)?;
        Some((desk.items[index].placed.id, desk.host, desk.menu(index)))
    });
    let Some(Some((id, host, entries))) = found else { return };
    if let Some(choice) = menu::show(host, mouse_point(), entries) {
        choose(id, choice);
    }
}

unsafe extern "system" fn host_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        NEWS => {
            if let Some(Some(places)) = with(Desk::read_news) {
                pick_place(places);
            }
        }
        PICTURES => {
            with(Desk::pictures_arrived);
        }
        WM_TIMER if wparam.0 == SONG_TIMER => {
            with(|desk| desk.refresh(Some("media")));
        }
        WM_TIMER | WM_TIMECHANGE => {
            with(|desk| desk.refresh(Some("time")));
        }
        WM_DISPLAYCHANGE => {
            with(Desk::screens_changed);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

unsafe extern "system" fn widget_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_LBUTTONDOWN => {
            with(|desk| desk.press(window));
        }
        WM_MOUSEMOVE => {
            with(|desk| desk.drag(window));
        }
        // Or something else took the mouse in the middle of a drag. It stays where it got to.
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            let released = with(|desk| desk.release(window)).flatten();
            if message == WM_LBUTTONUP {
                let _ = unsafe { ReleaseCapture() };
            }
            match released {
                Some(Released::Moved(placed)) => change(placed.id, |old| *old = placed),
                Some(Released::Click(id, hit)) if message == WM_LBUTTONUP => act(id, hit.action, &hit.target),
                _ => {}
            }
        }
        WM_RBUTTONUP => right_click(window),
        WM_SETCURSOR => {
            if let Some(Some(name)) = with(|desk| Some(desk.cursor(desk.find(window)?))) {
                unsafe { SetCursor(LoadCursorW(None, name).ok()) };
            }
            return LRESULT(1);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
