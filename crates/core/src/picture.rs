//! Repairing and resizing icons. Pictures are BGRA pixels, top row first.

/// Windows hands out icons both with the color already multiplied by the transparency and with
/// the plain color, without saying which. We always draw the first kind; the second kind drawn
/// that way gets bright, jagged edges.
///
/// Multiplied color can never be stronger than the transparency, so one pixel where it is proves
/// that the picture has plain colors. Without such a pixel it is either multiplied already or so
/// dark at the edges that both look the same, so then nothing is done.
pub fn multiply_alpha(pixels: &mut [u8]) {
    let pixels = pixels.as_chunks_mut::<4>().0;
    // Very old icons have no transparency at all and would come out invisible.
    if pixels.iter().all(|pixel| pixel[3] == 0) {
        return pixels.iter_mut().for_each(|pixel| pixel[3] = 255);
    }
    // Rounding can put a multiplied color one step over.
    let plain = pixels.iter().any(|[b, g, r, a]| *b.max(g).max(r) > a.saturating_add(2));
    if !plain {
        return;
    }
    for [b, g, r, a] in pixels {
        for color in [b, g, r] {
            *color = ((u16::from(*color) * u16::from(*a) + 127) / 255) as u8;
        }
    }
}

/// How much of a square picture is used, from 0 to 1. Windows puts an icon that only exists in a
/// small size in the corner or the middle of a big empty picture.
pub fn filled(pixels: &[u8], size: usize) -> f32 {
    let (mut left, mut top, mut right, mut bottom) = (size, size, 0, 0);
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 8 {
            let (x, y) = (index % size, index / size);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    right.saturating_sub(left).max(bottom.saturating_sub(top)) as f32 / size.max(1) as f32
}

/// For every new pixel: the first old pixel that counts, and how much it and the next ones count.
fn weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    /// Catmull-Rom: sharp, with hardly any glow around hard edges.
    fn curve(x: f32) -> f32 {
        match x.abs() {
            x if x < 1.0 => 1.5 * x * x * x - 2.5 * x * x + 1.0,
            x if x < 2.0 => -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0,
            _ => 0.0,
        }
    }
    let step = from as f32 / to as f32;
    // When shrinking, every old pixel has to count, or thin lines flicker in and out.
    let wide = step.max(1.0);
    (0..to)
        .map(|index| {
            let middle = (index as f32 + 0.5) * step - 0.5;
            let first = (middle - 2.0 * wide).ceil().max(0.0) as usize;
            let last = ((middle + 2.0 * wide).floor() as usize).min(from - 1);
            let mut parts: Vec<f32> = (first..=last).map(|old| curve((old as f32 - middle) / wide)).collect();
            let sum: f32 = parts.iter().sum();
            parts.iter_mut().for_each(|part| *part /= sum);
            (first, parts)
        })
        .collect()
}

/// Makes a picture with multiplied colors another size, using every pixel of the old one.
pub fn resize(pixels: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    if from == to || from.0 * from.1 * to.0 * to.1 == 0 {
        return pixels.to_vec();
    }
    let old = pixels.as_chunks::<4>().0;
    let mut narrow = vec![[0f32; 4]; to.0 * from.1];
    for (x, (first, parts)) in weights(from.0, to.0).iter().enumerate() {
        for y in 0..from.1 {
            let new = &mut narrow[y * to.0 + x];
            for (part, pixel) in parts.iter().zip(&old[y * from.0 + first..]) {
                new.iter_mut().zip(pixel).for_each(|(new, old)| *new += part * f32::from(*old));
            }
        }
    }
    let mut done = Vec::with_capacity(to.0 * to.1 * 4);
    for (first, parts) in weights(from.1, to.1) {
        for x in 0..to.0 {
            let mut new = [0f32; 4];
            for (index, part) in parts.iter().enumerate() {
                let pixel = narrow[(first + index) * to.0 + x];
                new.iter_mut().zip(pixel).for_each(|(new, old)| *new += part * old);
            }
            let alpha = new[3].clamp(0.0, 255.0);
            done.extend(new.map(|value| value.clamp(0.0, alpha).round() as u8));
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(pixels: &[[u8; 4]]) -> Vec<[u8; 4]> {
        let mut flat = pixels.concat();
        multiply_alpha(&mut flat);
        flat.as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn plain_colors_are_multiplied() {
        // A white edge pixel, half see-through, next to a solid blue one.
        let fixed = fixed(&[[255, 255, 255, 128], [200, 100, 50, 255], [90, 90, 90, 0]]);
        assert_eq!(fixed, [[128, 128, 128, 128], [200, 100, 50, 255], [0, 0, 0, 0]]);
    }

    #[test]
    fn multiplied_colors_stay_as_they_are() {
        let good = [[128, 128, 128, 128], [200, 100, 50, 255], [65, 10, 0, 64], [0, 0, 0, 0]];
        assert_eq!(fixed(&good), good);
        let twice = fixed(&fixed(&[[255, 0, 0, 100], [255, 255, 255, 255]]));
        assert_eq!(twice, [[100, 0, 0, 100], [255, 255, 255, 255]]);
    }

    #[test]
    fn icons_without_transparency_become_solid() {
        assert_eq!(fixed(&[[10, 20, 30, 0], [0, 0, 0, 0]]), [[10, 20, 30, 255], [0, 0, 0, 255]]);
    }

    #[test]
    fn a_small_icon_in_a_big_picture_is_noticed() {
        let size = 64;
        let mut pixels = vec![0u8; size * size * 4];
        assert_eq!(filled(&pixels, size), 0.0);
        for y in 0..12 {
            for x in 0..16 {
                pixels[(y * size + x) * 4 + 3] = 255;
            }
        }
        assert_eq!(filled(&pixels, size), 0.25);
    }

    #[test]
    fn a_plain_area_stays_plain_at_any_size() {
        let color = [40, 80, 120, 200];
        for (from, to) in [((256, 256), (88, 88)), ((48, 48), (88, 88)), ((31, 17), (5, 40))] {
            let new = resize(&color.repeat(from.0 * from.1), from, to);
            assert_eq!(new, color.repeat(to.0 * to.1));
        }
    }

    /// Fine stripes have to become even gray. Skipping pixels would make new, coarse stripes.
    #[test]
    fn shrinking_uses_every_pixel() {
        let size = 256;
        let stripe = |x: usize| if x.is_multiple_of(2) { [255; 4] } else { [0, 0, 0, 255] };
        let pixels: Vec<u8> = (0..size * size).flat_map(|index| stripe(index % size)).collect();
        for pixel in resize(&pixels, (size, size), (44, 44)).as_chunks::<4>().0 {
            assert!((110..=145).contains(&pixel[0]), "{pixel:?}");
        }
    }

    #[test]
    fn color_is_never_stronger_than_the_transparency() {
        let size = 64;
        let half = |x: usize| if x < 32 { [255; 4] } else { [0; 4] };
        let pixels: Vec<u8> = (0..size * size).flat_map(|index| half(index % size)).collect();
        for to in [20, 44, 100] {
            let new = resize(&pixels, (size, size), (to, to));
            assert!(new.as_chunks::<4>().0.iter().all(|[b, g, r, a]| b <= a && g <= a && r <= a));
        }
    }
}
