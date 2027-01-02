use std::cell::RefCell;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering};

use cd_core::notch_style::Item;
use cd_core::{exit, logfile, paths::Paths, settings::Settings};
use cd_win::{WINDOW_CLASS, autostart, instance::Instance, watch};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::POWERBROADCAST_SETTING;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW, KillTimer,
    MSG, PBT_POWERSETTINGCHANGE, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SPI_SETDESKWALLPAPER, SW_SHOWNORMAL, SetTimer, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_LBUTTONUP, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::tray::{self, Choice};
use crate::{apps, dock, fullscreen, glass, notch, personal, report, sample, studio, widgets};

/// Sent by the watcher thread when something in the settings folder changed.
const SETTINGS_CHANGED: u32 = WM_APP + 2;

/// Something that decides about the glass changed. Windows often says so several times.
const LOOK_TIMER: usize = 2;
const LOOK_DELAY: u32 = 300;
/// Windows needs a moment after bigger changes, and can leave the glass black until it is set up
/// once more.
const SETTLE_TIMER: usize = 3;
const SETTLE_DELAY: u32 = 1_500;
const REPORT_TIMER: usize = 4;
const REPORT_DELAY: u32 = 60_000;

struct State {
    paths: Paths,
    settings: Settings,
    /// The last problem reported, so one mistake is not logged over and over.
    problem: Option<String>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Windows broadcasts this when Explorer starts again after a crash.
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Any thread may ask for this. `None` while starting.
pub fn main_window() -> Option<HWND> {
    let window = MAIN_WINDOW.load(Ordering::Relaxed);
    (window != 0).then_some(HWND(window as _))
}

fn start_timer(timer: usize, delay: u32) {
    unsafe { SetTimer(main_window(), timer, delay, None) };
}

pub fn start_guard() -> i32 {
    let started = std::env::current_exe()
        .map(|exe| exe.with_file_name("custom-desktop-guard.exe"))
        .and_then(|guard| Command::new(guard).spawn());
    if started.is_ok() { exit::QUIT } else { 1 }
}

pub fn quit_running() -> i32 {
    let sent = unsafe {
        FindWindowW(WINDOW_CLASS, PCWSTR::null())
            .and_then(|window| PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)))
    };
    if sent.is_ok() { 0 } else { 1 }
}

pub fn run() -> i32 {
    let Some(_only_one) = Instance::claim(w!("Local\\CustomDesktop.App")) else {
        return exit::ALREADY_RUNNING;
    };
    let Some(paths) = Paths::from_env() else { return 1 };
    let _ = paths.create();
    let _ = logfile::start(&paths.log("desktop"));
    log::info!("desktop {} started", env!("CARGO_PKG_VERSION"));

    match message_loop(paths) {
        Ok(()) => {
            log::info!("closed");
            exit::QUIT
        }
        Err(error) => {
            log::error!("could not start: {error}");
            1
        }
    }
}

fn message_loop(paths: Paths) -> windows::core::Result<()> {
    let (settings, problem) = match Settings::load(&paths.settings()) {
        Ok(settings) => (settings, None),
        Err(error) => {
            log::error!("the settings file has a mistake, using defaults: {error}");
            (Settings::default(), Some(error))
        }
    };
    let settings = import_pins(settings, problem.is_some(), &paths);
    let folder = paths.root().to_owned();
    STATE.set(Some(State { paths, settings: settings.clone(), problem }));

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));

        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        // A real but never shown window. Message-only windows do not get TaskbarCreated.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WINDOW_CLASS,
            w!("Custom Desktop"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )?;
        MAIN_WINDOW.store(window.0 as isize, Ordering::Relaxed);
        tray::add(window);
        glass::watch(window);
        fullscreen::start();
        apply(&settings);
        report::start_up();
        start_timer(SETTLE_TIMER, SETTLE_DELAY);
        start_timer(REPORT_TIMER, REPORT_DELAY);

        // A window handle is only a number, and PostMessage is safe from any thread.
        let target = window.0 as isize;
        watch::folder(&folder, move || {
            let _ = PostMessageW(Some(HWND(target as _)), SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
        })?;

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            // Makes letters out of keys, for the box to type in.
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        fullscreen::stop();
        widgets::close();
        notch::close();
        dock::close();
    }
    Ok(())
}

