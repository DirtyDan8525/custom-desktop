//! The notch window: where it sits, what it listens to, and what the mouse does.
//!
//! It sleeps until Windows, a player or its one timer says that something happened.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cd_core::lists::{Action, CABLE_SETTINGS, Page, Speaker};
use cd_core::live::batteries::Battery;
use cd_core::notch::{Notch, View};
use cd_core::notch_layout::{Hit, Layout, Part, Rect, Tile, VolumeRow, solve};
use cd_core::notch_style::{Item, NotchStyle};
use cd_core::{monitors, screen};
use cd_win::battery::BatteryWatch;
use cd_win::bluetooth::{Bluetooth, Devices};
use cd_win::media::{Button, Media, Playing};
use cd_win::quiet::Quiet;
use cd_win::radios::{Kind, RadioWatch, Radios, Switch};
use cd_win::speakers::Speakers;
use cd_win::volume::{App, AppVolume, Volumes};
use cd_win::wifi::{Around, Wifi};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_BACK, VK_DOWN,
    VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK,
    RIDEV_REMOVE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow, GetWindowRect,
    HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE, PBT_APMRESUMEAUTOMATIC, PostMessageW,
    RI_MOUSE_LEFT_BUTTON_DOWN, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_CAPTURECHANGED, WM_DPICHANGED, WM_INPUT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMECHANGE, WM_TIMER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::apps::Picture;
use crate::notch_view::{Data, FLOW, NotchView};
use crate::{app, clock, cover, fullscreen, monitor, report, sample, studio};

const CLASS: PCWSTR = w!("CustomDesktop.Notch");
/// A background thread left something in `NEWS`.
const HAS_NEWS: u32 = WM_APP + 20;
const TIMER: usize = 1;
/// Covers are kept this big, enough for the player on a screen at 300%.
const COVER_PIXELS: u32 = 192;

/// How far one step of the wheel goes, and one of the arrow keys for a volume.
const WHEEL: f32 = 60.0;
const LOUDER: f32 = 0.05;

/// What background threads found out, until the window picks it up. Only the latest counts.
#[derive(Default)]
struct News {
    playing: Option<(Option<Playing>, Option<Arc<Picture>>)>,
    radios: Option<Radios>,
    volumes: Option<Vec<AppVolume>>,
    quiet: Option<bool>,
    speakers: Option<Vec<Speaker>>,
    bluetooth: Option<Devices>,
    wifi: Option<Around>,
    battery: Option<Option<Battery>>,
}

static NEWS: Mutex<Option<News>> = Mutex::new(None);

/// A window handle is only a number, and PostMessage is safe from any thread.
fn tell(window: isize, put: impl FnOnce(&mut News)) {
    put(NEWS.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default());
    let _ = unsafe { PostMessageW(Some(HWND(window as _)), HAS_NEWS, WPARAM(0), LPARAM(0)) };
}

struct Window {
    window: HWND,
    style: NotchStyle,
    notch: Notch,
    /// `None` only while it is being made again.
    view: Option<NotchView>,
    data: Data,
    layout: Layout,
    screen: monitor::Screen,
    /// Sliding out of a screen until then, to come back on another one.
    leaving: Option<Instant>,
    /// The real size of the window, which is bigger than the notch while that shrinks.
    size: (i32, i32),
    settle_at: Option<Instant>,
    /// From the top middle of the window, in real pixels.
    mouse: Option<(f32, f32)>,
    pressed: Option<Spot>,
    /// What the arrow keys are on. The mouse takes over when it moves.
    selected: Option<Part>,
    /// Who had the keyboard before we took it for a list.
    keyboard_from: Option<HWND>,
    dragging: Option<App>,
    /// Hears about clicks anywhere, only while a click has opened the notch.
    listening: bool,
    media: Option<Media>,
    radios: Option<RadioWatch>,
    volumes: Option<Volumes>,
    speakers: Option<Speakers>,
    battery: Option<BatteryWatch>,
    /// Only while their lists are open.
    bluetooth: Option<Bluetooth>,
    wifi: Option<Wifi>,
    _quiet: Option<Quiet>,
}

thread_local! {
    static NOTCH: RefCell<Option<Window>> = const { RefCell::new(None) };
}

