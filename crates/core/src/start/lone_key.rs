//! Decides when the Windows key was pressed alone. `cd_win::start_key` feeds it.
//!
//! Windows opens its own Start menu when the key goes down and up with nothing in between. So right after
//! the key goes down we press a key that does not exist, and we open our menu only after seeing that
//! press arrive in between. That way exactly one of the two menus opens, even when we are late.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// `others` is whether Ctrl, Shift or Alt was held already.
    Down { right: bool, others: bool },
    /// `others` is whether any other key is down.
    Up { right: bool, others: bool },
    /// The press we made ourselves.
    Ours,
    /// Any other key going down or up. Windows keeps the first to itself when the key belongs to a
    /// shortcut, so often only the second arrives.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Press the key that does not exist.
    Cover,
    /// Open or close our menu.
    Toggle,
}

#[derive(Debug, Default)]
pub struct LoneKey {
    /// Which Windows key is down, while it is still alone.
    alone: Option<bool>,
    covered: bool,
}

impl LoneKey {
    pub fn press(&mut self, press: Press) -> Action {
        match press {
            Press::Down { others: true, .. } | Press::Other => self.alone = None,
            Press::Down { right, .. } => {
                // A key that is held down repeats, and after each repeat Windows starts over.
                if self.alone.is_none_or(|held| held == right) {
                    *self = Self { alone: Some(right), covered: false };
                    return Action::Cover;
                }
                self.alone = None;
            }
            Press::Ours => self.covered = true,
            Press::Up { right, others } => {
                let lone = self.alone.take() == Some(right) && !others;
                if lone && self.covered {
                    return Action::Toggle;
                }
            }
        }
        Action::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN: Press = Press::Down { right: false, others: false };
    const UP: Press = Press::Up { right: false, others: false };

    /// How often our menu would open or close.
    fn toggles(presses: &[Press]) -> usize {
        let mut key = LoneKey::default();
        presses.iter().filter(|press| key.press(**press) == Action::Toggle).count()
    }

    #[test]
    fn alone_opens() {
        assert_eq!(toggles(&[DOWN, Press::Ours, UP]), 1);
        assert_eq!(toggles(&[DOWN, Press::Ours, UP, DOWN, Press::Ours, UP]), 2);
        assert_eq!(toggles(&[DOWN, Press::Ours, DOWN, Press::Ours, UP]), 1);
        let right = [
            Press::Down { right: true, others: false },
            Press::Ours,
            Press::Up { right: true, others: false },
        ];
        assert_eq!(toggles(&right), 1);
    }

    #[test]
    fn shortcuts_do_not() {
        assert_eq!(toggles(&[DOWN, Press::Ours, Press::Other, UP]), 0);
        assert_eq!(toggles(&[DOWN, Press::Other, Press::Ours, UP]), 0);
        // Win+E with the Windows key released first, where Windows kept the E to itself.
        assert_eq!(toggles(&[DOWN, Press::Ours, Press::Up { right: false, others: true }, Press::Other]), 0);
        assert_eq!(toggles(&[Press::Down { right: false, others: true }, UP]), 0);
        assert_eq!(toggles(&[DOWN, Press::Ours, Press::Down { right: true, others: false }, UP]), 0);
    }

    #[test]
    fn when_we_are_late_the_key_stays_with_windows() {
        assert_eq!(toggles(&[DOWN, UP, Press::Ours]), 0);
        assert_eq!(toggles(&[DOWN, UP]), 0);
        // The repeat is not covered yet, so Windows opens its own.
        assert_eq!(toggles(&[DOWN, Press::Ours, DOWN, UP]), 0);
    }

    #[test]
    fn locking_the_pc_hides_the_release_but_the_next_press_works() {
        assert_eq!(toggles(&[DOWN, Press::Ours, Press::Other, DOWN, Press::Ours, UP]), 1);
        assert_eq!(toggles(&[UP, UP, DOWN, Press::Ours, UP]), 1);
    }
}
