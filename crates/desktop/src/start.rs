//! The Start menu: it grows out of the dock, in the same window and on the same glass. What is in it
//! and what the keys do is decided in `cd_core::start`. Here it gets its keys, icons and apps.

use std::cell::Cell;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use cd_core::paths::Paths;
use cd_core::settings;
use cd_core::start::App;
use cd_core::start::panel::{Effect, Held, Hit, Home, Item, Key, Panel};
use cd_core::start::place::{Around, Frame};
use cd_core::start::search::Index;
use cd_core::start::usage::{self, Usage};
use cd_win::installed;
use cd_win::start_key::StartKey;
use windows::UI::Composition::ContainerVisual;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, INPUT, INPUT_MOUSE, SendInput, VIRTUAL_KEY, VK_A, VK_BACK, VK_C, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_TAB, VK_UP, VK_V, VK_X,
};
use windows::Win32::UI::Shell::{
    IShellItem2, SEE_MASK_NOASYNC, SHCreateItemFromParsingName, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetCaretBlinkTime, GetCursorPos, GetForegroundWindow, IDC_IBEAM,
    IsWindow, KillTimer, LoadCursorW, PostMessageW, SW_SHOWNORMAL, SetCursor, SetForegroundWindow, SetTimer,
    WA_INACTIVE, WHEEL_DELTA, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SETCURSOR,
    WM_TIMER,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::apps::{self, Picture};
use crate::start_view::{Icons, StartView};
use crate::{dock, studio};

/// The worker found apps or icons.
const FOUND: u32 = WM_APP + 20;
/// The Windows key was pressed alone.
const WINDOWS_KEY: u32 = WM_APP + 21;
/// An app was started. The typing goes back to the window before, unless the app already took it.
const GIVE_BACK: u32 = WM_APP + 22;
const BLINK_TIMER: usize = 20;
const MOST_RESULTS: usize = 24;
/// Opening should feel instant.
const SLOW: Duration = Duration::from_millis(100);
/// Text on the clipboard.
const UNICODE_TEXT: u32 = 13;

enum Job {
    List,
    /// What they open, and how big.
    Icons(Vec<(String, i32)>),
}

enum Found {
    Apps(Box<Index>),
    Icon((String, i32), Option<Picture>),
}

static WORKER: OnceLock<Sender<Job>> = OnceLock::new();
static DONE: Mutex<Vec<Found>> = Mutex::new(Vec::new());
/// The dock that wants to know.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn post(window: isize, message: u32, value: usize) {
    let _ = unsafe { PostMessageW(Some(HWND(window as _)), message, WPARAM(value), LPARAM(0)) };
}

fn tell(found: Found) {
    DONE.lock().unwrap_or_else(|error| error.into_inner()).push(found);
    post(WINDOW.load(Ordering::Relaxed), FOUND, 0);
}

/// Reading apps and icons from Windows is slow, so it has a thread of its own.
fn ask(job: Job) {
    let worker = WORKER.get_or_init(|| {
        let (sender, jobs) = channel();
        let again = sender.clone();
        let started = std::thread::Builder::new().name("start-menu".into()).spawn(move || work(&jobs));
        if let Err(error) = started.and_then(|_| {
            installed::watch(move || {
                let _ = again.send(Job::List);
            })
        }) {
            log::error!("the Start menu may not notice new apps: {error}");
        }
        sender
    });
    let _ = worker.send(job);
}

fn work(jobs: &Receiver<Job>) {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut known: Vec<App> = Vec::new();
    // What was asked for last is on screen now, so that goes first.
    let mut icons: Vec<(String, i32)> = Vec::new();
    loop {
        let next = if icons.is_empty() { jobs.recv().ok() } else { jobs.try_recv().ok() };
        match next {
            Some(Job::List) => match installed::list() {
                Ok(mut apps) => {
                    apps.sort_by(|a, b| a.id.cmp(&b.id));
                    if apps != known {
                        log::info!("Start menu: {} apps", apps.len());
                        known.clone_from(&apps);
                        tell(Found::Apps(Box::new(Index::new(apps))));
                    }
                }
                Err(error) => log::error!("could not list the installed apps: {error}"),
            },
            Some(Job::Icons(wanted)) => icons.extend(wanted.into_iter().rev()),
            None => match icons.pop() {
                Some(key) => {
                    let picture = apps::icon(&key.0, key.1);
                    tell(Found::Icon(key, picture));
                }
                None => return,
            },
        }
    }
}

