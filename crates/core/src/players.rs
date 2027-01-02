//! Which of several media players counts, such as Spotify next to a video in the browser.

/// Windows gives its list again and again. An app can be in it more than once, so a player is
/// known by its app and by how many of the same app came before it.
type Key = (String, usize);

struct Player {
    key: Key,
    playing: bool,
    /// Higher means that it started playing later. 0 if it never did.
    started: u64,
}

/// Remembers who started playing when.
#[derive(Default)]
pub struct Players {
    known: Vec<Player>,
    turn: u64,
    shown: Option<Key>,
}

impl Players {
    /// Takes every player there is now: its app, and whether it plays. Returns the place of the
    /// one to show: whoever started last of those that play. If nobody does, the one from before
    /// stays. `favorite` is the one Windows would pick, for when there is no other reason.
    pub fn choose(&mut self, now: &[(String, bool)], favorite: Option<usize>) -> Option<usize> {
        self.turn += 1;
        let mut players: Vec<Player> = Vec::with_capacity(now.len());
        for (app, playing) in now {
            let key = (app.clone(), players.iter().filter(|player| player.key.0 == *app).count());
            let old = self.known.iter().find(|player| player.key == key);
            let started = match old {
                Some(old) if old.playing || !playing => old.started,
                None if !playing => 0,
                _ => self.turn,
            };
            players.push(Player { key, playing: *playing, started });
        }
        let best = (0..players.len()).max_by_key(|&index| {
            let player = &players[index];
            let shown = self.shown.as_ref() == Some(&player.key);
            let started = if player.playing || !shown { player.started } else { u64::MAX };
            (player.playing, started, shown, favorite == Some(index))
        });
        self.shown = best.map(|index| players[index].key.clone());
        self.known = players;
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name in capitals plays. Returns the name of the one that is shown.
    fn choose(players: &mut Players, now: &[&str], favorite: Option<usize>) -> Option<String> {
        let list: Vec<_> =
            now.iter().map(|name| (name.to_lowercase(), name.chars().all(char::is_uppercase))).collect();
        players.choose(&list, favorite).map(|index| list[index].0.clone())
    }

    #[test]
    fn a_video_takes_over_from_paused_music() {
        let mut players = Players::default();
        // Windows itself keeps preferring the music.
        let mut see = |now: &[&str]| choose(&mut players, now, Some(0)).unwrap();
        assert_eq!(see(&["MUSIC"]), "music");
        assert_eq!(see(&["music"]), "music");
        assert_eq!(see(&["music", "video"]), "music");
        assert_eq!(see(&["music", "VIDEO"]), "video");
        assert_eq!(see(&["music", "video"]), "video");
        assert_eq!(see(&["MUSIC", "video"]), "music");
    }

    #[test]
    fn the_latest_wins_and_pausing_it_goes_back() {
        let mut players = Players::default();
        let mut see = |now: &[&str]| choose(&mut players, now, None).unwrap();
        assert_eq!(see(&["MUSIC", "video", "game"]), "music");
        assert_eq!(see(&["MUSIC", "VIDEO", "game"]), "video");
        assert_eq!(see(&["MUSIC", "VIDEO", "GAME"]), "game");
        assert_eq!(see(&["MUSIC", "VIDEO", "game"]), "video");
        // The order of the list means nothing.
        assert_eq!(see(&["VIDEO", "game", "MUSIC"]), "video");
        // Closed instead of paused.
        assert_eq!(see(&["game", "MUSIC"]), "music");
        assert_eq!(see(&["game"]), "game");
    }

    #[test]
    fn windows_decides_only_when_we_cannot_tell() {
        assert_eq!(choose(&mut Players::default(), &["A", "B", "C"], Some(1)).unwrap(), "b");
        assert_eq!(choose(&mut Players::default(), &["a", "b", "c"], Some(0)).unwrap(), "a");
        assert_eq!(choose(&mut Players::default(), &["a", "b", "C"], Some(0)).unwrap(), "c");
        assert_eq!(choose(&mut Players::default(), &[], None), None);
    }

    #[test]
    fn two_windows_of_one_app_are_two_players() {
        let mut players = Players::default();
        let list = |first, second| [("web".to_owned(), first), ("web".to_owned(), second)];
        assert_eq!(players.choose(&list(true, false), None), Some(0));
        assert_eq!(players.choose(&list(true, true), None), Some(1));
        assert_eq!(players.choose(&list(true, false), None), Some(0));
    }
}
