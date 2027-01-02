//! The notch window: where it sits, what it listens to, and what the mouse does.
//!
//! It sleeps until Windows, a player or its one timer says that something happened.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cd_core::notch::{Notch, View};
use cd_core::notch_layout::{Layout, Part, Rect, VolumeRow, solve};
use cd_core::notch_style::{Item, NotchStyle};
use cd_core::{monitors, screen};
use cd_win::media::{Button, Media, Playing};
use cd_win::quiet::Quiet;
use cd_win::radios::{Kind, RadioWatch, Radios, Switch};
use cd_win::volume::{App, AppVolume, Volumes};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK,
    RIDEV_REMOVE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, HWND_TOPMOST, IDC_ARROW,
    KillTimer, LoadCursorW, MA_NOACTIVATE, PBT_APMRESUMEAUTOMATIC, PostMessageW, RI_MOUSE_LEFT_BUTTON_DOWN,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetTimer, SetWindowPos, ShowWindow, WM_APP,
    WM_CAPTURECHANGED, WM_DPICHANGED, WM_INPUT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMECHANGE, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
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

/// What background threads found out, until the window picks it up. Only the latest counts.
#[derive(Default)]
struct News {
    playing: Option<(Option<Playing>, Option<Arc<Picture>>)>,
    radios: Option<Radios>,
    volumes: Option<Vec<AppVolume>>,
    quiet: Option<bool>,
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
    pressed: Option<Part>,
    dragging: Option<App>,
    /// Hears about clicks anywhere, only while a click has opened the notch.
    listening: bool,
    media: Option<Media>,
    radios: Option<RadioWatch>,
    volumes: Option<Volumes>,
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
        dragging: None,
        listening: false,
        media: if sample::is_on() { None } else { watch_media(target) },
        radios: None,
        volumes: None,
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

/// What can be clicked in this view, and how round it is.
fn clickable(part: Part, open: bool) -> Option<f32> {
    match part {
        Part::Previous | Part::PlayPause | Part::Next | Part::Settings => Some(14.0),
        Part::Wifi | Part::Bluetooth if open => Some(10.0),
        _ => None,
    }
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
        let Some(drawing) = &mut self.view else { return };
        let (pixel, whole) = (self.screen.scale, self.screen.whole);
        let room = ((whole.right - whole.left) as f32 / pixel, (whole.bottom - whole.top) as f32 / pixel);
        let view = self.notch.view();
        let (shown, open) = (view != View::Hidden, view == View::Expanded);
        self.layout = solve(&view, &self.style, &drawing.facts(&self.data, &view, room));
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
        let _ = unsafe { ShowWindow(self.window, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        if shown {
            report::visible("notch");
        } else {
            self.size = (0, 0);
        }
        self.glow(open);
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

    fn part(&self) -> Option<(Part, Rect)> {
        let (x, y) = self.pointer()?;
        self.layout.parts.iter().find(|(_, place)| place.contains(x, y)).copied()
    }

    fn glow(&mut self, open: bool) {
        let place = self.part().and_then(|(part, place)| Some((place, clickable(part, open)?)));
        if let Some(view) = &mut self.view {
            let _ = view.glow(place);
        }
    }

    fn progress_bar(&self) -> Option<Rect> {
        self.layout.parts.iter().find(|(part, _)| *part == Part::SongProgress).map(|(_, place)| *place)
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
        let entered = self.mouse.replace(place).is_none();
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
        self.glow(self.notch.view() == View::Expanded);
    }

    fn mouse_left(&mut self) {
        if self.dragging.is_some() || self.mouse.take().is_none() {
            return;
        }
        self.pressed = None;
        if self.notch.cursor_left(Instant::now()) {
            self.update();
        }
        self.glow(false);
        self.schedule();
    }

    fn mouse_down(&mut self) {
        let Some((part, place)) = self.part() else { return };
        self.pressed = Some(part);
        let Part::AppVolume(index) = part else { return };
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
        let row = self.layout.parts.iter().find(|(part, _)| *part == Part::AppVolume(index));
        let (Some((_, place)), Some((x, _))) = (row, self.pointer()) else { return };
        let level = VolumeRow::new(place).level(x);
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

    /// Returns whether the settings of Windows should open.
    fn mouse_up(&mut self) -> bool {
        let pressed = self.pressed.take();
        if self.dragging.is_some() {
            let _ = unsafe { ReleaseCapture() };
            self.stop_dragging();
            return false;
        }
        // Sliding off a button before letting go cancels the click.
        let part = self.part().map(|(part, _)| part);
        if self.mouse.is_none() || part != pressed {
            return false;
        }
        let open = self.notch.view() == View::Expanded;
        let press = |button| self.media.iter().for_each(|media| media.press(button));
        match part {
            Some(Part::Previous) => press(Button::Previous),
            Some(Part::PlayPause) => press(Button::PlayPause),
            Some(Part::Next) => press(Button::Next),
            Some(Part::Wifi) if open => self.switch(Kind::Wifi),
            Some(Part::Bluetooth) if open => self.switch(Kind::Bluetooth),
            Some(Part::AppVolume(index)) => self.mute(index),
            Some(Part::Settings) => return true,
            _ => {
                let changed = self.notch.clicked(Instant::now());
                self.opened(changed);
                self.update();
            }
        }
        false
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
            if with(Window::mouse_up) == Some(true) {
                app::open_windows_settings();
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
            if message == WM_INPUT && is_press(lparam) {
                with(Window::clicked_somewhere);
            }
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
    }
    LRESULT(0)
}