/// Everything about the menu. It belongs to the dock.
pub struct Menu {
    window: HWND,
    settings: settings::Start,
    index: Index,
    usage: Usage,
    paths: Option<Paths>,
    icons: Icons,
    around: Option<Around>,
    panel: Option<Panel>,
    /// Still there while the menu closes.
    view: Option<StartView>,
    generation: u32,
    /// Where the typing goes afterwards.
    before: HWND,
    key: Option<StartKey>,
    /// Between the left edges of the window and of the menu.
    pub shift: Cell<i32>,
    open_size: (i32, i32),
    mouse: (i32, i32),
    /// Selecting text with the mouse.
    dragging: bool,
    clicked: Option<(Instant, usize)>,
    on_power: bool,
    caret: bool,
    /// The first time is written down.
    timed: bool,
}

impl Menu {
    pub fn new(window: HWND, settings: &settings::Start) -> Self {
        let paths = Paths::from_env();
        let usage = paths.as_ref().map(|paths| Usage::load(&paths.opened(), usage::now()));
        WINDOW.store(window.0 as isize, Ordering::Relaxed);
        ask(Job::List);
        let mut menu = Self {
            window,
            settings: settings::Start::default(),
            index: Index::new(Vec::new()),
            usage: usage.unwrap_or_default(),
            paths,
            icons: Icons::default(),
            around: None,
            panel: None,
            view: None,
            generation: 0,
            before: HWND::default(),
            key: None,
            shift: Cell::new(0),
            open_size: (0, 0),
            mouse: (0, 0),
            dragging: false,
            clicked: None,
            on_power: false,
            caret: true,
            timed: false,
        };
        menu.apply(settings);
        menu
    }

    pub fn apply(&mut self, settings: &settings::Start) {
        if settings.windows_key != self.key.is_some() {
            // The old one has to be gone before there is a new one.
            self.key = None;
            if settings.windows_key {
                match StartKey::listen(self.window, WINDOWS_KEY) {
                    Ok(key) => self.key = Some(key),
                    Err(error) => log::error!("the Windows key stays with Windows: {error}"),
                }
            }
        }
        if self.settings != *settings {
            self.settings = settings.clone();
            self.home_changed();
        }
    }

    pub fn has_button(&self) -> bool {
        self.settings.button
    }

    pub fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    /// The size of the whole menu, from before it opens until it has closed.
    pub fn size(&self) -> Option<(i32, i32)> {
        self.view.is_some().then_some(self.open_size)
    }

    fn home(&self) -> Home {
        Home::new(&self.index, &self.usage, &self.settings, usage::now())
    }

    /// Call again when something around the menu changed. Nothing happens if it still fits.
    pub fn show(&mut self, around: Around, glass: &ContainerVisual) -> Result<()> {
        let studio = studio::get()?;
        let again = self.is_open();
        let fits = self.view.as_ref().zip(self.panel.as_ref()).is_some_and(|(v, p)| v.frame() == p.frame());
        if again && fits && self.around == Some(around) && self.generation == studio.generation() {
            return Ok(());
        }
        self.icons.check(&studio);
        self.generation = studio.generation();
        self.around = Some(around);
        let home = self.home();
        match &mut self.panel {
            Some(panel) => {
                panel.resize(around);
                panel.set_home(home);
            }
            None => self.panel = Some(Panel::new(around, home)),
        }
        let Some(panel) = &self.panel else { return Ok(()) };
        self.view = None;
        self.open_size = (panel.frame().open.width, panel.frame().open.height);
        let view = StartView::new(studio, glass, *panel.frame(), around.scale);
        self.view = Some(view.inspect_err(|_| self.panel = None)?);
        self.draw_all(true);
        if let Some(view) = &self.view {
            view.appear(again)?;
        }
        self.blink_from_now();
        Ok(())
    }

