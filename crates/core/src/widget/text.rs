//! Makes text fit its box.

use super::geometry::Size;

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    pub size: f32,
    /// 400 is normal, 700 is bold.
    pub weight: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextSize {
    pub width: f32,
    pub height: f32,
    pub lines: usize,
}

/// Measures text. The Windows side answers this with DirectWrite.
pub trait Measure {
    /// The room `text` needs when lines are at most `width` wide. `width` is infinite for text
    /// that must stay on one line.
    fn measure(&self, text: &str, font: &Font, width: f32) -> TextSize;
}

/// A rough guess without any fonts, for tests.
pub struct Estimate;

impl Measure for Estimate {
    fn measure(&self, text: &str, font: &Font, width: f32) -> TextSize {
        let letter = |letter: char| match letter {
            'i' | 'l' | 'j' | 't' | 'I' | '.' | ',' | ':' | ' ' | '\'' => 0.32,
            'm' | 'w' | 'M' | 'W' => 0.9,
            _ => 0.58,
        };
        let wide = |word: &str| word.chars().map(letter).sum::<f32>() * font.size;
        let (mut lines, mut longest) = (0, 0f32);
        for paragraph in text.split('\n') {
            let mut line = 0f32;
            lines += 1;
            for word in paragraph.split_inclusive(' ') {
                if line > 0.0 && line + wide(word.trim_end()) > width {
                    longest = longest.max(line);
                    lines += 1;
                    line = 0.0;
                }
                line += wide(word);
            }
            longest = longest.max(line);
        }
        TextSize { width: longest, height: lines as f32 * font.size * 1.33, lines }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fitted {
    pub font_size: f32,
    pub width: f32,
    pub height: f32,
    pub lines: usize,
    /// It does not fit even at the smallest size, so it is cut off with dots.
    pub cut: bool,
}

/// Finds the largest size, up to the size of `font`, that fits the room. Gives nothing when there
/// is no room for even one line.
pub fn fit(
    measure: &dyn Measure,
    text: &str,
    font: &Font,
    smallest: f32,
    most_lines: usize,
    room: Size,
) -> Option<Fitted> {
    let wrap = if most_lines > 1 { room.width } else { f32::INFINITY };
    let at = |size: f32| measure.measure(text, &Font { size, ..font.clone() }, wrap);
    let fits = |found: &TextSize| {
        found.lines <= most_lines && found.width <= room.width + 0.01 && found.height <= room.height + 0.01
    };
    let whole = |size: f32, found: TextSize| {
        let TextSize { width, height, lines } = found;
        Some(Fitted { font_size: size, width, height, lines, cut: false })
    };
    let largest = font.size;
    let smallest = smallest.min(largest);
    let found = at(largest);
    if fits(&found) {
        return whole(largest, found);
    }
    let least = at(smallest);
    if !fits(&least) {
        let line = least.height / least.lines.max(1) as f32;
        let lines = ((room.height + 0.01) / line).floor().min(most_lines.min(least.lines) as f32) as usize;
        if lines == 0 || room.width < smallest {
            return None;
        }
        let (width, height) = (least.width.min(room.width), line * lines as f32);
        return Some(Fitted { font_size: smallest, width, height, lines, cut: true });
    }
    // On one line, width and height grow evenly with the size, so one guess is nearly always enough.
    let guess = largest * (room.width / found.width).min(room.height / found.height) * 0.995;
    if most_lines == 1 && guess > smallest {
        let found = at(guess);
        if fits(&found) {
            return whole(guess, found);
        }
    }
    let (mut low, mut high, mut best) = (smallest, largest, least);
    for _ in 0..8 {
        let middle = (low + high) / 2.0;
        let found = at(middle);
        if fits(&found) {
            (low, best) = (middle, found);
        } else {
            high = middle;
        }
    }
    whole(low, best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn try_fit(text: &str, size: f32, lines: usize, width: f32, height: f32) -> Option<Fitted> {
        let font = Font { family: String::new(), size, weight: 400 };
        fit(&Estimate, text, &font, 9.0, lines, Size::new(width, height))
    }

    #[test]
    fn text_shrinks_only_when_needed() {
        assert_eq!(try_fit("12:45", 40.0, 1, 500.0, 100.0).unwrap().font_size, 40.0);
        let small = try_fit("12:45", 400.0, 1, 200.0, 100.0).unwrap();
        assert!(!small.cut && small.width <= 200.0 && small.height <= 100.0);
        assert!(small.height > 95.0);
    }

    #[test]
    fn long_text_is_cut() {
        let found = try_fit("a very long title that goes on", 20.0, 1, 60.0, 30.0).unwrap();
        assert!(found.cut && found.width <= 60.0);
        let found = try_fit("a very long title that goes on and on", 20.0, 3, 50.0, 30.0).unwrap();
        assert!(found.cut && found.lines == 2 && found.height <= 30.0);
    }

    #[test]
    fn no_room_means_no_text() {
        assert_eq!(try_fit("a", 20.0, 1, 50.0, 5.0), None);
        assert_eq!(try_fit("a long word", 20.0, 1, 4.0, 50.0), None);
    }
}
