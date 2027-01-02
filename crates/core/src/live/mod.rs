//! Live data about the PC for widgets: its load, its batteries and the sound it plays. This is
//! the part that only calculates. `cd_win::live` does the measuring.

pub mod batteries;
pub mod sound;
pub mod system;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_can_need_every_source() {
        assert!(Source::ALL.iter().all(|source| crate::widget::NEEDS.contains(&source.name())));
    }
}