    /// Starts to close. Returns the window that had the keyboard before.
    pub fn close(&mut self) -> HWND {
        self.panel = None;
        (self.dragging, self.on_power) = (false, false);
        let _ = unsafe { KillTimer(Some(self.window), BLINK_TIMER) };
        if let Some(view) = &self.view {
            view.show_caret(false);
            view.leave();
        }
        std::mem::take(&mut self.before)
    }

    /// Nothing moves any more. Returns whether the window can be small again.
    pub fn settled(&mut self) -> bool {
        let over = !self.is_open() && self.view.take().is_some();
        if over {
            self.icons.tidy(self.home_icon());
        }
        over
    }

    /// Where the closed menu would open.
    pub fn place(&mut self, around: Around) {
        if self.around != Some(around) {
            self.prepare(around);
        }
    }

    /// The glass it lies on goes away.
    pub fn drop_view(&mut self) {
        self.view = None;
    }

    /// Reads the icons of the first page before anybody opens the menu.
    fn prepare(&mut self, around: Around) {
        if self.is_open() {
            return;
        }
        self.around = Some(around);
        if let Some(studio) = studio::existing() {
            self.icons.check(&studio);
        }
        let panel = Panel::new(around, self.home());
        let targets = panel.items().iter().map(|item| item.target.as_str());
        self.want(|icons| icons.missing(targets, panel.frame().icon));
    }

    fn want(&mut self, missing: impl FnOnce(&mut Icons) -> Vec<(String, i32)>) {
        let missing = missing(&mut self.icons);
        if !missing.is_empty() {
            ask(Job::Icons(missing));
        }
    }

    fn home_icon(&self) -> i32 {
        self.around.map_or(0, |around| Frame::new(&around, |_| 0).icon)
    }

    /// Pins, apps or what was opened changed.
    fn home_changed(&mut self) {
        let home = self.home();
        if let Some(panel) = &mut self.panel {
            panel.set_home(home);
            self.search();
        } else if let Some(around) = self.around {
            self.prepare(around);
        }
    }

    fn search(&mut self) {
        let Some(panel) = &mut self.panel else { return };
        let found = self.index.search(panel.text(), &self.usage, usage::now(), MOST_RESULTS);
        panel.set_results(found.into_iter().map(Item::from).collect());
        self.draw_all(true);
    }

    fn draw_all(&mut self, at_once: bool) {
        let (Some(panel), Some(view)) = (&self.panel, &mut self.view) else { return };
        let drawn = view
            .draw_text(panel.field())
            .and_then(|()| view.draw_list(panel, &mut self.icons))
            .and_then(|missing| view.show_choice(panel, at_once).map(|()| missing));
        match drawn {
            Ok(missing) => self.want(|_| missing),
            Err(error) => log::error!("could not draw the Start menu: {error}"),
        }
    }

    /// Something was chosen or scrolled, or the cursor moved.
    fn draw_choice(&mut self) {
        let (Some(panel), Some(view)) = (&self.panel, &mut self.view) else { return };
        let drawn = view.draw_text(panel.field()).and_then(|()| view.show_choice(panel, false));
        if let Err(error) = drawn {
            log::error!("could not draw the Start menu: {error}");
        }
    }

    fn blink_from_now(&mut self) {
        self.caret = true;
        if let Some(view) = &self.view {
            view.show_caret(true);
        }
        // The setting of Windows. The biggest number means never.
        let time = unsafe { GetCaretBlinkTime() };
        if time != 0 && time != u32::MAX {
            unsafe { SetTimer(Some(self.window), BLINK_TIMER, time, None) };
        }
    }

    fn blink(&mut self) {
        self.caret = !self.caret;
        if let Some(view) = &self.view {
            view.show_caret(self.caret);
        }
    }

