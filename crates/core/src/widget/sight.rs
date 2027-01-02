//! Whether anybody can see a widget. A covered one does not have to be kept up to date.

use crate::screen::{Edges, Seen};

fn without(rest: Vec<Edges>, [left, top, right, bottom]: Edges) -> Vec<Edges> {
    let mut parts = Vec::with_capacity(rest.len());
    for [l, t, r, b] in rest {
        if left >= r || right <= l || top >= b || bottom <= t {
            parts.push([l, t, r, b]);
            continue;
        }
        let (high, low) = (top.max(t), bottom.min(b));
        let around = [[l, t, r, high], [l, low, r, b], [l, high, left, low], [right, high, r, low]];
        parts.extend(around.into_iter().filter(|[l, t, r, b]| l < r && t < b));
    }
    parts
}

/// Whether windows cover all of this, also when it takes several of them.
pub fn is_hidden(place: Edges, windows: &[Seen]) -> bool {
    let mut rest = vec![place];
    for window in windows {
        rest = without(rest, window.place);
        if rest.is_empty() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_windows_together_can_hide_a_widget() {
        let seen = |place| Seen { place, maximized: false, on_top: false };
        let widget = [100, 100, 300, 200];
        let (left, right) = (seen([0, 0, 200, 500]), seen([200, 50, 400, 200]));
        assert!(!is_hidden(widget, &[]));
        assert!(!is_hidden(widget, std::slice::from_ref(&left)));
        assert!(!is_hidden(widget, &[left.clone(), seen([201, 50, 400, 200])]));
        assert!(is_hidden(widget, &[left, right]));
        assert!(is_hidden(widget, &[seen([0, 0, 900, 900])]));
        assert!(!is_hidden(widget, &[seen([150, 120, 250, 180])]));
    }
}