/// The first time, start with the same pinned apps as the Windows taskbar. Skipped while the
/// settings file has a mistake in it, so that we never write over it.
fn import_pins(mut settings: Settings, broken: bool, paths: &Paths) -> Settings {
    if settings.dock.pins_imported || broken {
        return settings;
    }
    settings.dock.pins_imported = true;
    if settings.dock.pinned.is_empty() {
        settings.dock.pinned = apps::windows_taskbar_pins();
    }
    if let Err(error) = settings.save(&paths.settings()) {
        log::error!("could not save the imported pins: {error}");
    }
    settings
}

fn save_pins(pins: Vec<String>) {
    change_settings(|settings| settings.dock.pinned = pins);
}

/// Changes the settings file, and then everything that follows from it. Nothing of a widget, the
/// dock or the notch may be borrowed during this.
pub fn change_settings(change: impl FnOnce(&mut Settings)) {
    let saved = STATE.with_borrow(|state| {
        let state = state.as_ref()?;
        // Start from the file, not from memory, in case it was just edited by hand.
        let mut settings = Settings::load(&state.paths.settings()).ok()?;
        change(&mut settings);
        settings.save(&state.paths.settings()).ok()
    });
    if saved.is_none() {
        log::error!("could not save the settings");
    }
    reload_settings();
}