/// Windows can call back into us in the middle of something. Those calls are skipped.
fn with<R>(act: impl FnOnce(&mut Window) -> R) -> Option<R> {
    NOTCH.with(|notch| notch.try_borrow_mut().ok().and_then(|mut notch| notch.as_mut().map(act)))
}

pub fn open(module: HINSTANCE, style: &NotchStyle) -> Result<()> {
    let window = unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        // Fails harmlessly when the notch is turned off and on again.
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            CLASS,
            w!("Notch"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )?
    };
    let view = NotchView::new(window).inspect_err(|_| {
        let _ = unsafe { DestroyWindow(window) };
    })?;
    let target = window.0 as isize;
    let quiet = Quiet::watch(move |on| tell(target, |news| news.quiet = Some(on)));
    let mut notch = Window {
        window,
        style: style.clone(),
        notch: Notch::new(style.rules()),
        view: Some(view),
        data: Data::default(),
        layout: Layout::default(),
        screen: fullscreen::screen(monitors::Part::Notch).unwrap_or(monitor::Screen {
            whole: RECT::default(),
            free: RECT::default(),
            scale: 1.0,
        }),
        leaving: None,
        size: (0, 0),
        settle_at: None,
        mouse: None,
        pressed: None,
        selected: None,
        keyboard_from: None,
        dragging: None,
        listening: false,
        media: if sample::is_on() { None } else { watch_media(target) },
        radios: None,
        volumes: None,
        speakers: None,
        battery: None,
        bluetooth: None,
        wifi: None,
        _quiet: quiet.inspect_err(|_| log::info!("Windows does not tell about do not disturb")).ok(),
    };
    if sample::is_on() {
        sample::fill(&mut notch.data);
        let song = notch.data.playing.as_ref().map(|playing| playing.song.clone());
        notch.notch.now_playing(Instant::now(), song, true);
    }
    notch.data.read_clock();
    notch.watch_what_is_needed();
    notch.notch.set_fullscreen(Instant::now(), fullscreen::is_hidden(monitors::Part::Notch));
    notch.update();
    NOTCH.set(Some(notch));
    Ok(())
}

pub fn close() {
    let Some(mut notch) = NOTCH.take() else { return };
    notch.listen(false);
    let window = notch.window;
    drop(notch);
    let _ = unsafe { DestroyWindow(window) };
}

pub fn is_open() -> bool {
    NOTCH.with(|notch| notch.try_borrow().is_ok_and(|notch| notch.is_some()))
}

pub fn apply(style: &NotchStyle) {
    with(|notch| {
        notch.style = style.clone();
        notch.notch.set_rules(style.rules());
        notch.watch_what_is_needed();
        notch.redraw();
    });
}

/// Something outside the notch changed what it looks like or where it goes.
pub fn redraw() {
    with(Window::redraw);
}

pub fn set_up_glass_again() {
    with(|notch| notch.view.as_ref().map(NotchView::set_up_glass_again));
}

/// Starts from nothing, for when the glass looks wrong.
pub fn rebuild() {
    with(|notch| {
        notch.view = None;
        match NotchView::new(notch.window) {
            Ok(view) => notch.view = Some(view),
            Err(error) => log::error!("could not start drawing the notch again: {error}"),
        }
        notch.redraw();
    });
}

/// A game started or ended somewhere, so the notch may have to go to another screen or hide.
pub fn change_screen() {
    with(|notch| {
        if notch.notch.set_fullscreen(Instant::now(), fullscreen::is_hidden(monitors::Part::Notch)) {
            (notch.mouse, notch.leaving) = (None, None);
            notch.find_screen();
            notch.redraw();
        } else {
            notch.go();
        }
    });
}

fn watch_media(target: isize) -> Option<Media> {
    // The same cover comes again with every pause, and is only decoded once.
    let last = RefCell::new(None);
    let media = Media::watch(move |playing| {
        let file = playing.as_ref().and_then(|playing| playing.cover.clone());
        let mut last = last.borrow_mut();
        if last.as_ref().map(|(known, _)| known) != file.as_ref() {
            *last = file.map(|file| {
                let picture = cover::decode(&file.0, COVER_PIXELS).ok().map(Arc::new);
                (file, picture)
            });
        }
        let picture = last.as_ref().and_then(|(_, picture)| picture.clone());
        tell(target, |news| news.playing = Some((playing, picture)));
    });
    media.inspect_err(|error| log::error!("no music in the notch: {error}")).ok()
}

