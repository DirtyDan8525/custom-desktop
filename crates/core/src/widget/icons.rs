//! The app's own icons, as shapes in a square of 24 by 24. Nothing here draws.
//!
//! A path is a list of letters with numbers: `M x y` move, `L x y` line, `C x y x y x y` curve,
//! `Z` close, `O x y r` a circle, and `R x y width height radius` a rounded box.

/// How large the square is that the shapes are in.
pub const ICON_SIZE: f32 = 24.0;

/// What a part of an icon is painted with. Only the weather has more than one colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// The colour that the layout asks for.
    Main,
    Sun,
    Water,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub steps: Vec<Step>,
    pub ink: Ink,
    /// How thick the line is. `None` is a filled shape.
    pub line: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move([f32; 2]),
    Line([f32; 2]),
    Curve([f32; 6]),
    Close,
}

const CLOUD: &str = "M7 19 C4.2 19 2 16.9 2 14.3 C2 11.9 3.8 9.9 6.2 9.6 C7.1 6.9 9.6 5 12.5 5 \
    C16 5 18.9 7.6 19.3 11 C21 11.4 22.3 12.9 22.3 14.8 C22.3 17.1 20.4 19 18.1 19 Z";
const MOON: &str = "M20.5 14.4 C19.3 15 18 15.3 16.6 15.3 C12 15.3 8.3 11.6 8.3 7 C8.3 5.6 8.6 4.3 9.2 3.1 \
    C5.6 4.3 3 7.7 3 11.7 C3 16.8 7.1 21 12.2 21 C16.1 21 19.4 18.2 20.5 14.4 Z";
const RAYS: &str = "M12 1.8 L12 3.8 M12 20.2 L12 22.2 M1.8 12 L3.8 12 M20.2 12 L22.2 12 \
    M4.8 4.8 L6.2 6.2 M17.8 17.8 L19.2 19.2 M4.8 19.2 L6.2 17.8 M17.8 6.2 L19.2 4.8";
const SKIP: &str = "M3 6.8 C3 5.6 4.3 5 5.2 5.6 L12 10.4 L12 6.8 C12 5.6 13.3 5 14.2 5.6 L21.3 10.9 \
    C22.1 11.4 22.1 12.6 21.3 13.1 L14.2 18.4 C13.3 19 12 18.4 12 17.2 L12 13.6 L5.2 18.4 C4.3 19 3 18.4 3 17.2 Z";

fn numbers<const N: usize>(words: &mut std::str::SplitWhitespace, first: &str) -> Option<[f32; N]> {
    let mut all = [0.0; N];
    for (at, number) in all.iter_mut().enumerate() {
        *number = if at == 0 && !first.is_empty() { first } else { words.next()? }.parse().ok()?;
    }
    Some(all)
}

/// `None` when the path has a mistake in it.
fn read(path: &str) -> Option<Vec<Step>> {
    let mut words = path.split_whitespace();
    let mut steps = vec![];
    while let Some(word) = words.next() {
        let (letter, first) = word.split_at(1);
        let words = &mut words;
        match letter {
            "M" => steps.push(Step::Move(numbers(words, first)?)),
            "L" => steps.push(Step::Line(numbers(words, first)?)),
            "C" => steps.push(Step::Curve(numbers(words, first)?)),
            "Z" => steps.push(Step::Close),
            "O" => {
                let [x, y, r] = numbers(words, first)?;
                steps.extend(rounded(x - r, y - r, r * 2.0, r * 2.0, r));
            }
            "R" => {
                let [x, y, width, height, r] = numbers(words, first)?;
                steps.extend(rounded(x, y, width, height, r));
            }
            _ => return None,
        }
    }
    Some(steps)
}

