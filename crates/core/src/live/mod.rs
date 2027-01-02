//! Live data about the PC for widgets: its load, its batteries and the sound it plays. This is
//! the part that only calculates. `cd_win::live` does the measuring.

pub mod batteries;
pub mod sound;
pub mod system;

use crate::weather::Units;
use crate::widget::Value;

/// What can be measured. Each one only runs while a widget needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    System,
    Batteries,
    Sound,
}

impl Source {
    pub const ALL: [Self; 3] = [Self::System, Self::Batteries, Self::Sound];

    /// The name in `needs`, which is also the name of its values.
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Batteries => "batteries",
            Self::Sound => "sound",
        }
    }
}

/// Something new to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    System(system::Reading),
    Batteries(Vec<batteries::Battery>),
    /// The bars of the visualizer, see `sound::Spectrum`.
    Sound(Vec<f32>),
}

impl Update {
    pub fn source(&self) -> Source {
        match self {
            Self::System(_) => Source::System,
            Self::Batteries(_) => Source::Batteries,
            Self::Sound(_) => Source::Sound,
        }
    }

    /// Everything under the name of the source in docs/widgets.md.
    pub fn values(&self, units: Units) -> Value {
        match self {
            Self::System(reading) => reading.values(units),
            Self::Batteries(all) => batteries::values(all),
            Self::Sound(levels) => sound::values(levels),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_has_the_values_of_its_source() {
        let updates = [
            (Update::System(Default::default()), Source::System, "parts"),
            (Update::Batteries(vec![]), Source::Batteries, "devices"),
            (Update::Sound(vec![]), Source::Sound, "levels"),
        ];
        for (update, source, name) in updates {
            assert_eq!(update.source(), source);
            assert!(update.values(Units::Celsius).at(name).is_some());
        }
    }

    #[test]
    fn widgets_can_need_every_source() {
        assert!(Source::ALL.iter().all(|source| crate::widget::NEEDS.contains(&source.name())));
    }
}