    fn take_found(&mut self) {
        let found = std::mem::take(&mut *DONE.lock().unwrap_or_else(|error| error.into_inner()));
        let Some(studio) = studio::existing() else { return };
        self.icons.check(&studio);
        let mut apps = false;
        for found in found {
            match found {
                Found::Apps(index) => {
                    self.index = *index;
                    apps = true;
                }
                Found::Icon(key, picture) => self.icons.add(&studio, key, picture.as_ref()),
            }
        }
        if let Some(view) = &mut self.view {
            let _ = view.show_icons(&self.icons, false);
        }
        if apps {
            self.home_changed();
        }
    }

    /// Returns what the app has to save.
    fn pin(&self, id: &str) -> Vec<String> {
        let mut pins = self.settings.pinned.clone();
        if pins.iter().any(|pin| pin == id) {
            pins.retain(|pin| pin != id);
        } else {
            pins.push(id.to_owned());
        }
        pins
    }

    fn remember(&mut self, id: &str) {
        let now = usage::now();
        self.usage.opened(id, now);
        if let Some(paths) = &self.paths
            && let Err(error) = self.usage.save(&paths.opened(), now)
        {
            log::error!("could not remember what was opened: {error}");
        }
    }

    fn hit(&self, (x, y): (i32, i32)) -> Hit {
        self.panel.as_ref().map_or(Hit::Outside, |panel| panel.hit(x, y))
    }

    fn is_power(&self, (x, y): (i32, i32)) -> bool {
        self.view.as_ref().is_some_and(|view| view.power().contains(x, y))
    }

    fn click_text(&mut self, x: i32, select: bool) -> Effect {
        let (Some(panel), Some(view)) = (&mut self.panel, &self.view) else { return Effect::Nothing };
        let at = view.letter_at(panel.field(), x);
        // Dragging reports the mouse far more often than it reaches another letter.
        if self.dragging && select && panel.field().cursor() == at {
            return Effect::Nothing;
        }
        panel.click_text(at, select)
    }

    fn press(&mut self, (x, y): (i32, i32)) -> Effect {
        if self.is_power((x, y)) || self.hit((x, y)) != Hit::Search {
            return Effect::Nothing;
        }
        let (Some(panel), Some(view)) = (&mut self.panel, &self.view) else { return Effect::Nothing };
        let at = view.letter_at(panel.field(), x);
        let twice = self
            .clicked
            .is_some_and(|(when, where_)| where_ == at && when.elapsed() < Duration::from_millis(450));
        self.clicked = (!twice).then(|| (Instant::now(), at));
        if twice {
            return panel.double_click_text(at);
        }
        let effect = self.click_text(x, held(VK_SHIFT));
        self.dragging = true;
        effect
    }

    fn mouse_moved(&mut self, place: (i32, i32), button: bool) -> Effect {
        if std::mem::replace(&mut self.mouse, place) == place {
            return Effect::Nothing;
        }
        self.dragging &= button;
        if self.dragging {
            return self.click_text(place.0, true);
        }
        self.light_power(self.is_power(place));
        self.panel.as_mut().map_or(Effect::Nothing, |panel| panel.mouse_move(place.0, place.1))
    }

    fn light_power(&mut self, on: bool) {
        if std::mem::replace(&mut self.on_power, on) != on
            && let Some(view) = &self.view
        {
            view.light_power(on);
        }
    }
}

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// Opens the menu, and the typing goes into it.
pub fn open(window: HWND) {
    let began = Instant::now();
    let before = unsafe { GetForegroundWindow() };
    if dock::open_menu() != Some(true) {
        return;
    }
    if !take_keyboard(window) {
        log::warn!("Windows did not give the Start menu the keyboard");
    }
    let took = began.elapsed();
    let mut mouse = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut mouse);
        let _ = ScreenToClient(window, &mut mouse);
    }
    with(|menu| {
        // Windows reports the mouse again although it lies still.
        menu.mouse = (mouse.x - menu.shift.get(), mouse.y);
        menu.before = if before == window { HWND::default() } else { before };
        if !std::mem::replace(&mut menu.timed, true) || took > SLOW {
            log::info!("Start menu opened in {:.1} ms", took.as_secs_f64() * 1000.0);
        }
    });
}