/// Something that can be clicked. A radio can be switched, and its list can be opened.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    part: Part,
    opens: bool,
    place: Rect,
    radius: f32,
    in_list: bool,
}

impl Window {
    fn watch_what_is_needed(&mut self) {
        if sample::is_on() {
            return;
        }
        let target = self.window.0 as isize;
        let needs = |item| self.style.resting.contains(item) || self.style.expanded.contains(item);
        let (radios, volumes) = (needs(Item::Wifi) || needs(Item::Bluetooth), needs(Item::Volume));
        if !radios {
            self.radios = None;
        } else if self.radios.is_none() {
            self.radios = RadioWatch::start(move |now| tell(target, |news| news.radios = Some(now))).ok();
        }
        if !volumes {
            self.volumes = None;
        } else if self.volumes.is_none() {
            self.volumes = Volumes::watch(move |now| tell(target, |news| news.volumes = Some(now))).ok();
        }
        if !self.style.resting.contains(Item::Battery) {
            self.battery = None;
        } else if self.battery.is_none() {
            self.battery = BatteryWatch::start(move |now| tell(target, |news| news.battery = Some(now))).ok();
        }
        if !volumes {
            self.speakers = None;
            self.data.speakers.clear();
        } else if self.speakers.is_none() {
            self.speakers = Speakers::watch(move |now| tell(target, |news| news.speakers = Some(now))).ok();
        }
    }

    /// Devices and networks are only looked up while he looks at them.
    fn watch_list(&mut self) {
        if sample::is_on() {
            return;
        }
        let target = self.window.0 as isize;
        let view = self.notch.view();
        let on = |switch| switch == Some(Switch::On);
        if view != View::List(Page::Bluetooth) || !on(self.data.radios.bluetooth) {
            self.bluetooth = None;
        } else if self.bluetooth.is_none() {
            self.data.bluetooth = Devices::default();
            self.bluetooth =
                Bluetooth::watch(move |now| tell(target, |news| news.bluetooth = Some(now))).ok();
        }
        if view != View::List(Page::Wifi) || !on(self.data.radios.wifi) {
            self.wifi = None;
        } else if self.wifi.is_none() {
            self.data.wifi = Around::default();
            self.wifi = Wifi::watch(move |now| tell(target, |news| news.wifi = Some(now))).ok();
        }
    }

    fn redraw(&mut self) {
        if self.go() {
            return;
        }
        self.find_screen();
        self.data.read_clock();
        if let Some(view) = &self.view {
            view.color();
        }
        self.size = (0, 0);
        self.update();
    }

    /// While screens are being switched there may be none. Windows tells us again after that.
    fn find_screen(&mut self) {
        if let Some(screen) = fullscreen::screen(monitors::Part::Notch) {
            self.screen = screen;
        }
    }

    /// Starts to slide out if the notch has to go to another screen. Returns whether it is on its way.
    fn go(&mut self) -> bool {
        let Some(screen) = fullscreen::screen(monitors::Part::Notch) else { return false };
        if self.leaving.is_some() {
            return true;
        }
        if screen.whole == self.screen.whole || self.notch.view() == View::Hidden {
            return false;
        }
        let now = Instant::now();
        self.mouse = None;
        self.notch.cursor_left(now);
        if !studio::moves() || !fullscreen::is_there(monitor::edges(&self.screen.whole)) {
            self.leaving = Some(now);
        } else if let Some(view) = &self.view {
            view.slide(None, -(self.size.1 as f32));
            self.leaving = Some(now + FLOW);
        }
        self.schedule();
        self.leaving.is_some()
    }

    /// The notch is above the edge of the old screen.
    fn arrive(&mut self) {
        self.leaving = None;
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        self.find_screen();
        self.redraw();
        if let Some(view) = &self.view {
            view.slide(Some(-(self.size.1 as f32)), 0.0);
        }
    }

