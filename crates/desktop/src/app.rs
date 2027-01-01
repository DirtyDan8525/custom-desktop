use std::cell::RefCell;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use cd_core::{exit, logfile, paths::Paths, settings::Settings};
use cd_win::{WINDOW_CLASS, autostart, instance::Instance, watch};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SW_SHOWNORMAL, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::tray::{self, Choice};
use crate::{apps, dock};

/// Sent by the watcher thread when something in the settings folder changed.
const SETTINGS_CHANGED: u32 = WM_APP + 2;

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
        tray::add(window);
        apply(&settings);

        // A window handle is only a number, and PostMessage is safe from any thread.
        let target = window.0 as isize;
        watch::folder(&folder, move || {
            let _ = PostMessageW(Some(HWND(target as _)), SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
        })?;

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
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
    let saved = STATE.with_borrow(|state| {
        let state = state.as_ref()?;
        // Start from the file, not from memory, in case it was just edited by hand.
        let mut settings = Settings::load(&state.paths.settings()).ok()?;
        settings.dock.pinned = pins;
        settings.save(&state.paths.settings()).ok()
    });
    if saved.is_none() {
        log::error!("could not save the pinned apps");
    }
    reload_settings();
}

fn apply(settings: &Settings) {
    match (settings.dock.enabled, dock::is_open()) {
        (true, true) => dock::apply(&settings.dock, &settings.look),
        (false, true) => dock::close(),
        (true, false) => {
            let opened = unsafe { GetModuleHandleW(None) }
                .and_then(|module| dock::open(module.into(), &settings.dock, &settings.look, save_pins));
            if let Err(error) = opened {
                log::error!("could not open the dock: {error}");
            }
        }
        (false, false) => {}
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

fn open(path: &Path) {
    let path = HSTRING::from(path);
    unsafe { ShellExecuteW(None, w!("open"), &path, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
}

fn choose(window: HWND, choice: Choice) {
    let Some(paths) = STATE.with_borrow(|state| state.as_ref().map(|state| state.paths.clone())) else {
        return;
    };
    match choice {
        Choice::Settings => open(&paths.settings()),
        Choice::Logs => open(paths.root()),
        Choice::Quit => {
            let _ = unsafe { DestroyWindow(window) };
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        tray::CLICKED if matches!(lparam.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU) => {
            if let Some(choice) = tray::menu(window) {
                choose(window, choice);
            }
        }
        SETTINGS_CHANGED => reload_settings(),
        WM_DESTROY => {
            tray::remove(window);
            unsafe { PostQuitMessage(0) };
        }
        _ if Some(&message) == TASKBAR_CREATED.get() => {
            tray::add(window);
            dock::explorer_restarted();
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