/// Windows only lets the program in front, or the one that had the last input, choose what gets the
/// keyboard. The Windows key goes to neither. A mouse that moves nowhere counts as input, which is
/// also how PowerToys opens its launcher. Clicks on the dock never need it.
fn take_keyboard(window: HWND) -> bool {
    unsafe {
        let _ = SetForegroundWindow(window);
        if GetForegroundWindow() != window {
            SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(window);
        }
        GetForegroundWindow() == window
    }
}

/// `give_back` is for when nobody clicked into another window.
pub fn close(window: HWND, give_back: bool) {
    if let Some(before) = dock::close_menu()
        && give_back
    {
        focus(window, before);
    }
}

fn focus(window: HWND, before: HWND) {
    unsafe {
        if GetForegroundWindow() == window && IsWindow(Some(before)).as_bool() {
            let _ = SetForegroundWindow(before);
        }
    }
}

pub fn toggle(window: HWND) {
    if with(|menu| menu.is_open()) == Some(true) { close(window, true) } else { open(window) }
}

fn with<R>(act: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    dock::with_menu(act)
}

fn launch(window: HWND, item: &Item, as_administrator: bool) {
    with(|menu| menu.remember(&item.id));
    run(window, item.target.clone(), None, as_administrator);
}

/// Opens something away from the thread that draws, because Windows can take its time.
fn run(window: HWND, target: String, arguments: Option<String>, as_administrator: bool) {
    let before = dock::close_menu().unwrap_or_default().0 as usize;
    let window = window.0 as isize;
    let opening = std::thread::Builder::new().name("open".into()).spawn(move || {
        let (file, arguments) = (HSTRING::from(target), HSTRING::from(arguments.unwrap_or_default()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            hwnd: HWND(window as _),
            lpVerb: if as_administrator { w!("runas") } else { w!("open") },
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if !arguments.is_empty() {
            info.lpParameters = PCWSTR(arguments.as_ptr());
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            // The new app may come to the front by itself.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if let Err(error) = ShellExecuteExW(&mut info) {
                log::warn!("could not open something from the Start menu: {error}");
            }
        }
        post(window, GIVE_BACK, before);
    });
    if let Err(error) = opening {
        log::error!("could not open anything: {error}");
    }
}

/// The program behind an app. Apps from the Microsoft Store have none that could be shown.
fn location(target: &str) -> Option<String> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(target), None).ok()?;
        let path = item.GetString(&PKEY_Link_TargetParsingPath).ok()?;
        let copy = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        copy.filter(|path| Path::new(path).exists())
    }
}

fn item_menu(window: HWND, index: usize, at: Option<POINT>) {
    let about = with(|menu| {
        let item = menu.panel.as_ref()?.items().get(index)?.clone();
        let pinned = menu.settings.pinned.contains(&item.id);
        Some((item, pinned, menu.settings.show_pinned))
    });
    let Some((item, pinned, show_pinned)) = about.flatten() else { return };
    #[derive(Clone, Copy)]
    enum Do {
        Open,
        Pin,
        Administrator,
        Location,
    }
    let program = location(&item.target);
    let mut choices = vec![Some(("Open", Do::Open))];
    if program.is_some() {
        choices.push(Some(("Open as administrator", Do::Administrator)));
        choices.push(Some(("Open file location", Do::Location)));
    }
    if show_pinned {
        choices.push(None);
        choices.push(Some((if pinned { "Unpin" } else { "Pin" }, Do::Pin)));
    }
    let names: Vec<_> = choices.iter().map(|choice| choice.map(|(name, _)| name.to_owned())).collect();
    let picked = dock::pick(window, &names, at).and_then(|index| choices[index]);
    match picked.map(|(_, what)| what) {
        Some(Do::Open) => launch(window, &item, false),
        Some(Do::Administrator) => launch(window, &item, true),
        Some(Do::Location) => {
            let select = format!("/select,\"{}\"", program.unwrap_or_default());
            run(window, "explorer.exe".into(), Some(select), false);
        }
        Some(Do::Pin) => {
            if let Some(pins) = with(|menu| menu.pin(&item.id)) {
                dock::save_menu_pins(pins);
            }
        }
        None => {}
    }
}