    /// Works out what to show, draws it, and makes the window fit.
    fn update(&mut self) {
        let now = Instant::now();
        self.watch_list();
        let Some(drawing) = &mut self.view else { return };
        let (pixel, whole) = (self.screen.scale, self.screen.whole);
        let room = ((whole.right - whole.left) as f32 / pixel, (whole.bottom - whole.top) as f32 / pixel);
        let view = self.notch.view();
        let shown = view != View::Hidden;
        let keyboard = matches!(view, View::Expanded | View::List(_));
        self.layout = solve(&view, &self.style, &drawing.facts(&self.data, &view, room));
        if let Some(list) = &self.layout.list {
            self.data.offset = list.offset;
        }
        match drawing.show(&view, &self.layout, &self.data, pixel) {
            Ok(size) if shown => {
                // Room for the old and the new shape until the glass has stopped moving.
                let fits = (size.0.max(self.size.0), size.1.max(self.size.1));
                self.resize(fits);
                self.settle_at = Some(now + FLOW);
            }
            Ok(_) => {}
            Err(error) => log::error!("could not draw the notch: {error}"),
        }
        if !keyboard {
            self.give_keyboard_back();
        }
        let _ = unsafe { ShowWindow(self.window, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        if shown {
            report::visible("notch");
        } else {
            self.size = (0, 0);
        }
        self.glow();
        self.listen(self.notch.is_pinned());
        self.show_progress();
        self.schedule();
    }

    fn resize(&mut self, size: (i32, i32)) {
        if size == self.size {
            return;
        }
        self.size = size;
        let (x, y) = (screen::middle(monitor::edges(&self.screen.whole), size.0), self.screen.whole.top);
        let top = Some(HWND_TOPMOST);
        let _ = unsafe { SetWindowPos(self.window, top, x, y, size.0, size.1, SWP_NOACTIVATE) };
    }

    /// Real pixels for one unit of the layout.
    fn scale(&self) -> f32 {
        self.screen.scale * self.layout.zoom
    }

    /// Where the mouse is in the layout.
    fn pointer(&self) -> Option<(f32, f32)> {
        let (x, y) = self.mouse?;
        Some((x / self.scale() + self.layout.width / 2.0, y / self.scale()))
    }

    fn hit(&self) -> Option<Hit> {
        let (x, y) = self.pointer()?;
        self.layout.at(x, y)
    }

    /// What a click here, this far from the left, would do. `None` if nothing.
    fn spot(&self, hit: &Hit, x: f32) -> Option<Spot> {
        let open = self.notch.view() == View::Expanded;
        let whole = |opens, radius| {
            Some(Spot { part: hit.part, opens, place: hit.place, radius, in_list: hit.in_list })
        };
        match hit.part {
            Part::Previous | Part::PlayPause | Part::Next | Part::Settings | Part::Back => whole(false, 14.0),
            Part::Wifi | Part::Bluetooth if open => {
                let switch = Tile::new(&hit.place).switch;
                let cable = hit.part == Part::Wifi && self.data.radios.wifi.is_none();
                if cable || !switch.contains(x, switch.y) {
                    return whole(true, 10.0);
                }
                let size = switch.height - 12.0;
                let place = Rect::new(switch.x + 6.0, switch.y + 6.0, size, size);
                Some(Spot { part: hit.part, opens: false, place, radius: size / 2.0, in_list: false })
            }
            Part::Speakers => whole(true, 8.0),
            Part::ListSwitch => whole(false, hit.place.height / 2.0),
            Part::More => whole(false, 8.0),
            Part::Row(index) => {
                let View::List(page) = self.notch.view() else { return None };
                let works = self.data.list(page).rows.get(index)?.action != Action::Nothing;
                if works { whole(false, 10.0) } else { None }
            }
            _ => None,
        }
    }

    fn spot_under_mouse(&self) -> Option<Spot> {
        self.spot(&self.hit()?, self.pointer()?.0)
    }

    fn glow(&mut self) {
        let place = match self.selected.and_then(|part| self.layout.find(part)) {
            // Also shown if a click would do nothing, or the arrow keys would seem stuck.
            Some(hit) => Some((hit.place, 10.0, hit.in_list)),
            None => self.spot_under_mouse().map(|spot| (spot.place, spot.radius, spot.in_list)),
        };
        if let Some(view) = &mut self.view {
            let _ = view.glow(place);
        }
    }

    fn progress_bar(&self) -> Option<Rect> {
        self.layout.find(Part::SongProgress).map(|hit| hit.place)
    }

    fn show_progress(&mut self) {
        let progress = self.data.playing.as_ref().and_then(|playing| playing.progress);
        if let (Some(place), Some(progress), Some(view)) = (self.progress_bar(), progress, &mut self.view) {
            let _ = view.progress(&place, progress.fraction(Instant::now()));
        }
    }

    /// One timer, for whatever comes first.
    fn schedule(&self) {
        let now = Instant::now();
        let has_time = self.layout.parts.iter().any(|(part, _)| matches!(part, Part::Clock | Part::Date));
        let minute = has_time.then(|| now + clock::until_next_minute() + Duration::from_millis(20));
        let progress = self.data.playing.as_ref().and_then(|playing| playing.progress);
        let song =
            self.progress_bar().and_then(|bar| progress?.next_step(now, (bar.width * self.scale()) as u32));
        let next =
            [minute, song, self.settle_at, self.leaving, self.notch.next_wake()].into_iter().flatten().min();
        unsafe {
            match next {
                Some(at) => {
                    let wait = at.saturating_duration_since(now).as_millis() as u32 + 1;
                    SetTimer(Some(self.window), TIMER, wait, None);
                }
                None => {
                    let _ = KillTimer(Some(self.window), TIMER);
                }
            }
        }
    }

    fn woke_up(&mut self) {
        self.read_news();
        let now = Instant::now();
        if self.leaving.is_some_and(|at| at <= now) {
            self.arrive();
        }
        if self.settle_at.is_some_and(|at| at <= now) {
            self.settle_at = None;
            if let Some(view) = &mut self.view {
                view.settled();
            }
            let scale = self.scale();
            let width = ((self.layout.width * scale).round() as i32 + 1) & !1;
            self.resize((width, (self.layout.height * scale).round() as i32));
        }
        let changed = self.notch.tick(now);
        if self.data.read_clock() | changed {
            self.opened(changed);
            self.update();
        } else {
            self.show_progress();
            self.schedule();
        }
    }

    /// Windows has no light event for plugging in a Bluetooth stick.
    fn opened(&self, changed: bool) {
        if let (true, View::Expanded, Some(radios)) = (changed, self.notch.view(), &self.radios) {
            radios.refresh();
        }
    }

    fn read_news(&mut self) {
        let news = NEWS.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(news) = news else { return };
        let now = Instant::now();
        if let Some((playing, cover)) = news.playing {
            let song = playing.as_ref().map(|playing| playing.song.clone());
            let on = playing.as_ref().is_some_and(|playing| playing.playing);
            (self.data.playing, self.data.cover) = (playing, cover);
            self.notch.now_playing(now, song, on);
        }
        if let Some(radios) = news.radios {
            self.data.radios = radios;
        }
        if let Some(mut volumes) = news.volumes {
            // Our own change comes back a moment later, when the mouse is already further.
            if let Some(mine) = self.dragging.as_ref().and_then(|app| volume_of(&mut self.data.volumes, app))
                && let Some(theirs) = volume_of(&mut volumes, &mine.app)
            {
                *theirs = mine.clone();
            }
            self.data.volumes = volumes;
        }
        if let Some(speakers) = news.speakers {
            self.data.speakers = speakers;
        }
        if let Some(battery) = news.battery {
            self.data.battery = battery;
        }
        if let Some(devices) = news.bluetooth {
            self.data.bluetooth = devices;
        }
        if let Some(around) = news.wifi {
            self.data.wifi = around;
        }
        if let Some(quiet) = news.quiet {
            log::info!("do not disturb is {}", if quiet { "on, so no messages pop up" } else { "off" });
            self.notch.set_do_not_disturb(now, quiet);
        }
        self.update();
    }

    fn mouse_moved(&mut self, x: i32, y: i32) {
        let scale = self.scale();
        let place = (x as f32 - self.size.0 as f32 / 2.0, y as f32);
        if self.dragging.is_some() {
            self.mouse = Some(place);
            return self.drag();
        }
        // The window is still bigger than the notch while that shrinks.
        if place.0.abs() > self.layout.width * scale / 2.0 || place.1 > self.layout.height * scale {
            return self.mouse_left();
        }
        let before = self.mouse.replace(place);
        let entered = before.is_none();
        if before != self.mouse {
            self.selected = None;
        }
        if entered {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            if self.notch.cursor_entered(Instant::now()) {
                self.update();
            }
            self.schedule();
        }
        self.glow();
    }

    fn mouse_left(&mut self) {
        if self.dragging.is_some() || self.mouse.take().is_none() {
            return;
        }
        self.pressed = None;
        if self.notch.cursor_left(Instant::now()) {
            self.update();
        }
        self.glow();
        self.schedule();
    }

    fn mouse_down(&mut self) {
        self.pressed = self.spot_under_mouse();
        let Some(Hit { part: Part::AppVolume(index), place, .. }) = self.hit() else { return };
        let x = self.pointer().unwrap_or_default().0;
        if VolumeRow::new(&place).grab(x).is_some()
            && let Some(volume) = self.data.volumes.get(index)
        {
            self.dragging = Some(volume.app.clone());
            unsafe { SetCapture(self.window) };
            self.drag();
        }
    }

    fn drag(&mut self) {
        let Some(app) = &self.dragging else { return };
        let Some(index) = self.data.volumes.iter().position(|volume| volume.app == *app) else { return };
        let row = self.layout.find(Part::AppVolume(index));
        let (Some(row), Some((x, _))) = (row, self.pointer()) else { return };
        let level = VolumeRow::new(&row.place).level(x);
        if let Some(volumes) = &self.volumes {
            volumes.set_level(app, level);
        }
        self.data.volumes[index].level = level;
        self.update();
    }

    fn stop_dragging(&mut self) {
        if self.dragging.take().is_none() {
            return;
        }
        // Windows does not say that the mouse left while we were holding on to it.
        let (mut mouse, mut place) = (POINT::default(), RECT::default());
        let known =
            unsafe { GetCursorPos(&mut mouse).is_ok() && GetWindowRect(self.window, &mut place).is_ok() };
        let inside =
            (place.left..place.right).contains(&mouse.x) && (place.top..place.bottom).contains(&mouse.y);
        if known && !inside {
            self.mouse_left();
        }
    }

    /// Returns the page of Windows that should open.
    fn mouse_up(&mut self) -> Option<&'static str> {
        let pressed = self.pressed.take();
        if self.dragging.is_some() {
            let _ = unsafe { ReleaseCapture() };
            self.stop_dragging();
            return None;
        }
        // Sliding off a button before letting go cancels the click.
        let spot = self.spot_under_mouse();
        if self.mouse.is_none() || spot != pressed {
            return None;
        }
        if let Some(spot) = spot {
            return self.activate(spot.part, spot.opens);
        }
        match self.hit() {
            Some(Hit { part: Part::AppVolume(index), .. }) => self.mute(index),
            _ => {
                let changed = self.notch.clicked(Instant::now());
                self.opened(changed);
                self.update();
            }
        }
        None
    }

    /// A click, or Enter. Returns the page of Windows that should open.
    fn activate(&mut self, part: Part, opens: bool) -> Option<&'static str> {
        let press = |button| self.media.iter().for_each(|media| media.press(button));
        match (part, self.notch.view()) {
            (Part::Previous, _) => press(Button::Previous),
            (Part::PlayPause, _) => press(Button::PlayPause),
            (Part::Next, _) => press(Button::Next),
            (Part::Settings, _) => return Some("ms-settings:"),
            (Part::Wifi, _) if self.data.radios.wifi.is_none() => return Some(CABLE_SETTINGS),
            (Part::Wifi, _) if opens => self.open_list(Page::Wifi),
            (Part::Bluetooth, _) if opens => self.open_list(Page::Bluetooth),
            (Part::Speakers, _) => self.open_list(Page::Sound),
            (Part::Wifi, _) | (Part::ListSwitch, View::List(Page::Wifi)) => self.switch(Kind::Wifi),
            (Part::Bluetooth, _) | (Part::ListSwitch, View::List(Page::Bluetooth)) => {
                self.switch(Kind::Bluetooth)
            }
            (Part::Back, _) => self.back(),
            (Part::More, View::List(page)) => return Some(self.data.list(page).more_at),
            (Part::AppVolume(index), _) => self.mute(index),
            (Part::Row(index), View::List(page)) => {
                let row = self.data.list(page).rows.into_iter().nth(index)?;
                return self.act(row.action);
            }
            _ => {}
        }
        None
    }

