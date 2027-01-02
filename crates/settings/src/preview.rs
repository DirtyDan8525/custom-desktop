//! What the small desktop in the window is painted with. The app draws the real thing with
//! Windows, so this follows the same rules with plain pictures.

use std::path::Path;

use cd_core::settings::{GlassMode, Look};
use cd_core::tint::{self, Color};
use image::imageops::{self, FilterType};
use image::{ImageReader, RgbaImage};

/// Enough for a sharp picture on a 200% screen.
const SIZE: (u32, u32) = (1280, 860);

/// The same numbers as in the app's `glass.rs` and `notch_view.rs`.
const COVER_WITHOUT_BLUR: f32 = 0.35;
pub const NOTCH_DARKER: f32 = 0.35;

pub struct Wallpaper {
    pub sharp: RgbaImage,
    pub blurred: RgbaImage,
    pub color: Color,
}

impl Wallpaper {
    pub fn load(path: &Path) -> Option<Self> {
        // The name of Windows' own copy has no ending, so look at the contents.
        let picture = ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
        let sharp = picture.resize_to_fill(SIZE.0, SIZE.1, FilterType::Triangle).into_rgba8();
        let mut small = picture.thumbnail(48, 48).into_rgba8();
        small.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        let color = tint::from_picture(small.as_raw());
        Some(Self { blurred: blur(&sharp), sharp, color })
    }

    /// For a background that is not a picture.
    pub fn plain() -> Self {
        let sharp = RgbaImage::from_fn(SIZE.0, SIZE.1, |x, y| {
            let down = (x + 2 * y) as f32 / (SIZE.0 + 2 * SIZE.1) as f32;
            let mix = |from: f32, to: f32| (from + (to - from) * down) as u8;
            image::Rgba([mix(112.0, 52.0), mix(128.0, 58.0), mix(150.0, 76.0), 255])
        });
        Self { blurred: blur(&sharp), sharp, color: tint::NEUTRAL }
    }
}

/// Small first, because a strong blur of a large picture is slow and nobody can tell.
fn blur(picture: &RgbaImage) -> RgbaImage {
    let small = imageops::resize(picture, SIZE.0 / 8, SIZE.1 / 8, FilterType::Triangle);
    imageops::fast_blur(&small, 4.5)
}

pub fn blurs(look: &Look) -> bool {
    look.glass != GlassMode::Simple
}

pub fn color(look: &Look, wallpaper: Color) -> Color {
    tint::parse(&look.glass_color).unwrap_or(wallpaper)
}

/// The layer on top of what is behind the glass: red, green, blue and how much it covers.
pub fn glass(look: &Look, wallpaper: Color, darker: f32) -> [u8; 4] {
    let color = color(look, wallpaper);
    let cover = |alpha: f32, more: f32| alpha + (1.0 - alpha) * more;
    let own = f32::from(tint::alpha(look.glass_strength)) / 255.0;
    let own = if blurs(look) { own } else { cover(own, COVER_WITHOUT_BLUR) };
    let all = cover(own, darker * (look.glass_strength as f32 / 45.0).min(1.0));
    let part = |value: u8| (f32::from(value) * own / all.max(0.001)).round() as u8;
    [part(color.r), part(color.g), part(color.b), (all * 255.0).round() as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_glass_is_clear_and_the_notch_is_darker() {
        let look = |strength| Look { glass_strength: strength, ..Default::default() };
        assert_eq!(glass(&look(0), tint::NEUTRAL, 0.0)[3], 0);
        let (dock, notch) =
            (glass(&look(45), tint::NEUTRAL, 0.0), glass(&look(45), tint::NEUTRAL, NOTCH_DARKER));
        assert!(notch[3] > dock[3] && notch[0] < dock[0]);
    }

    #[test]
    fn a_wallpaper_without_an_ending_can_be_read() {
        let path = std::env::temp_dir().join(format!("cd-wallpaper-{}", std::process::id()));
        let blue = RgbaImage::from_pixel(64, 36, image::Rgba([30, 110, 240, 255]));
        blue.save_with_format(&path, image::ImageFormat::Png).unwrap();
        let wallpaper = Wallpaper::load(&path).unwrap();
        assert!(wallpaper.color.b > wallpaper.color.g && wallpaper.color.g > wallpaper.color.r);
        assert!(Wallpaper::load(Path::new("nothing here")).is_none());
    }
}
