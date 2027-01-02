//! Loads every widget in the widgets folder, and checks that each look fits at every size.

use std::path::Path;

use cd_core::calendar::{self, Calendar, Date, Event, Wall, When};
use cd_core::widget::*;

fn widgets() -> Vec<Widget> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../widgets");
    let loaded = load_all(&folder);
    assert!(loaded.len() >= 10, "widgets are missing");
    loaded.into_iter().map(|widget| widget.unwrap_or_else(|error| panic!("{error}"))).collect()
}

fn widget(id: &str) -> Widget {
    widgets().into_iter().find(|widget| widget.id == id).unwrap()
}

fn at(hour: u8, minute: u8, second: u8) -> Value {
    let date = Date::new(2027, 9, 22).unwrap();
    Value::Time(Wall { date, hour, minute, second })
}

/// Long words and many items, so that anything that can go wrong does.
fn full() -> Value {
    let days = ["Today", "Thu", "Fri", "Sat", "Sun", "Mon", "Tue"].map(|name| {
        Value::map([
            ("name", name.into()),
            ("icon", "thunder".into()),
            ("high", 102.4.into()),
            ("low", (-10.6).into()),
            ("low_at", 0.2.into()),
            ("high_at", 0.9.into()),
        ])
    });
    let weather = Value::map([
        ("temp", 101.6.into()),
        ("high", 104.0.into()),
        ("low", (-12.0).into()),
        ("icon", "partly-cloudy-day".into()),
        ("condition", "Partly cloudy with thunderstorms".into()),
        ("place", "A town with quite a long name".into()),
        ("days", Value::List(days.into())),
    ]);
    let event = |day| Event {
        title: format!("A long name for something that happens {day}"),
        location: String::new(),
        when: When::Days { first: Date::new(2027, 9, day).unwrap(), last: Date::new(2027, 9, day).unwrap() },
    };
    let now = Wall { date: Date::new(2027, 9, 22).unwrap(), hour: 9, minute: 0, second: 0 }.seconds();
    let events = (1..=30).map(event).collect();
    let calendars = [Calendar { name: "One".into(), color: "#33aa77".into(), events }];
    let picture = |at: u8| {
        Value::map([
            ("image", Value::Image(format!("photo-{at}"))),
            ("caption", "By the lake in summer".into()),
        ])
    };
    let media = Value::map([
        ("title", "A song with a name that does not want to end".into()),
        ("artist", "Somebody and the others".into()),
        ("cover", Value::Image("cover".into())),
        ("progress", 0.4.into()),
        ("playing", true.into()),
    ]);
    let part = |name: &str, icon: &str| {
        Value::map([("name", name.into()), ("icon", icon.into()), ("use", 1.0.into()), ("temp", 95.0.into())])
    };
    let parts = vec![part("Processor", "processor"), part("Graphics", "graphics"), part("Memory", "memory")];
    let system = Value::map([
        ("cpu", part("Processor", "processor")),
        ("gpu", part("Graphics", "graphics")),
        ("memory", part("Memory", "memory")),
        ("parts", Value::List(parts)),
    ]);
    let device = |name: &str, kind: &str, level: f64| {
        Value::map([
            ("name", name.into()),
            ("kind", kind.into()),
            ("level", level.into()),
            ("charging", true.into()),
        ])
    };
    let devices =
        vec![device("Headphones with a long name", "headphones", 1.0), device("Mouse", "mouse", 0.03)];
    let task = |at: u8| {
        Value::map([
            ("id", format!("task-{at}").into()),
            ("title", "Something that still has to be done this week".into()),
            ("done", (at == 1).into()),
            ("due", "Tomorrow".into()),
        ])
    };
    Value::map([
        ("time", at(22, 58, 48)),
        ("weather", weather),
        ("calendar", calendar::values(&calendars, now, 6, &|_: i64| 0)),
        ("media", media),
        ("pictures", Value::map([("items", Value::List((0..7).map(picture).collect()))])),
        ("system", system),
        ("batteries", Value::map([("devices", Value::List(devices))])),
        ("tasks", Value::map([("items", Value::List((0..20).map(task).collect()))])),
        ("notes", Value::map([("text", "Milk\nBread\nA longer line that has to wrap somewhere".into())])),
        ("sound", Value::map([("levels", Value::List(vec![]))])),
    ])
}

