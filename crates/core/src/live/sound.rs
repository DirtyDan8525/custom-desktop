//! Turns sound into the moving bars of the music visualizer.

use std::f32::consts::{LN_2, TAU};

use crate::widget::Value;

/// How many bars there are. A widget with fewer shows the highest of neighbours.
pub const BARS: usize = 64;
/// Below this nobody hears anything. 1 is as loud as it gets.
pub const SILENCE: f32 = 0.0001;

/// How much sound each picture looks at. Longer is more exact for low notes, but also slower.
const WINDOW: usize = 2048;
const LOWEST: f32 = 45.0;
const HIGHEST: f32 = 15_000.0;
/// From the bottom of a bar to the top, in decibels.
const RANGE: f32 = 40.0;
/// Quiet music still fills the bars, but not music that is quieter than this.
const QUIETEST: f32 = -55.0;

/// Everything under `sound` in docs/widgets.md.
pub fn values(levels: &[f32]) -> Value {
    Value::map([("levels", Value::List(levels.iter().map(|level| f64::from(*level).into()).collect()))])
}

/// Adds up the channels. `samples` has one number for each channel, over and over.
pub fn mono(samples: &[f32], channels: usize, into: &mut Vec<f32>) {
    let channels = channels.max(1);
    into.extend(samples.chunks_exact(channels).map(|all| all.iter().sum::<f32>() / channels as f32));
}

pub struct Spectrum {
    rate: f32,
    /// The latest sound, with the oldest at `next`.
    recent: Vec<f32>,
    next: usize,
    /// How loud the music was lately, in decibels.
    loudest: f32,
    levels: Vec<f32>,
    // Kept so that nothing is allocated for each picture.
    real: Vec<f32>,
    imaginary: Vec<f32>,
}

impl Spectrum {
    /// `rate` is the number of samples in a second.
    pub fn new(rate: u32) -> Self {
        Self {
            rate: rate.max(1) as f32,
            recent: vec![0.0; WINDOW],
            next: 0,
            loudest: QUIETEST,
            levels: vec![0.0; BARS],
            real: vec![0.0; WINDOW],
            imaginary: vec![0.0; WINDOW],
        }
    }

    pub fn add(&mut self, samples: impl IntoIterator<Item = f32>) {
        for sample in samples {
            self.recent[self.next] = if sample.is_finite() { sample } else { 0.0 };
            self.next = (self.next + 1) % WINDOW;
        }
    }

    /// The bars, from low to high notes and each from 0 to 1. `seconds` is the time since the
    /// last call. They jump up quickly and come down calmly.
    pub fn step(&mut self, seconds: f32) -> &[f32] {
        for at in 0..WINDOW {
            let fade = 0.5 - 0.5 * (TAU * at as f32 / WINDOW as f32).cos();
            self.real[at] = self.recent[(self.next + at) % WINDOW] * fade;
        }
        self.imaginary.fill(0.0);
        transform(&mut self.real, &mut self.imaginary);

        let bars: [f32; BARS] = std::array::from_fn(|bar| self.decibels(bar));
        let peak = bars.iter().copied().fold(QUIETEST, f32::max);
        self.loudest = peak.max(self.loudest - 3.0 * seconds);
        for (level, bar) in self.levels.iter_mut().zip(bars) {
            let goal = ((bar - self.loudest) / RANGE + 1.0).clamp(0.0, 1.0);
            *level = if goal > *level {
                *level + (goal - *level) * (seconds * 25.0).min(1.0)
            } else {
                goal.max(*level - 2.0 * seconds)
            };
        }
        &self.levels
    }

    /// Whether all bars are down, so nothing moves until there is sound again.
    pub fn is_still(&self) -> bool {
        self.levels.iter().all(|level| *level <= 0.0)
    }

    fn decibels(&self, bar: usize) -> f32 {
        let edge = |bar: usize| LOWEST * (HIGHEST / LOWEST).powf(bar as f32 / BARS as f32);
        let (from, to) = (edge(bar), edge(bar + 1));
        let bin = self.rate / WINDOW as f32;
        let strength = |at: usize| {
            let at = at.min(WINDOW / 2);
            self.real[at].hypot(self.imaginary[at]) * 4.0 / WINDOW as f32
        };
        let (first, last) = ((from / bin).ceil() as usize, (to / bin).floor() as usize);
        let strongest = if first > WINDOW / 2 {
            0.0
        } else if first <= last {
            (first..=last.min(WINDOW / 2)).map(strength).fold(0.0, f32::max)
        } else {
            // Low notes are closer together than what was measured, so look in between.
            let place = (from + to) / 2.0 / bin;
            let part = place.fract();
            strength(place as usize) * (1.0 - part) + strength(place as usize + 1) * part
        };
        // High notes carry less power in nearly all music, so they get some help.
        let help = 3.0 * ((from * to).sqrt() / 1000.0).ln() / LN_2;
        20.0 * strongest.max(1e-9).log10() + help
    }
}

