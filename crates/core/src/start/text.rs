//! Compares typed text with a name. Case, accents, spaces and punctuation never matter.

/// How well typed text fits a name, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The whole name.
    Exact,
    /// The start of the name.
    Prefix,
    /// The start of a later word: "code" in "Visual Studio Code".
    WordStart,
    /// Each typed word starts some word, in any order: "code visual".
    Words,
    /// The first letters of words, or a few more of each: "vsc" or "vscode".
    Initials,
    /// Anywhere inside.
    Inside,
    /// Like `Initials`, with words left out.
    Scattered,
    /// One wrong, missing, extra or swapped letter.
    Typo,
}

/// Lower case without accents.
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    text.chars().for_each(|letter| fold_letter(letter, |plain| folded.push(plain)));
    folded
}

fn fold_letter(letter: char, mut push: impl FnMut(char)) {
    if letter.is_ascii() {
        return push(letter.to_ascii_lowercase());
    }
    for lower in letter.to_lowercase() {
        let plain = match lower {
            // Accents stored as their own character.
            '\u{300}'..='\u{36f}' => continue,
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' | 'ð' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
            'ţ' | 'ť' | 'ț' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'æ' => {
                push('a');
                'e'
            }
            'œ' => {
                push('o');
                'e'
            }
            'ß' => {
                push('s');
                's'
            }
            other => other,
        };
        push(plain);
    }
}

/// Makers people leave out: they type "chrome", not "google chrome".
const MAKERS: &[&str] = &["adobe", "autodesk", "google", "microsoft", "mozilla", "windows"];

/// A name prepared once, so that comparing it on every key press is cheap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    letters: Vec<char>,
    /// Where each word begins in `letters`.
    words: Vec<usize>,
}