/// What there is right after the start: a clock, and nothing else yet.
fn empty() -> Value {
    Value::map([("time", at(0, 0, 0))])
}

struct Setup {
    data: Value,
    settings: Value,
    theme: Theme,
}

impl Setup {
    fn new(widget: &Widget, data: Value) -> Self {
        Self { data, settings: widget.settings_value(&Default::default()), theme: Theme::default() }
    }

    fn env(&self) -> Env<'_> {
        Env { data: &self.data, settings: &self.settings, theme: &self.theme, hour24: false, seed: 7 }
    }
}

fn rect_of(draw: &Draw) -> Rect {
    match draw {
        Draw::Shadow { rect, .. }
        | Draw::Glass { rect, .. }
        | Draw::Fill { rect, .. }
        | Draw::Border { rect, .. }
        | Draw::Text { rect, .. }
        | Draw::Image { rect, .. }
        | Draw::Icon { rect, .. }
        | Draw::Meter { rect, .. } => *rect,
    }
}

fn check(name: &str, scene: &Scene) {
    for command in &scene.commands {
        let rect = rect_of(&command.draw);
        let bounds = command.transform.bounds(rect);
        let inside = bounds.x >= -0.6
            && bounds.y >= -0.6
            && bounds.right() <= scene.width + 0.6
            && bounds.bottom() <= scene.height + 0.6;
        assert!(inside, "{name}: {bounds:?} is outside {} x {}\n{command:?}", scene.width, scene.height);
        assert!(rect.width > 0.0 && rect.height > 0.0, "{name}: {command:?}");
        if let Draw::Text { text, font, lines, cut, .. } = &command.draw {
            let wrap = if *lines > 1 { rect.width + 0.1 } else { f32::INFINITY };
            let size = Estimate.measure(text, font, wrap);
            assert!(*cut || size.width <= rect.width + 0.2, "{name}: {text} is wider than its box");
            assert!(*cut || size.height <= rect.height + 0.2, "{name}: {text} is taller than its box");
        }
    }
}