/// The fast Fourier transform, in place. The length must be a power of two.
fn transform(real: &mut [f32], imaginary: &mut [f32]) {
    let length = real.len();
    let mut other = 0;
    for at in 1..length {
        let mut bit = length / 2;
        while other & bit != 0 {
            other ^= bit;
            bit /= 2;
        }
        other |= bit;
        if at < other {
            real.swap(at, other);
            imaginary.swap(at, other);
        }
    }
    let mut size = 2;
    while size <= length {
        let half = size / 2;
        for step in 0..half {
            let (sin, cos) = (-TAU * step as f32 / size as f32).sin_cos();
            for low in (step..length).step_by(size) {
                let high = low + half;
                let re = real[high] * cos - imaginary[high] * sin;
                let im = real[high] * sin + imaginary[high] * cos;
                (real[high], imaginary[high]) = (real[low] - re, imaginary[low] - im);
                (real[low], imaginary[low]) = (real[low] + re, imaginary[low] + im);
            }
        }
        size *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const TICK: f32 = 0.03;

    /// Plays a tone for half a second and returns the bars.
    fn play(spectrum: &mut Spectrum, pitch: f32, volume: f32) -> Vec<f32> {
        let count = (RATE as f32 * TICK) as usize;
        for tick in 0..16 {
            let wave = |at: usize| ((tick * count + at) as f32 * pitch * TAU / RATE as f32).sin() * volume;
            spectrum.add((0..count).map(wave));
            spectrum.step(TICK);
        }
        spectrum.levels.clone()
    }

    fn highest(levels: &[f32]) -> usize {
        (0..levels.len()).max_by(|a, b| levels[*a].total_cmp(&levels[*b])).unwrap()
    }

    #[test]
    fn higher_notes_are_further_to_the_right() {
        let places: Vec<usize> = [60.0, 200.0, 1000.0, 5000.0, 12_000.0]
            .map(|pitch| {
                let levels = play(&mut Spectrum::new(RATE), pitch, 0.5);
                assert_eq!(levels.len(), BARS);
                assert!(levels.iter().all(|level| (0.0..=1.0).contains(level)));
                let highest = highest(&levels);
                assert!(levels[highest] > 0.9, "{pitch}: {levels:?}");
                let expected = (pitch / LOWEST).ln() / (HIGHEST / LOWEST).ln() * BARS as f32;
                assert!((highest as f32 - expected).abs() < 3.0, "{pitch}: {highest}, {expected}");
                highest
            })
            .into();
        assert!(places.is_sorted());
    }

    #[test]
    fn quiet_music_also_fills_the_bars() {
        let quiet = play(&mut Spectrum::new(RATE), 1000.0, 0.01);
        assert!(quiet[highest(&quiet)] > 0.9);
    }

    #[test]
    fn the_bars_come_down_and_stop() {
        let mut spectrum = Spectrum::new(RATE);
        assert!(spectrum.is_still());
        play(&mut spectrum, 440.0, 0.5);
        assert!(!spectrum.is_still());
        play(&mut spectrum, 440.0, 0.0);
        spectrum.step(0.5);
        assert!(spectrum.is_still());
    }

    #[test]
    fn strange_sound_does_no_harm() {
        let mut spectrum = Spectrum::new(8000);
        spectrum.add([f32::NAN, f32::INFINITY, 9.0, -9.0]);
        assert!(spectrum.step(TICK).iter().all(|level| (0.0..=1.0).contains(level)));
    }

    #[test]
    fn channels_are_added_up() {
        let mut all = vec![];
        mono(&[1.0, 0.0, 0.5, 0.5, 9.0], 2, &mut all);
        assert_eq!(all, [0.5, 0.5]);
        assert_eq!(values(&all).at("levels.1").unwrap().number(), Some(0.5));
    }
}
