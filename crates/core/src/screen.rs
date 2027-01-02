//! Where things go on a screen, and whether a game or a film fills it.
//!
//! The main screen starts at 0, 0. Screens to the left of it or above it have negative numbers.

/// Left, top, right, bottom.
pub type Edges = [i32; 4];

/// Where something this wide starts to be in the middle. Rounds the same way on every screen.
pub fn middle(screen: Edges, width: i32) -> i32 {
    screen[0] + (screen[2] - screen[0] - width).div_euclid(2)
}

/// A strip along the bottom, for the dock.
pub fn bottom_strip(screen: Edges, height: i32) -> Edges {
    [screen[0], screen[3] - height, screen[2], screen[3]]
}

/// False for the moment when a screen is being switched off and Windows has nothing to say.
pub fn is_usable(screen: Edges) -> bool {
    screen[2] > screen[0] && screen[3] > screen[1]
}

/// A window on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub place: Edges,
    /// A normal maximized window with a title bar. Without a taskbar it can be as big as the screen.
    pub maximized: bool,
    /// Always on top, such as a small video that floats over a game.
    pub on_top: bool,
}

/// What a game or a film does to a screen, from best to worst for the dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Busy {
    /// Nothing fills it.
    Free,
    /// Something fills it, but a smaller window is in front of that.
    Behind,
    Covered,
}

/// `windows` go from front to back. Only those on this screen count, so a game on another screen
/// changes nothing, and neither does clicking there while the game runs here. Also says which
/// window it is, by its number.
pub fn how_busy(screen: Edges, windows: &[(isize, Seen)]) -> (Busy, Option<isize>) {
    let mut busy = Busy::Covered;
    for (number, window) in windows {
        let [left, top, right, bottom] = window.place;
        let covers = left <= screen[0] && top <= screen[1] && right >= screen[2] && bottom >= screen[3];
        if covers && !window.maximized {
            return (busy, Some(*number));
        }
        let (x, y) = (left.midpoint(right), top.midpoint(bottom));
        let here = x >= screen[0] && x < screen[2] && y >= screen[1] && y < screen[3];
        if here && window.maximized {
            break;
        }
        if here && !window.on_top {
            busy = Busy::Behind;
        }
    }
    (Busy::Free, None)
}

/// Whether a game or a film is in front on this screen.
pub fn is_covered(screen: Edges, windows: &[Seen]) -> bool {
    let windows: Vec<_> = windows.iter().map(|window| (0, *window)).collect();
    how_busy(screen, &windows).0 == Busy::Covered
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Edges = [0, 0, 1920, 1080];
    const GAME: Seen = Seen { place: SCREEN, maximized: false, on_top: false };
    const SMALL: Seen = Seen { place: [100, 100, 900, 700], maximized: false, on_top: false };

    #[test]
    fn a_game_in_front_covers_the_screen() {
        assert!(is_covered(SCREEN, &[GAME, SMALL]));
        assert!(!is_covered(SCREEN, &[SMALL, GAME]));
        assert!(!is_covered(SCREEN, &[]));
    }

    #[test]
    fn a_maximized_window_is_not_a_game() {
        let maximized = Seen { place: [-8, -8, 1928, 1088], maximized: true, on_top: false };
        assert!(!is_covered(SCREEN, &[maximized, GAME]));
    }

    #[test]
    fn a_floating_video_does_not_hide_the_game() {
        assert!(is_covered(SCREEN, &[Seen { on_top: true, ..SMALL }, GAME]));
    }

    /// One screen above the main one and an upright one to the left. Then the main one is switched
    /// off, so that Windows makes another one the main one and moves all the numbers.
    #[test]
    fn everything_stays_on_its_own_screen() {
        let before: [Edges; 3] = [[0, 0, 2560, 1440], [320, -1080, 2240, 0], [-1080, -300, 0, 1620]];
        let after: [Edges; 2] = [[0, 0, 1920, 1080], [-1400, 780, -320, 2700]];
        for screens in [&before[..], &after[..]] {
            for (index, screen) in screens.iter().enumerate() {
                let [left, top, right, bottom] = *screen;
                for width in [140, 301, 360] {
                    let x = middle(*screen, width);
                    assert!(x >= left && x + width <= right);
                    assert!(((x - left) - (right - x - width)).abs() <= 1, "not in the middle");
                }
                let strip = bottom_strip(*screen, 64);
                assert!(strip[0] == left && strip[1] >= top && strip[3] == bottom);
                // A game on one screen covers only that one.
                let game = Seen { place: *screen, ..GAME };
                for (other, place) in screens.iter().enumerate() {
                    assert_eq!(is_covered(*place, &[game]), other == index);
                }
            }
        }
    }

    #[test]
    fn a_screen_that_is_gone_is_noticed() {
        assert!(!is_usable([0; 4]));
        assert!(is_usable([-1080, -300, 0, 1620]));
    }

    #[test]
    fn clicking_on_another_screen_keeps_the_game_covered() {
        let chat = Seen { place: [2000, 100, 2900, 700], ..SMALL };
        assert!(is_covered(SCREEN, &[chat, GAME]));
    }
}