impl Text {
    pub fn new(text: &str) -> Self {
        let mut result = Self::default();
        let mut previous = ' ';
        for letter in text.chars() {
            // "What's" is one word, and a separate accent belongs to the letter before it.
            if matches!(letter, '\'' | '’' | '\u{300}'..='\u{36f}') {
                continue;
            }
            // "C++" and "C#" are different from "C".
            if letter.is_alphanumeric() || matches!(letter, '+' | '#') {
                // "PowerShell" and "Fusion360" are two words to most people.
                let begins = !previous.is_alphanumeric() && letter.is_alphanumeric()
                    || previous.is_lowercase() && letter.is_uppercase()
                    || previous.is_alphabetic() && letter.is_numeric()
                    || result.letters.is_empty();
                if begins {
                    result.words.push(result.letters.len());
                }
                fold_letter(letter, |plain| result.letters.push(plain));
            }
            previous = letter;
        }
        result
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    pub fn len(&self) -> usize {
        self.letters.len()
    }

    /// The second word when the first is only the maker, otherwise the beginning.
    fn after_maker(&self) -> usize {
        let Some(&second) = self.words.get(1) else { return 0 };
        let first = &self.letters[..second];
        if MAKERS.iter().any(|maker| maker.chars().eq(first.iter().copied())) { second } else { 0 }
    }

    /// For each word, everything from there to the end.
    fn word_starts(&self) -> impl Iterator<Item = &[char]> {
        self.words.iter().map(|&at| &self.letters[at..])
    }

    /// Each word alone.
    fn each_word(&self) -> impl Iterator<Item = &[char]> {
        let ends = self.words.iter().skip(1).copied().chain([self.letters.len()]);
        self.words.iter().zip(ends).map(|(&start, end)| &self.letters[start..end])
    }
}

/// What was typed.
#[derive(Clone, Debug)]
pub struct Typed {
    all: Text,
    parts: Vec<Text>,
}

impl Typed {
    pub fn new(text: &str) -> Self {
        let parts = text.split_whitespace().map(Text::new).filter(|part| !part.is_empty()).collect();
        Self { all: Text::new(text), parts }
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Everything but typos, for an app's name.
    pub fn fit(&self, name: &Text) -> Option<Fit> {
        self.fit_from(name, name.after_maker())
    }

    /// The same for a setting, where "Windows" is part of the name: "security" alone is the app.
    pub fn fit_setting(&self, name: &Text) -> Option<Fit> {
        self.fit_from(name, 0)
    }

    fn fit_from(&self, name: &Text, start: usize) -> Option<Fit> {
        self.fit_start(name, start).or_else(|| {
            let typed = &self.all.letters;
            if typed.len() < 2 {
                return None;
            }
            let (in_order, scattered) = jumps(typed, name, start);
            if in_order {
                Some(Fit::Initials)
            } else if name.letters.windows(typed.len()).any(|part| part == typed) {
                Some(Fit::Inside)
            } else {
                (scattered && typed.len() > 2).then_some(Fit::Scattered)
            }
        })
    }

    /// Only the clear matches, for the extra words that describe something.
    pub fn fit_plain(&self, name: &Text) -> Option<Fit> {
        self.fit_start(name, 0)
    }

    fn fit_start(&self, name: &Text, start: usize) -> Option<Fit> {
        let typed = &self.all.letters;
        if name.letters == *typed || name.letters[start..] == *typed {
            Some(Fit::Exact)
        } else if name.letters.starts_with(typed) || name.letters[start..].starts_with(typed) {
            Some(Fit::Prefix)
        } else if name.word_starts().any(|rest| rest.starts_with(typed)) {
            Some(Fit::WordStart)
        } else {
            let found = |part: &Text| name.word_starts().any(|rest| rest.starts_with(&part.letters));
            (self.parts.len() > 1 && self.parts.iter().all(found)).then_some(Fit::Words)
        }
    }

    /// Whether one mistake explains the difference. Short text is left alone, because almost
    /// anything is one letter away from it.
    pub fn is_typo_of(&self, name: &Text) -> bool {
        let typed = &self.all.letters;
        match typed.len() {
            0..=3 => false,
            4 => name.each_word().any(|word| word.len() > 3 && one_mistake(typed, word, true)),
            _ => name.word_starts().any(|rest| one_mistake(typed, rest, false)),
        }
    }
}

/// Splits the typed letters over the beginnings of words. Returns whether that works with no word
/// left out from `start` on, and whether it works with words left out.
fn jumps(typed: &[char], name: &Text, start: usize) -> (bool, bool) {
    // One bit for every number of letters that can be used up so far.
    if typed.len() > 63 {
        return (false, false);
    }
    let done = 1u64 << typed.len();
    let (mut skipping, mut strict) = (1u64, 1u64);
    let mut in_order = false;
    for (&at, word) in name.words.iter().zip(name.each_word()) {
        let extend = |reached: u64| {
            let mut next = 0;
            for used in (0..typed.len()).filter(|used| reached & (1 << used) != 0) {
                let same = word.iter().zip(&typed[used..]).take_while(|(a, b)| a == b).count();
                next |= ((1u64 << same) - 1) << (used + 1);
            }
            next
        };
        skipping |= extend(skipping);
        if at >= start {
            strict = extend(strict);
            in_order |= strict & done != 0;
        }
    }
    (in_order, skipping & done != 0)
}

/// Whether `typed` is one mistake away from `name`, or from its beginning unless `whole`.
fn one_mistake(typed: &[char], name: &[char], whole: bool) -> bool {
    let same = typed.iter().zip(name).take_while(|(a, b)| a == b).count();
    let (typed, name) = (&typed[same..], &name[same..]);
    let rest = |typed_skip: usize, name_skip: usize| {
        let (Some(typed), Some(name)) = (typed.get(typed_skip..), name.get(name_skip..)) else {
            return false;
        };
        if whole { typed == name } else { name.starts_with(typed) }
    };
    let swapped = typed.len() > 1 && name.len() > 1 && typed[0] == name[1] && typed[1] == name[0];
    rest(1, 1) || rest(1, 0) || rest(0, 1) || swapped && rest(2, 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(typed: &str, name: &str) -> Option<Fit> {
        Typed::new(typed).fit(&Text::new(name))
    }

    fn typo(typed: &str, name: &str) -> bool {
        Typed::new(typed).is_typo_of(&Text::new(name))
    }

    #[test]
    fn every_kind_of_fit() {
        assert_eq!(fit("steam", "Steam"), Some(Fit::Exact));
        assert_eq!(fit("spo", "Spotify"), Some(Fit::Prefix));
        assert_eq!(fit("code", "Visual Studio Code"), Some(Fit::WordStart));
        assert_eq!(fit("code visual", "Visual Studio Code"), Some(Fit::Words));
        assert_eq!(fit("vsc", "Visual Studio Code"), Some(Fit::Initials));
        assert_eq!(fit("vscode", "Visual Studio Code"), Some(Fit::Initials));
        assert_eq!(fit("potif", "Spotify"), Some(Fit::Inside));
        assert_eq!(fit("vcode", "Visual Studio Code"), Some(Fit::Scattered));
        assert_eq!(fit("xyz", "Visual Studio Code"), None);
    }

    #[test]
    fn spaces_case_accents_and_punctuation_do_not_matter() {
        assert_eq!(fit("  NOTE pad", "Notepad"), Some(Fit::Exact));
        assert_eq!(fit("powerpoint", "Power Point"), Some(Fit::Exact));
        assert_eq!(fit("7zip", "7-Zip File Manager"), Some(Fit::Prefix));
        assert_eq!(fit("pokemon", "Pokémon Showdown"), Some(Fit::Prefix));
        assert_eq!(fit("pokémon", "Pokemon"), Some(Fit::Exact));
        assert_eq!(fit("cafe", "Cafe\u{301}"), Some(Fit::Exact));
        assert_eq!(fit("strasse", "Straße"), Some(Fit::Exact));
        assert_eq!(fit("whats", "What's New"), Some(Fit::Prefix));
        assert_eq!(fit("c++", "C++ Builder"), Some(Fit::Prefix));
        assert_eq!(fit("メモ", "メモ帳"), Some(Fit::Prefix));
    }

    #[test]
    fn words_inside_one_word_count() {
        assert_eq!(fit("shell", "PowerShell"), Some(Fit::WordStart));
        assert_eq!(fit("ps", "PowerShell"), Some(Fit::Initials));
        assert_eq!(fit("360", "Fusion360"), Some(Fit::WordStart));
    }

    #[test]
    fn the_maker_can_be_left_out() {
        assert_eq!(fit("chrome", "Google Chrome"), Some(Fit::Exact));
        assert_eq!(fit("google", "Google Chrome"), Some(Fit::Prefix));
        assert_eq!(fit("rd", "Microsoft Remote Desktop"), Some(Fit::Initials));
    }

    #[test]
    fn one_typo_is_forgiven() {
        for (typed, name) in [
            ("spotfy", "Spotify"),
            ("spottify", "Spotify"),
            ("dicsord", "Discord"),
            ("hcrome", "Google Chrome"),
            ("photosjop", "Adobe Photoshop 2026"),
            ("visaul stu", "Visual Studio Code"),
            ("exel", "Excel"),
        ] {
            assert_eq!(fit(typed, name), None, "{typed}");
            assert!(typo(typed, name), "{typed}");
        }
    }

    #[test]
    fn two_typos_and_short_text_are_not() {
        assert!(!typo("spitofy", "Spotify"));
        assert!(!typo("wod", "Word"));
        assert!(!typo("pain", "Pal"));
        assert!(!typo("exel", "Executor"));
    }

    #[test]
    fn strange_text_is_safe() {
        assert!(Typed::new("  -_/ ").is_empty());
        assert!(Text::new("").is_empty());
        let long = "a".repeat(500);
        assert_eq!(fit(&long, "Anything"), None);
        assert_eq!(fit("a", ""), None);
        assert!(!typo(&long, &"a b ".repeat(200)));
    }
}