fn rounded(x: f32, y: f32, width: f32, height: f32, r: f32) -> [Step; 10] {
    // How far along the handles of a curve are that looks like a quarter of a circle.
    let k = r * (1.0 - 0.552_28);
    let (right, bottom) = (x + width, y + height);
    [
        Step::Move([x + r, y]),
        Step::Line([right - r, y]),
        Step::Curve([right - k, y, right, y + k, right, y + r]),
        Step::Line([right, bottom - r]),
        Step::Curve([right, bottom - k, right - k, bottom, right - r, bottom]),
        Step::Line([x + r, bottom]),
        Step::Curve([x + k, bottom, x, bottom - k, x, bottom - r]),
        Step::Line([x, y + r]),
        Step::Curve([x, y + k, x + k, y, x + r, y]),
        Step::Close,
    ]
}

impl Step {
    fn each(self, point: impl Fn(f32, f32) -> [f32; 2]) -> Self {
        match self {
            Self::Move([x, y]) => Self::Move(point(x, y)),
            Self::Line([x, y]) => Self::Line(point(x, y)),
            Self::Curve([a, b, c, d, e, f]) => {
                let ([a, b], [c, d], [e, f]) = (point(a, b), point(c, d), point(e, f));
                Self::Curve([a, b, c, d, e, f])
            }
            Self::Close => Self::Close,
        }
    }
}

#[derive(Default)]
struct Icon(Vec<Shape>);

impl Icon {
    fn add(mut self, ink: Ink, line: Option<f32>, path: &str) -> Self {
        self.0.push(Shape { steps: read(path).unwrap_or_default(), ink, line });
        self
    }

    fn line(self, path: &str) -> Self {
        self.add(Ink::Main, Some(1.7), path)
    }

    fn fill(self, path: &str) -> Self {
        self.add(Ink::Main, None, path)
    }

    /// Moves and resizes the last shape.
    fn at(mut self, x: f32, y: f32, scale: f32) -> Self {
        if let Some(shape) = self.0.last_mut() {
            shape.steps.iter_mut().for_each(|step| *step = step.each(|a, b| [a * scale + x, b * scale + y]));
        }
        self
    }

    fn mirrored(mut self) -> Self {
        for shape in &mut self.0 {
            shape.steps.iter_mut().for_each(|step| *step = step.each(|x, y| [ICON_SIZE - x, y]));
        }
        self
    }

    fn sun(self, path: &str) -> Self {
        self.add(Ink::Sun, None, path)
    }

    /// A cloud with room below it.
    fn cloud(self) -> Self {
        self.fill(CLOUD).at(0.8, -2.6, 0.93)
    }

    fn water(self, thick: f32, path: &str) -> Self {
        self.add(Ink::Water, Some(thick), path)
    }

    /// A low sun with an arrow above it.
    fn low_sun(self, arrow: &str) -> Self {
        self.sun("M6.2 18 C6.2 14.8 8.8 12.2 12 12.2 C15.2 12.2 17.8 14.8 17.8 18 Z")
            .line("M2.5 20.8 L21.5 20.8")
            .add(
                Ink::Sun,
                Some(1.7),
                "M2.6 17.4 L3.6 17.4 M20.4 17.4 L21.4 17.4 M5 11 L5.8 11.8 M19 11 L18.2 11.8",
            )
            .line(arrow)
    }
}

