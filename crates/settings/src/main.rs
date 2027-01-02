//! The settings window. It only edits the settings file. The app notices that and follows at once.
//!
//! `custom-desktop-settings.exe`        opens the window, or brings it forward
//! `custom-desktop-settings.exe notch`  opens it on that page
#![windows_subsystem = "windows"]

mod platform;
mod preview;
mod rows;
mod store;
mod view;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use cd_core::{logfile, paths::Paths, tint};
use rows::{COLORS, NOTCH_ITEMS, PAGES, offered};
use slint::{ComponentHandle, Timer, TimerMode};
use store::Store;
use view::View;

slint::include_modules!();

/// Fast enough to follow the hand, without writing the file for every pixel.
const SAVE_DELAY: Duration = Duration::from_millis(35);
const LOOK_AGAIN: Duration = Duration::from_millis(400);

struct State {
    store: Store,
    view: View,
    /// Numbers that are being dragged and not saved yet.
    waiting: BTreeMap<String, i64>,
    save: Timer,
}

type Shared = Rc<RefCell<State>>;

fn main() {
    let Some(_only_one) = platform::only_one() else { return };
    let Some(paths) = Paths::from_env() else { return };
    let _ = paths.create();
    let _ = logfile::start(&paths.log("settings"));
    if let Err(error) = run(&paths) {
        log::error!("could not open the window: {error}");
    }
}

fn run(paths: &Paths) -> Result<(), slint::PlatformError> {
    let window = SettingsWindow::new()?;
    window.global::<Theme>().set_font(platform::font().into());
    #[cfg(not(windows))]
    if std::env::var_os("DARK").is_some() {
        window.global::<Palette>().set_color_scheme(slint::language::ColorScheme::Dark);
    }
    let wanted = std::env::args().nth(1);
    let page = PAGES.iter().position(|page| Some(page.id) == wanted.as_deref());
    window.set_page(page.unwrap_or(0) as i32);

    let state = Rc::new(RefCell::new(State {
        store: Store::open(paths.settings()),
        view: View::new(&window),
        waiting: BTreeMap::new(),
        save: Timer::default(),
    }));
    connect(&window, &state);
    show(&window, &state);
    load_slowly(&window, &state);

    // Only possible with a graphics card: otherwise the window has no see-through parts.
    let weak = window.as_weak();
    let ready = window.window().set_rendering_notifier(move |moment, _| {
        if let (slint::RenderingState::RenderingSetup, Some(window)) = (moment, weak.upgrade()) {
            window.global::<Theme>().set_mica(platform::mica(window.window()));
        }
    });
    if let Err(error) = ready {
        log::info!("plain window background: {error}");
    }

    let look_again = Timer::default();
    let (weak, shared) = (window.as_weak(), state.clone());
    look_again.start(TimerMode::Repeated, LOOK_AGAIN, move || {
        let Some(window) = weak.upgrade() else { return };
        window.set_app_closed(!platform::app_is_running());
        let news = shared.borrow_mut().store.refresh();
        if news {
            show(&window, &shared);
        }
    });
    window.set_app_closed(!platform::app_is_running());
    window.run()?;
    save(&state);
    Ok(())
}

/// Brings everything in the window up to date.
fn show(window: &SettingsWindow, state: &Shared) {
    let state = &mut *state.borrow_mut();
    state.view.show(window, &state.store);
}

/// Writes what is waiting.
fn save(state: &Shared) {
    let state = &mut *state.borrow_mut();
    for (key, number) in std::mem::take(&mut state.waiting) {
        state.store.set(&key, number.into(), true);
    }
}

/// Looking for fonts and blurring the wallpaper takes a moment, so the window does not wait for it.
fn load_slowly(window: &SettingsWindow, state: &Shared) {
    thread_local! {
        static STATE: RefCell<Option<Shared>> = const { RefCell::new(None) };
    }
    STATE.set(Some(state.clone()));
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = platform::wallpaper().and_then(|path| preview::Wallpaper::load(&path));
        let wallpaper = found.unwrap_or_else(preview::Wallpaper::plain);
        let fonts = platform::fonts();
        let monitors = platform::monitors();
        let _ = weak.upgrade_in_event_loop(move |window| {
            window.set_sharp(view::picture(&wallpaper.sharp));
            window.set_blurred(view::picture(&wallpaper.blurred));
            if let Some(state) = STATE.take() {
                state.borrow_mut().view.wallpaper = wallpaper.color;
                state.borrow_mut().view.monitors = monitors;
                state.borrow().view.set_fonts(fonts);
                show(&window, &state);
            }
        });
    });
}