fn power_menu(window: HWND, at: Option<POINT>) {
    let names = ["Sleep", "Restart", "Shut down"].map(|name| Some(name.to_owned()));
    let names: Vec<_> = names.into_iter().chain([None, Some("Sign out".into())]).collect();
    let Some(picked) = dock::pick(window, &names, at) else { return };
    close(window, true);
    // The program of Windows also asks apps with unsaved work, because nothing here forces them.
    let arguments: &[&str] = match picked {
        0 => {
            // Only returns when the PC is awake again.
            std::thread::spawn(|| {
                if unsafe { SetSuspendState(0, 0, 0) } == 0 {
                    log::error!("could not go to sleep: {}", windows::core::Error::from_thread());
                }
            });
            return;
        }
        1 => &["/r", "/t", "0"],
        2 => &["/s", "/hybrid", "/t", "0"],
        _ => &["/l"],
    };
    const NO_CONSOLE: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let program = Path::new(&root).join("System32\\shutdown.exe");
    if let Err(error) = Command::new(program).args(arguments).creation_flags(NO_CONSOLE).spawn() {
        log::error!("could not shut down: {error}");
    }
}

fn act(window: HWND, effect: Effect) {
    match effect {
        Effect::Nothing => {}
        Effect::Redraw => {
            with(|menu| {
                menu.blink_from_now();
                menu.draw_choice();
            });
        }
        Effect::Search => {
            with(|menu| {
                menu.blink_from_now();
                menu.search();
            });
        }
        Effect::Open(item) => launch(window, &item, false),
        Effect::Close => close(window, true),
        Effect::Copy { text, cut } => {
            if let Err(error) = copy(window, &text) {
                log::warn!("could not copy: {error}");
            }
            act(window, if cut { Effect::Search } else { Effect::Nothing });
        }
        Effect::Paste => {
            if let Some(text) = copied(window)
                && let Some(effect) = on_panel(|panel| panel.paste(&text))
            {
                act(window, effect);
            }
        }
    }
}

fn on_panel<R>(act: impl FnOnce(&mut Panel) -> R) -> Option<R> {
    with(|menu| menu.panel.as_mut().map(act)).flatten()
}

/// Closes the clipboard again.
struct Clipboard;