/// The shapes of an icon, from back to front. An unknown name gives nothing.
pub fn icon(name: &str) -> Vec<Shape> {
    let new = Icon::default();
    let icon = match name {
        "clear-day" => new.sun("O12 12 5.2").add(Ink::Sun, Some(2.0), RAYS),
        "clear-night" => new.sun(MOON),
        "partly-cloudy-day" => new.sun("O16 8.2 5").fill(CLOUD).at(0.0, 4.2, 0.88),
        "partly-cloudy-night" => new.sun(MOON).at(9.6, 0.2, 0.6).fill(CLOUD).at(0.0, 4.2, 0.88),
        "cloudy" => new.fill(CLOUD),
        "fog" => new.cloud().line("M5 18.4 L19 18.4 M7.5 21.6 L16.5 21.6"),
        "drizzle" => new.cloud().water(1.7, "M8.2 18.2 L7.6 19.8 M12.4 18.2 L11.8 19.8 M16.6 18.2 L16 19.8"),
        "rain" => new.cloud().water(1.9, "M8.4 17.8 L7 21.6 M12.7 17.8 L11.3 21.6 M17 17.8 L15.6 21.6"),
        "sleet" => new.cloud().water(1.9, "M8.4 17.8 L7 21.6 M17 17.8 L15.6 21.6").fill("O12 20 1.3"),
        "snow" => new.cloud().fill("O7.6 18.7 1.25 O12.2 21.2 1.25 O16.8 18.7 1.25"),
        "thunder" => {
            new.cloud().sun("M13.6 13 L8.6 18.6 L11.6 18.6 L10.4 23 L15.8 17 L12.7 17 L14.6 13 Z")
        }
        "wind" => new.line(
            "M2.5 9 L13.6 9 C15.3 9 16.6 7.8 16.6 6.2 C16.6 4.7 15.5 3.7 14.1 3.7 C13 3.7 12.1 4.3 11.8 5.3 \
             M2.5 13 L18.6 13 C20.3 13 21.5 14.2 21.5 15.7 C21.5 17.2 20.4 18.2 19 18.2 C17.9 18.2 17 17.6 16.7 16.6 \
             M2.5 17 L10.8 17 C12.2 17 13.2 18 13.2 19.2 C13.2 20.4 12.3 21.2 11.2 21.2 C10.3 21.2 9.6 20.8 9.3 20",
        ),
        "sunrise" => new.low_sun("M12 9 L12 3.2 M9.6 5.6 L12 3.2 L14.4 5.6"),
        "sunset" => new.low_sun("M12 3.2 L12 9 M9.6 6.6 L12 9 L14.4 6.6"),
        "drop" => new.add(
            Ink::Water,
            None,
            "M12 2.8 C12 2.8 5.5 9.9 5.5 14.5 C5.5 18.1 8.4 21 12 21 C15.6 21 18.5 18.1 18.5 14.5 C18.5 9.9 12 2.8 12 2.8 Z",
        ),
        "calendar" => new.line("R3.5 5 17 15.5 3.5 M3.5 10 L20.5 10 M8 3 L8 6.5 M16 3 L16 6.5"),
        "clock" => new.line("O12 12 9 M12 6.8 L12 12 L15.4 14"),
        "music" => new.fill("O6.6 17.8 2.8 O17 15.6 2.8").line("M8.6 17.8 L8.6 6.4 L19 4.2 L19 15.6 M8.6 9.4 L19 7.2"),
        "picture" => new
            .line("R3 4.5 18 15 3.5 M3.6 17.2 L8.8 12.4 L12.4 15.8 L15.8 12.6 L20.4 16.8")
            .fill("O8.4 8.9 1.6"),
        "note" => new.line("R4 4 16 16 3.8 M8 9.4 L16 9.4 M8 13.6 L13 13.6"),
        "check" => new.add(Ink::Main, Some(3.0), "M5 12.6 L10 17.6 L19 7.2"),
        "play" => new.fill(
            "M7 5.2 C7 3.9 8.4 3.2 9.5 3.9 L19.8 10.6 C20.8 11.3 20.8 12.7 19.8 13.4 L9.5 20.1 C8.4 20.8 7 20.1 7 18.8 Z",
        ),
        "pause" => new.fill("R5.8 4 4.4 16 1.6 R13.8 4 4.4 16 1.6"),
        "next" => new.fill(SKIP),
        "previous" => new.fill(SKIP).mirrored(),
        "processor" => new
            .line(
                "R6 6 12 12 2.8 M9.5 2.8 L9.5 6 M14.5 2.8 L14.5 6 M9.5 18 L9.5 21.2 M14.5 18 L14.5 21.2 \
                 M2.8 9.5 L6 9.5 M2.8 14.5 L6 14.5 M18 9.5 L21.2 9.5 M18 14.5 L21.2 14.5",
            )
            .fill("R9.6 9.6 4.8 4.8 1.2"),
        "graphics" => new.line("R2.5 6 19 11.5 2.8 O8.2 11.75 2.6 O15.8 11.75 2.6 M6 17.5 L6 20.2 M10.5 17.5 L10.5 20.2"),
        "memory" => new.line(
            "R2.5 7 19 9 2.2 M7 10 L7 13 M12 10 L12 13 M17 10 L17 13 M6 16 L6 18.6 M10 16 L10 18.6 M14 16 L14 18.6 M18 16 L18 18.6",
        ),
        "temperature" => new
            .line(
                "M14.5 13.7 L14.5 5.4 C14.5 4 13.4 2.9 12 2.9 C10.6 2.9 9.5 4 9.5 5.4 L9.5 13.7 C8.2 14.5 7.4 15.9 7.4 17.4 \
                 C7.4 19.7 9.5 21.5 12 21.5 C14.5 21.5 16.6 19.7 16.6 17.4 C16.6 15.9 15.8 14.5 14.5 13.7 Z M12 16 L12 9",
            )
            .fill("O12 17.4 2"),
        "battery" => new.line("R2 7 17.5 10 3 M22 10.6 L22 13.4").fill("R4.4 9.4 9.4 5.2 1.2"),
        "charging" => new.fill("M13.8 2.2 L5.4 13.5 L11.2 13.5 L10.2 21.8 L18.6 10.3 L12.7 10.3 Z"),
        "headphones" => new
            .line("M4 16 L4 12.4 C4 7.9 7.6 4.3 12 4.3 C16.4 4.3 20 7.9 20 12.4 L20 16")
            .fill("R3.1 13.6 4.6 7.2 2.1 R16.3 13.6 4.6 7.2 2.1"),
        "mouse" => new.line("R6.4 2.8 11.2 18.4 5.6 M12 6.8 L12 10"),
        "keyboard" => new
            .line("R2 5.8 20 12.6 3.2 M8.4 14.8 L15.6 14.8")
            .fill("O6.4 10 1 O10.1 10 1 O13.9 10 1 O17.6 10 1"),
        "controller" => new
            .line(
                "M7.5 6.8 L16.5 6.8 C19.5 6.8 21.5 9.8 22 14.4 C22.3 17 21.2 18.5 19.6 18.5 C17.5 18.5 16.9 15.4 14.8 15.4 \
                 L9.2 15.4 C7.1 15.4 6.5 18.5 4.4 18.5 C2.8 18.5 1.7 17 2 14.4 C2.5 9.8 4.5 6.8 7.5 6.8 Z \
                 M8 9.4 L8 12.6 M6.4 11 L9.6 11",
            )
            .fill("O15.2 10 1 O17.2 12.1 1"),
        "phone" => new.line("R7 2.6 10 18.8 2.9 M11 18.3 L13 18.3"),
        "laptop" => new.line("R4.6 4.8 14.8 10.8 2.2 M2.2 19 L21.8 19"),
        _ => new,
    };
    icon.0
}

#[cfg(test)]
mod tests {
    use super::super::layout::ICONS;
    use super::*;

    #[test]
    fn every_icon_has_shapes_inside_its_square() {
        for name in ICONS {
            let shapes = icon(name);
            assert!(!shapes.is_empty(), "{name} is missing");
            for Shape { steps, line, .. } in shapes {
                assert!(matches!(steps.first(), Some(Step::Move(_))), "{name} has a mistake in a path");
                let edge = line.unwrap_or(0.0) / 2.0;
                let fits = |at: &f32| (edge..=ICON_SIZE - edge).contains(at);
                for step in steps {
                    let inside = match step {
                        Step::Move(at) | Step::Line(at) => at.iter().all(fits),
                        Step::Curve(at) => at.iter().all(fits),
                        Step::Close => true,
                    };
                    assert!(inside, "{name} sticks out at {step:?}");
                }
            }
        }
        assert!(icon("something-else").is_empty());
    }

    #[test]
    fn mistakes_in_a_path_are_found() {
        for path in ["M1", "M1 2 X3 4", "L1 b"] {
            assert!(read(path).is_none(), "{path}");
        }
    }
}