fn hex(color: tint::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn connect(window: &SettingsWindow, state: &Shared) {
    let actions = window.global::<Actions>();
    // Everything that changes something saves what is still waiting first, and then shows the result.
    let act = {
        let (weak, state) = (window.as_weak(), state.clone());
        move |change: &dyn Fn(&mut State)| {
            save(&state);
            change(&mut state.borrow_mut());
            if let Some(window) = weak.upgrade() {
                show(&window, &state);
            }
        }
    };

    let on = act.clone();
    actions.on_toggle(move |key, value| {
        on(&|state| {
            state.store.separate();
            state.store.set(&key, value.into(), false);
        });
    });

    let (on, shared, weak) = (act.clone(), state.clone(), window.as_weak());
    actions.on_number(move |key, number, more| {
        if !more {
            return on(&|state| {
                state.store.set(&key, i64::from(number).into(), false);
            });
        }
        let mut state = shared.borrow_mut();
        state.waiting.insert(key.into(), number.into());
        if !state.save.running() {
            let (shared, weak) = (shared.clone(), weak.clone());
            state.save.start(TimerMode::SingleShot, SAVE_DELAY, move || {
                save(&shared);
                if let Some(window) = weak.upgrade() {
                    show(&window, &shared);
                }
            });
        }
    });

    let on = act.clone();
    actions.on_choose(move |key, index| {
        let row = PAGES.iter().flat_map(|page| page.rows()).find(|row| key == row.key);
        on(&|state| {
            let value = match row.map(|row| &row.kind) {
                Some(rows::Kind::Choice(choices)) => Some(choices[index as usize].0.to_string()),
                Some(rows::Kind::Font) => state.view.font(index as usize),
                _ => None,
            };
            if let Some(value) = value {
                state.store.separate();
                state.store.set(&key, value.into(), false);
            }
        });
    });

    let set_items = |state: &mut State, key: &str, names: Vec<&str>| {
        state.store.separate();
        state.store.set_items(key, &names, &offered(key).iter().map(|(name, _)| *name).collect::<Vec<_>>());
    };
    let move_monitor = |state: &mut State, key: &str, index: i32, place: i32| {
        let (index, place) = (index as usize, place.max(0) as usize);
        if let Some(names) = state.view.move_monitor(state.store.settings(), key, index, place) {
            state.store.separate();
            state.store.set(key, names.into_iter().collect(), false);
        }
    };
    let is_monitors = |key: &str| key.starts_with("monitors.");
    let on = act.clone();
    actions.on_chip(move |key, index| {
        on(&|state| {
            if is_monitors(&key) {
                return move_monitor(state, &key, index, 0);
            }
            let name = NOTCH_ITEMS[index as usize].0;
            let mut names = view::items(state.store.settings(), &key);
            match names.iter().position(|known| *known == name) {
                Some(place) => drop(names.remove(place)),
                None => names.push(name),
            }
            set_items(state, &key, names);
        });
    });
    let on = act.clone();
    actions.on_move_chip(move |key, index, place| {
        on(&|state| {
            if is_monitors(&key) {
                return move_monitor(state, &key, index, place);
            }
            let name = NOTCH_ITEMS[index as usize].0;
            let before = view::items(state.store.settings(), &key);
            let mut names = before.clone();
            names.retain(|known| *known != name);
            names.insert((place.max(0) as usize).min(names.len()), name);
            if names != before {
                set_items(state, &key, names);
            }
        });
    });

    let on = act.clone();
    actions.on_swatch(move |key, index| {
        on(&|state| {
            let now = preview::color(&state.store.settings().look, state.view.wallpaper);
            let color = match index {
                -1 => "auto".into(),
                // Starts with the color that is already there, so nothing jumps.
                -2 => hex(now),
                index => COLORS[index as usize].0.to_string(),
            };
            state.store.separate();
            state.store.set(&key, color.into(), false);
        });
    });
    let on = act.clone();
    actions.on_type_color(move |key, text| {
        let Some(color) = tint::parse(&text) else { return false };
        on(&|state| {
            state.store.set(&key, hex(color).into(), false);
        });
        true
    });

    let on = act.clone();
    actions.on_undo(move || on(&|state| _ = state.store.undo()));
    let on = act.clone();
    actions.on_redo(move || on(&|state| _ = state.store.redo()));
    let on = act;
    actions.on_reset(move |page| {
        on(&|state| {
            let keys: Vec<&str> = PAGES[page as usize].rows().map(|row| row.key).collect();
            state.store.reset(&keys);
        });
    });

    let shared = state.clone();
    actions.on_open_file(move || platform::open_in_editor(shared.borrow().store.path()));
    actions.on_start_app(platform::start_app);
}