fn words(scene: &Scene) -> Vec<&str> {
    let words = scene.commands.iter().filter_map(|command| match &command.draw {
        Draw::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    words.collect()
}

#[test]
fn every_look_fits_at_every_size() {
    for widget in widgets() {
        let (least, most) = (widget.minimum, widget.maximum);
        for look in &widget.looks {
            let mut sizes = vec![
                least,
                look.size,
                most,
                Size::new(least.width, most.height),
                Size::new(most.width, least.height),
            ];
            for step in 0..12 {
                let part = (step as f32 / 12.0).powi(2);
                let between = |from: f32, to: f32| from + (to - from) * part;
                sizes.push(Size::new(between(least.width, most.width), between(least.height, most.height)));
            }
            for data in [full(), empty()] {
                let setup = Setup::new(&widget, data);
                for size in &sizes {
                    for scale in [1.0, 1.25, 2.0] {
                        let scene = solve(&look.layout, *size, scale, &setup.env(), &Estimate);
                        check(&format!("{} {} at {size:?} x{scale}", widget.id, look.id), &scene);
                    }
                }
            }
        }
    }
}

#[test]
fn nothing_important_is_cut_or_missing_when_tiny() {
    for (id, look, wanted) in [
        ("clock", "large", "10:58"),
        ("weather", "simple", "102\u{b0}"),
        ("weather", "days", "102\u{b0}"),
        ("weather", "picture", "102\u{b0}"),
        ("calendar", "month", "22"),
    ] {
        let widget = widget(id);
        let setup = Setup::new(&widget, full());
        let scene = solve(&widget.look(look).layout, widget.minimum, 1.0, &setup.env(), &Estimate);
        let found = scene
            .commands
            .iter()
            .any(|command| matches!(&command.draw, Draw::Text { text, cut: false, .. } if text == wanted));
        assert!(found, "{id} {look}: {:?}", words(&scene));
    }
    for widget in widgets() {
        let setup = Setup::new(&widget, full());
        for look in &widget.looks {
            let scene = solve(&look.layout, widget.minimum, 1.0, &setup.env(), &Estimate);
            let useful = |draw: &Draw| !matches!(draw, Draw::Glass { .. } | Draw::Shadow { .. });
            assert!(
                scene.commands.iter().any(|command| useful(&command.draw)),
                "{} {} is empty",
                widget.id,
                look.id
            );
        }
    }
}

#[test]
fn a_larger_widget_shows_more() {
    let count = |id: &str, look: &str, width: f32, height: f32| {
        let widget = widget(id);
        let setup = Setup::new(&widget, full());
        words(&solve(&widget.look(look).layout, Size::new(width, height), 1.0, &setup.env(), &Estimate)).len()
    };
    assert_eq!(count("weather", "days", 60.0, 50.0), 1);
    assert!(count("weather", "days", 340.0, 190.0) > 12);
    assert!(count("weather", "days", 600.0, 300.0) > count("weather", "days", 340.0, 190.0));
    assert!(count("calendar", "upcoming", 300.0, 500.0) > count("calendar", "upcoming", 300.0, 200.0));
    assert_eq!(count("calendar", "month", 280.0, 280.0), 1 + 7 + 42);
}

#[test]
fn a_clock_wakes_only_when_it_must() {
    let clock = widget("clock");
    let setup = Setup::new(&clock, full());
    for look in &clock.looks {
        let scene = solve(&look.layout, look.size, 1.0, &setup.env(), &Estimate);
        assert_eq!(scene.wake(), Wake::Minute);
        let now = |minute, second| Setup::new(&clock, Value::map([("time", at(9, minute, second))]));
        let (start, later, next) = (now(5, 1), now(5, 59), now(6, 0));
        assert!(!scene.changed(&start.env(), &later.env()));
        assert!(scene.changed(&later.env(), &next.env()));
    }
    let weather = widget("weather");
    let setup = Setup::new(&weather, full());
    let scene = solve(&weather.looks[0].layout, weather.looks[0].size, 1.0, &setup.env(), &Estimate);
    assert_eq!(scene.wake(), Wake::Never);
    let calendar = widget("calendar");
    let setup = Setup::new(&calendar, full());
    let scene = solve(&calendar.looks[1].layout, calendar.looks[1].size, 1.0, &setup.env(), &Estimate);
    assert_eq!(scene.wake(), Wake::Day);
}

#[test]
fn the_photo_pile_is_loose_but_always_the_same() {
    let pictures = widget("pictures");
    let setup = Setup::new(&pictures, full());
    let look = pictures.look("pile");
    let scene = solve(&look.layout, look.size, 1.0, &setup.env(), &Estimate);
    assert_eq!(scene, solve(&look.layout, look.size, 1.0, &setup.env(), &Estimate));
    let photos: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match &command.draw {
            Draw::Image { image: Picture::Shared(name), .. } => Some((name.as_str(), command.transform.0[1])),
            _ => None,
        })
        .collect();
    // The first one is drawn last, on top, and no two lie the same way.
    assert_eq!(
        photos.iter().map(|photo| photo.0).collect::<Vec<_>>(),
        ["photo-3", "photo-2", "photo-1", "photo-0"]
    );
    for (at, photo) in photos.iter().enumerate() {
        assert!(photo.1.abs() > 0.02);
        assert!(photos[..at].iter().all(|other| (other.1 - photo.1).abs() > 0.001));
    }
    let other = solve(&look.layout, look.size, 1.0, &Env { seed: 8, ..setup.env() }, &Estimate);
    assert_ne!(scene, other);
}

#[test]
fn clicks_reach_the_right_item() {
    let to_do = widget("to-do");
    let setup = Setup::new(&to_do, full());
    let scene = solve(&to_do.looks[0].layout, to_do.looks[0].size, 2.0, &setup.env(), &Estimate);
    let second = scene.hits[1].rect.center();
    let hit = scene.hit(second.0, second.1).unwrap();
    assert_eq!((hit.action, hit.target.as_str()), (Action::Tick, "task-1"));
    assert!(scene.hit(1.0, 1.0).is_none());

    let notes = widget("notes");
    let setup = Setup::new(&notes, empty());
    let scene = solve(&notes.looks[0].layout, notes.looks[0].size, 1.0, &setup.env(), &Estimate);
    assert_eq!(scene.hit(110.0, 110.0).unwrap().action, Action::Edit);
    assert_eq!(words(&scene), ["Click to write"]);
}

#[test]
fn missing_readings_leave_no_trace() {
    let stats = widget("pc-stats");
    let gpu = Value::map([("name", Value::from("Graphics")), ("use", 0.25.into())]);
    let only_gpu = Value::map([("gpu", gpu.clone()), ("parts", Value::List(vec![gpu]))]);
    let setup = Setup::new(&stats, Value::map([("system", only_gpu)]));
    let look = stats.look("numbers");
    let scene = solve(&look.layout, look.size, 1.0, &setup.env(), &Estimate);
    assert_eq!(words(&scene), ["25%", "Graphics"]);
}

#[test]
fn a_meter_moves_without_a_new_layout() {
    let visualizer = widget("visualizer");
    let setup = Setup::new(&visualizer, full());
    let scene = solve(&visualizer.looks[0].layout, visualizer.looks[0].size, 1.0, &setup.env(), &Estimate);
    assert!(scene.has_meter());
    let quiet = Setup::new(&visualizer, empty());
    assert!(!scene.changed(&setup.env(), &quiet.env()));
}

#[test]
fn colours_follow_the_tint() {
    let clock = widget("clock");
    let mut setup = Setup::new(&clock, full());
    let glass = Rgba::new(240, 220, 230);
    setup.theme = Theme::new(Tint { glass, strength: 0.3, accent: Rgba::new(90, 20, 60), text: None });
    let look = clock.look("dial");
    let scene = solve(&look.layout, look.size, 1.0, &setup.env(), &Estimate);
    let tinted = |command: &Command| matches!(command.draw, Draw::Glass { tint, .. } if tint == glass.with_strength(0.3));
    assert!(scene.commands.iter().any(tinted));
}

/// Damaged files must give an error or a strange picture, but never stop the app.
#[test]
fn damaged_files_never_panic() {
    let root = std::env::temp_dir().join(format!("cd-damaged-{}", std::process::id()));
    let mut dice = 1u64;
    let mut roll = |below: usize| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (dice >> 33) as usize % below
    };
    for widget in widgets() {
        let folder = root.join(&widget.id);
        std::fs::create_dir_all(&folder).unwrap();
        let files: Vec<_> =
            std::fs::read_dir(&widget.folder).unwrap().map(|entry| entry.unwrap().path()).collect();
        for path in &files {
            std::fs::copy(path, folder.join(path.file_name().unwrap())).unwrap();
        }
        for round in 0..60 {
            let path = &files[round % files.len()];
            let mut bytes = std::fs::read(path).unwrap();
            for _ in 0..=roll(3) {
                let at = roll(bytes.len());
                match roll(3) {
                    0 => bytes[at] = b"0123456789-%.{}[]\"=:|,"[roll(22)],
                    1 => drop(bytes.drain(at..(at + 1 + roll(12)).min(bytes.len()))),
                    _ => bytes.insert(at, b"9%-{}\"\xff"[roll(7)]),
                }
            }
            let copy = folder.join(path.file_name().unwrap());
            std::fs::write(&copy, bytes).unwrap();
            if let Ok(loaded) = load(&folder) {
                for data in [full(), empty()] {
                    let setup = Setup::new(&loaded, data);
                    for look in &loaded.looks {
                        solve(&look.layout, look.size, 1.0, &setup.env(), &Estimate);
                    }
                }
            }
            std::fs::copy(path, copy).unwrap();
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_guide_names_every_icon_colour_and_kind_of_data() {
    let guide =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/widgets.md")).unwrap();
    let names = ICONS.into_iter().chain(NEEDS).chain(Token::ALL.map(Token::name));
    for name in names {
        assert!(guide.contains(&format!("`{name}`")), "{name} is missing in docs/widgets.md");
    }
}