    fn act(&mut self, action: Action) -> Option<&'static str> {
        match action {
            Action::Nothing => {}
            Action::Windows(page) => return Some(page),
            Action::Bluetooth { device, connect } => {
                self.bluetooth.iter().for_each(|list| list.connect(device, connect))
            }
            Action::Join { name, profile } => self.wifi.iter().for_each(|list| list.join(&name, &profile)),
            Action::Leave => self.wifi.iter().for_each(Wifi::leave),
            Action::Speaker(id) => {
                // Shown right away. If Windows refuses, the next report puts it back.
                self.data.speakers.iter_mut().for_each(|speaker| speaker.chosen = speaker.id == id);
                self.speakers.iter().for_each(|speakers| speakers.choose(&id));
                self.update();
            }
        }
        None
    }

    fn open_list(&mut self, page: Page) {
        self.data.offset = 0.0;
        self.selected = None;
        if self.notch.open_list(Instant::now(), page) {
            self.take_keyboard();
            self.update();
        }
    }

    fn back(&mut self) {
        self.data.offset = 0.0;
        self.selected = None;
        if self.notch.back(Instant::now()) {
            self.update();
        }
    }

    /// Only after a click into a list. Until then the notch leaves the keyboard alone.
    fn take_keyboard(&mut self) {
        let front = unsafe { GetForegroundWindow() };
        if front != self.window && unsafe { SetForegroundWindow(self.window) }.as_bool() {
            self.keyboard_from = Some(front);
        }
    }

    fn give_keyboard_back(&mut self) {
        let Some(before) = self.keyboard_from.take() else { return };
        // He may have gone somewhere else by himself.
        if unsafe { GetForegroundWindow() } == self.window && !before.is_invalid() {
            let _ = unsafe { SetForegroundWindow(before) };
        }
    }

    /// Another window got the keyboard, for example with Alt+Tab.
    fn lost_keyboard(&mut self) {
        if self.keyboard_from.take().is_some() && self.notch.dismiss(Instant::now()) {
            self.update();
        }
    }

    /// Returns the page of Windows that should open.
    fn key(&mut self, key: VIRTUAL_KEY) -> Option<&'static str> {
        match key {
            VK_ESCAPE | VK_BACK => self.back(),
            VK_UP | VK_DOWN | VK_TAB => {
                let next = self.layout.step(self.selected, key != VK_UP);
                self.selected = next;
                let place = next.and_then(|part| self.layout.find(part)).filter(|hit| hit.in_list);
                if let (Some(hit), Some(list)) = (place, &self.layout.list) {
                    self.scroll_to(list.reveal(&hit.place));
                }
                self.glow();
            }
            VK_LEFT | VK_RIGHT => {
                if let Some(Part::AppVolume(index)) = self.selected
                    && let Some(volume) = self.data.volumes.get_mut(index)
                {
                    let change = if key == VK_LEFT { -LOUDER } else { LOUDER };
                    volume.level = (volume.level + change).clamp(0.0, 1.0);
                    if let Some(volumes) = &self.volumes {
                        volumes.set_level(&volume.app, volume.level);
                    }
                    self.update();
                } else if key == VK_LEFT && self.layout.list.is_some() {
                    self.back();
                }
            }
            VK_RETURN | VK_SPACE => return self.selected.and_then(|part| self.activate(part, false)),
            _ => {}
        }
        None
    }

    fn wheel(&mut self, steps: f32) {
        if let Some(list) = &self.layout.list {
            self.scroll_to(list.offset - steps * WHEEL);
            self.glow();
        }
    }

    fn scroll_to(&mut self, offset: f32) {
        let Some(list) = &mut self.layout.list else { return };
        let offset = offset.clamp(0.0, list.end());
        if offset == list.offset {
            return;
        }
        list.offset = offset;
        self.data.offset = offset;
        if let Some(view) = &self.view
            && let Err(error) = view.scroll(list)
        {
            log::error!("could not scroll: {error}");
        }
    }

    /// Shown right away. If Windows refuses, the next report puts it back.
    fn switch(&mut self, kind: Kind) {
        let state = match kind {
            Kind::Wifi => &mut self.data.radios.wifi,
            Kind::Bluetooth => &mut self.data.radios.bluetooth,
        };
        let on = match state {
            Some(Switch::On) => false,
            Some(Switch::Off) => true,
            _ => return,
        };
        *state = Some(if on { Switch::On } else { Switch::Off });
        if let Some(radios) = &self.radios {
            radios.set(kind, on);
        }
        self.update();
    }

    fn mute(&mut self, index: usize) {
        if let (Some(volume), Some(volumes)) = (self.data.volumes.get_mut(index), &self.volumes) {
            volume.muted = !volume.muted;
            volumes.set_muted(&volume.app, volume.muted);
            self.update();
        }
    }

    /// There is no keyboard focus to lose, so this is how a click somewhere else closes it.
    fn listen(&mut self, on: bool) {
        if on == self.listening {
            return;
        }
        self.listening = on;
        let mouse = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
            hwndTarget: if on { self.window } else { HWND::default() },
        };
        if let Err(error) = unsafe { RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32) } {
            log::warn!("could not listen for clicks outside the notch: {error}");
        }
    }

    fn clicked_somewhere(&mut self) {
        let (mut mouse, mut place) = (POINT::default(), RECT::default());
        let known =
            unsafe { GetCursorPos(&mut mouse).is_ok() && GetWindowRect(self.window, &mut place).is_ok() };
        let inside =
            (place.left..place.right).contains(&mouse.x) && (place.top..place.bottom).contains(&mouse.y);
        if known && !inside && self.notch.dismiss(Instant::now()) {
            self.update();
        }
    }
}