impl Clipboard {
    fn open(window: HWND) -> Result<Self> {
        unsafe { OpenClipboard(Some(window)) }.map(|()| Self)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn copy(window: HWND, text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let _open = Clipboard::open(window)?;
    unsafe {
        EmptyClipboard()?;
        // Windows owns this memory once it is on the clipboard.
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&units[..]))?;
        let place = GlobalLock(memory).cast::<u16>();
        if place.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        place.copy_from_nonoverlapping(units.as_ptr(), units.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(UNICODE_TEXT, Some(HANDLE(memory.0)))?;
    }
    Ok(())
}

fn copied(window: HWND) -> Option<String> {
    let _open = Clipboard::open(window).ok()?;
    unsafe {
        let memory = HGLOBAL(GetClipboardData(UNICODE_TEXT).ok()?.0);
        let place = GlobalLock(memory).cast::<u16>();
        if place.is_null() {
            return None;
        }
        // Nobody searches for a book.
        let units = std::slice::from_raw_parts(place, (GlobalSize(memory) / 2).min(4_000));
        let text = String::from_utf16_lossy(units.split(|unit| *unit == 0).next().unwrap_or_default());
        let _ = GlobalUnlock(memory);
        Some(text)
    }
}

fn key_of(code: usize) -> Option<Key> {
    Some(match VIRTUAL_KEY(code as u16) {
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_TAB => Key::Tab,
        VK_A => Key::A,
        VK_C => Key::C,
        VK_V => Key::V,
        VK_X => Key::X,
        _ => return None,
    })
}

/// Everything the window of the dock hears goes through here first. `None` leaves it to the dock.
pub fn message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let done = Some(LRESULT(0));
    match message {
        FOUND => {
            with(Menu::take_found);
            // There may be more rows now.
            dock::menu_changed();
            return done;
        }
        WINDOWS_KEY => {
            toggle(window);
            return done;
        }
        GIVE_BACK => {
            if with(|menu| menu.is_open()) == Some(false) {
                focus(window, HWND(wparam.0 as _));
            }
            return done;
        }
        // Alt+F4 closes the menu, and never the dock.
        WM_CLOSE => {
            close(window, true);
            return done;
        }
        WM_MOUSELEAVE => {
            with(|menu| menu.light_power(false));
            return None;
        }
        _ => {}
    }
    let shift = with(|menu| menu.is_open().then(|| menu.shift.get())).flatten()?;
    let place = (i32::from(lparam.0 as i16) - shift, i32::from((lparam.0 >> 16) as i16));
    let hit = || with(|menu| menu.hit(place)).unwrap_or(Hit::Outside);
    match message {
        WM_KEYDOWN => {
            let held = Held { shift: held(VK_SHIFT), ctrl: held(VK_CONTROL), alt: held(VK_MENU) };
            let effect = key_of(wparam.0).and_then(|key| on_panel(|panel| panel.key(key, held)));
            act(window, effect?);
        }
        WM_CHAR => act(window, on_panel(|panel| panel.type_unit(wparam.0 as u16))?),
        WM_TIMER if wparam.0 == BLINK_TIMER => {
            with(Menu::blink);
        }
        WM_ACTIVATE if wparam.0 as u32 & 0xFFFF == WA_INACTIVE => {
            close(window, false);
            return None;
        }
        WM_MOUSEWHEEL => {
            let turned = i32::from((wparam.0 >> 16) as i16);
            let row = with(|menu| menu.panel.as_ref().map_or(0, |panel| panel.frame().row)).unwrap_or(0);
            let pixels = -turned * row * 2 / WHEEL_DELTA as i32;
            act(window, on_panel(|panel| panel.wheel(pixels))?);
        }
        WM_MOUSEMOVE => {
            // The left button.
            let button = wparam.0 & 1 != 0;
            if let Some(effect) = with(|menu| menu.mouse_moved(place, button)) {
                act(window, effect);
            }
            return None;
        }
        WM_SETCURSOR => {
            let mut mouse = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut mouse);
                let _ = ScreenToClient(window, &mut mouse);
            }
            let place = (mouse.x - shift, mouse.y);
            if with(|menu| menu.hit(place) == Hit::Search && !menu.is_power(place)) != Some(true) {
                return None;
            }
            unsafe { SetCursor(LoadCursorW(None, IDC_IBEAM).ok()) };
            return Some(LRESULT(1));
        }
        WM_LBUTTONDOWN => {
            // In case Windows did not let us have it before.
            let _ = unsafe { SetForegroundWindow(window) };
            if hit() == Hit::Dock {
                return None;
            }
            act(window, with(|menu| menu.press(place))?);
        }
        WM_LBUTTONUP => {
            if hit() == Hit::Dock {
                return None;
            }
            let dragged = with(|menu| std::mem::take(&mut menu.dragging)) == Some(true);
            if with(|menu| menu.is_power(place)) == Some(true) && !dragged {
                power_menu(window, None);
            } else if !dragged {
                act(window, on_panel(|panel| panel.click(place.0, place.1))?);
            }
        }
        WM_RBUTTONUP => match hit() {
            Hit::Dock => return None,
            Hit::Item(index) => item_menu(window, index, None),
            _ => {}
        },
        WM_MBUTTONUP if hit() != Hit::Dock => {}
        // From the keyboard, for what is chosen.
        WM_CONTEXTMENU => {
            let chosen = with(|menu| {
                let panel = menu.panel.as_ref()?;
                let index = panel.chosen()?;
                let rect = panel.item_rect(index);
                Some((index, rect.x + rect.width / 2 + menu.shift.get(), rect.y + rect.height / 2))
            });
            if let Some((index, x, y)) = chosen.flatten() {
                let mut place = POINT { x, y };
                let _ = unsafe { ClientToScreen(window, &mut place) };
                item_menu(window, index, Some(place));
            }
        }
        _ => return None,
    }
    done
}