fn apply(settings: &Settings) {
    studio::set_font(&settings.look.font);
    glass::set_look(&settings.look);
    glass::decide();
    match (settings.dock.enabled, dock::is_open()) {
        (true, true) => dock::apply(&settings.dock),
        (false, true) => dock::close(),
        (true, false) => {
            let opened = unsafe { GetModuleHandleW(None) }
                .and_then(|module| dock::open(module.into(), &settings.dock, save_pins));
            if let Err(error) = opened {
                log::error!("could not open the dock: {error}");
            }
        }
        (false, false) => {}
    }
    match (settings.notch.enabled, notch::is_open()) {
        (true, true) => notch::apply(&settings.notch),
        (false, true) => notch::close(),
        (true, false) => {
            let opened = unsafe { GetModuleHandleW(None) }
                .and_then(|module| notch::open(module.into(), &settings.notch));
            if let Err(error) = opened {
                log::error!("could not open the notch: {error}");
            }
        }
        (false, false) => {}
    }
    if let Some(paths) = STATE.with_borrow(|state| state.as_ref().map(|state| state.paths.clone())) {
        let weather = settings.notch.enabled && settings.notch.resting.contains(Item::Weather);
        personal::apply(&paths, weather && !sample::is_on());
        widgets::apply(&settings.widgets, &paths);
    }
    // Development builds never register themselves to start with Windows.
    if cfg!(debug_assertions) {
        return;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Err(error) = autostart::set(settings.start_with_windows, &exe)
    {
        log::error!("could not change start with Windows: {error}");
    }
}

fn reload_settings() {
    let changed = STATE.with_borrow_mut(|state| {
        let state = state.as_mut()?;
        match Settings::load(&state.paths.settings()) {
            Ok(settings) => {
                state.problem = None;
                // The folder also holds our logs, so most wake-ups are not about settings.
                (settings != state.settings).then(|| {
                    state.settings = settings.clone();
                    settings
                })
            }
            Err(error) => {
                if state.problem.as_ref() != Some(&error) {
                    log::error!("the settings file has a mistake, keeping the old settings: {error}");
                    state.problem = Some(error);
                }
                None
            }
        }
    });
    if let Some(settings) = changed {
        log::info!("settings changed");
        apply(&settings);
    }
}

fn redraw_all() {
    dock::redraw();
    notch::redraw();
    widgets::redraw();
}

fn timer(timer: usize) {
    let _ = unsafe { KillTimer(main_window(), timer) };
    match timer {
        fullscreen::TIMER => {
            if fullscreen::check() {
                dock::fullscreen_changed();
                notch::fullscreen_changed();
            }
        }
        LOOK_TIMER => {
            let blur_changed = glass::decide();
            if glass::read_wallpaper() || blur_changed {
                redraw_all();
            }
        }
        SETTLE_TIMER => {
            glass::decide();
            glass::read_wallpaper();
            dock::set_up_glass_again();
            notch::set_up_glass_again();
            widgets::set_up_glass_again();
            redraw_all();
            fullscreen::check_soon();
            report::screens();
        }
        REPORT_TIMER => report::usage(),
        _ => {}
    }
}

/// Our own dock reserving space is also a "setting change", so only these count.
fn is_about_looks(wparam: WPARAM, lparam: LPARAM) -> bool {
    if wparam.0 as u32 == SPI_SETDESKWALLPAPER.0 {
        return true;
    }
    wparam.0 == 0
        && lparam.0 != 0
        && unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.is_ok_and(|name| name == "ImmersiveColorSet")
}

fn open(path: &Path) {
    let file = HSTRING::from(path);
    let opened =
        unsafe { ShellExecuteW(None, w!("open"), &file, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // Nothing is set up for this kind of file.
    if opened.0 as isize <= 32 && Command::new("notepad.exe").arg(path).spawn().is_err() {
        log::error!("could not open {}", path.file_name().unwrap_or_default().display());
    }
}

/// The settings app if it is there, and otherwise the file itself.
pub fn open_settings() {
    let app = std::env::current_exe().map(|exe| exe.with_file_name("custom-desktop-settings.exe"));
    if app.is_ok_and(|app| Command::new(app).spawn().is_ok()) {
        return log::info!("settings opened");
    }
    if let Some(file) = STATE.with_borrow(|state| state.as_ref().map(|state| state.paths.settings())) {
        log::info!("settings file opened");
        open(&file);
    }
}

/// The settings of Windows start with `ms-settings:`.
pub fn open_windows(page: &str) {
    let page = HSTRING::from(page);
    let none = PCWSTR::null();
    let opened = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(page.as_ptr()), none, none, SW_SHOWNORMAL) };
    match opened.0 as isize {
        33.. => log::info!("Windows settings opened"),
        code => log::error!("could not open the Windows settings: {code}"),
    }
}

/// Opens a web page of ours in the browser.
pub fn open_page(link: &'static str) {
    open(Path::new(link));
}

/// The same menu as the icon next to the clock, where the mouse is.
pub fn show_menu() {
    let _ = unsafe { PostMessageW(main_window(), tray::CLICKED, WPARAM(0), LPARAM(WM_RBUTTONUP as isize)) };
}

fn choose(window: HWND, choice: Choice) {
    let Some(paths) = STATE.with_borrow(|state| state.as_ref().map(|state| state.paths.clone())) else {
        return;
    };
    match choice {
        Choice::Settings => open_settings(),
        Choice::Logs => open(paths.root()),
        Choice::RefreshGlass => {
            log::info!("glass refreshed by hand");
            glass::decide();
            dock::rebuild();
            notch::rebuild();
            widgets::set_up_glass_again();
        }
        Choice::Weather(choice) => personal::choose(choice),
        Choice::AddWidget(index) => widgets::add(index),
        Choice::Quit => {
            let _ = unsafe { DestroyWindow(window) };
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        tray::CLICKED if matches!(lparam.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU) => {
            let paths = STATE.with_borrow(|state| state.as_ref().map(|state| state.paths.clone()));
            let names = paths.map(|paths| widgets::names(&paths)).unwrap_or_default();
            if let Some(choice) = tray::menu(window, &names) {
                choose(window, choice);
            }
        }
        SETTINGS_CHANGED => reload_settings(),
        personal::WEATHER => personal::weather_arrived(),
        personal::WOKE => personal::woke(),
        personal::FOUND => personal::places_found(),
        WM_TIMER => timer(wparam.0),
        WM_DISPLAYCHANGE => {
            dock::screens_changed();
            notch::redraw();
            fullscreen::check_soon();
            start_timer(SETTLE_TIMER, SETTLE_DELAY);
        }
        WM_SETTINGCHANGE if is_about_looks(wparam, lparam) => {
            start_timer(LOOK_TIMER, LOOK_DELAY);
            start_timer(SETTLE_TIMER, SETTLE_DELAY);
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_POWERSETTINGCHANGE && lparam.0 != 0 {
                glass::power_changed(unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) });
            }
            start_timer(LOOK_TIMER, LOOK_DELAY);
            start_timer(SETTLE_TIMER, SETTLE_DELAY);
            // Anything else would refuse the change.
            return LRESULT(1);
        }
        studio::GRAPHICS_LOST => {
            log::warn!("the graphics driver restarted, drawing again");
            studio::revive();
            glass::decide();
            redraw_all();
            start_timer(SETTLE_TIMER, SETTLE_DELAY);
        }
        WM_DESTROY => {
            tray::remove(window);
            unsafe { PostQuitMessage(0) };
        }
        _ if Some(&message) == TASKBAR_CREATED.get() => {
            tray::add(window);
            dock::explorer_restarted();
            start_timer(SETTLE_TIMER, SETTLE_DELAY);
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