fn volume_of<'a>(volumes: &'a mut [AppVolume], app: &App) -> Option<&'a mut AppVolume> {
    volumes.iter_mut().find(|volume| volume.app == *app)
}

fn is_press(input: LPARAM) -> bool {
    let mut data = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let header = size_of::<RAWINPUTHEADER>() as u32;
    let place = Some((&raw mut data).cast());
    let read = unsafe { GetRawInputData(HRAWINPUT(input.0 as _), RID_INPUT, place, &mut size, header) };
    let buttons = unsafe { data.data.mouse.Anonymous.Anonymous.usButtonFlags };
    read != u32::MAX && u32::from(buttons) & RI_MOUSE_LEFT_BUTTON_DOWN != 0
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = (i32::from(lparam.0 as i16), i32::from((lparam.0 >> 16) as i16));
            with(|notch| notch.mouse_moved(x, y));
        }
        WM_MOUSELEAVE => {
            with(Window::mouse_left);
        }
        WM_LBUTTONDOWN => {
            with(Window::mouse_down);
        }
        WM_LBUTTONUP => {
            if let Some(Some(page)) = with(Window::mouse_up) {
                app::open_windows(page);
            }
        }
        WM_MOUSEWHEEL => {
            let steps = f32::from((wparam.0 >> 16) as i16) / 120.0;
            with(|notch| notch.wheel(steps));
        }
        WM_KEYDOWN => {
            if let Some(Some(page)) = with(|notch| notch.key(VIRTUAL_KEY(wparam.0 as u16))) {
                app::open_windows(page);
            }
        }
        WM_RBUTTONUP => app::show_menu(),
        WM_CAPTURECHANGED => {
            with(Window::stop_dragging);
        }
        WM_TIMER if wparam.0 == TIMER => {
            with(Window::woke_up);
        }
        HAS_NEWS => {
            // In the middle of something else, so look again in a moment.
            if with(Window::read_news).is_none() {
                unsafe { SetTimer(Some(window), TIMER, 50, None) };
            }
        }
        // Also when the time format was changed.
        WM_TIMECHANGE | WM_SETTINGCHANGE => {
            with(Window::woke_up);
        }
        WM_POWERBROADCAST if wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC => {
            with(Window::redraw);
        }
        // We work out the scale ourselves when the screens change.
        WM_DPICHANGED => {}
        _ => {
            if message == WM_ACTIVATE && wparam.0 as u32 & 0xffff == WA_INACTIVE {
                with(Window::lost_keyboard);
            }
            if message == WM_INPUT && is_press(lparam) {
                with(Window::clicked_somewhere);
            }
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
    }
    LRESULT(0)
}
