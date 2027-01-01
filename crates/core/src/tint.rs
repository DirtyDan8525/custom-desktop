//! The color of the glass: picked from the wallpaper, or chosen by hand.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Used when there is no wallpaper picture to look at.
pub const NEUTRAL: Color = Color { r: 22, g: 22, b: 28 };

/// The glass is kept dark so the white dots and text on it can always be read. This is the
/// brightest that any part of an automatic color may get.
const BRIGHTEST: f32 = 74.0;

/// Reads `#rrggbb`. Anything else, such as `auto`, gives `None`.
pub fn parse(text: &str) -> Option<Color> {
    let digits = text.trim().strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii())?;
    let part = |at| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some(Color { r: part(0)?, g: part(2)?, b: part(4)? })
}

/// The average color of a picture, given as BGRA pixels, made dark enough to sit behind icons.
///
/// Colorful pixels count for more, because a plain average of a photo is nearly always gray.
pub fn from_picture(pixels: &[u8]) -> Color {
    let (mut sum, mut total) = ([0f32; 3], 0f32);
    for pixel in pixels.as_chunks::<4>().0 {
        let [b, g, r, a] = pixel.map(f32::from);
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let weight = (0.15 + (high - low) / 255.0) * a / 255.0;
        for (slot, value) in sum.iter_mut().zip([r, g, b]) {
            // Averaging squares matches how bright colors look when they blend.
            *slot += value * value * weight;
        }
        total += weight;
    }
    if total <= 0.0 {
        return NEUTRAL;
    }
    let [r, g, b] = sum.map(|value| (value / total).sqrt());
    let shrink = (BRIGHTEST / r.max(g).max(b).max(1.0)).min(1.0);
    let finish = |value: f32| (value * shrink).round() as u8;
    Color { r: finish(r), g: finish(g), b: finish(b) }
}

/// How see-through the glass is, from 0 (clear) to 100 (almost solid).
pub fn alpha(strength: u32) -> u8 {
    (strength.min(100) as f32 * 2.3).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(colors: &[(Color, usize)]) -> Vec<u8> {
        colors.iter().flat_map(|(c, count)| [c.b, c.g, c.r, 255].repeat(*count)).collect()
    }

    #[test]
    fn reads_colors_and_ignores_the_rest() {
        assert_eq!(parse("#1e90FF"), Some(Color { r: 30, g: 144, b: 255 }));
        for bad in ["auto", "#12345", "1e90ff", "#gg0000", "#ééé", ""] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_blue_wallpaper_gives_dark_blue_glass() {
        let blue = from_picture(&picture(&[(Color { r: 30, g: 110, b: 240 }, 50)]));
        assert!(blue.b > blue.g && blue.g > blue.r, "{blue:?}");
        assert!(blue.b <= 74);
    }

    #[test]
    fn a_little_color_beats_a_lot_of_gray() {
        let gray = Color { r: 128, g: 128, b: 128 };
        let tint = from_picture(&picture(&[(gray, 70), (Color { r: 230, g: 60, b: 20 }, 30)]));
        assert!(tint.r > tint.b + 15, "{tint:?}");
    }

    #[test]
    fn white_black_and_empty_pictures_are_safe() {
        let white = from_picture(&picture(&[(Color { r: 255, g: 255, b: 255 }, 4)]));
        assert_eq!(white, Color { r: 74, g: 74, b: 74 });
        assert_eq!(from_picture(&picture(&[(Color { r: 0, g: 0, b: 0 }, 4)])), Color { r: 0, g: 0, b: 0 });
        assert_eq!(from_picture(&[]), NEUTRAL);
    }

    #[test]
    fn strength_runs_from_clear_to_nearly_solid() {
        assert_eq!((alpha(0), alpha(100), alpha(900)), (0, 230, 230));
    }
}
