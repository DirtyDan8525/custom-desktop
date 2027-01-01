//! Reads a calendar feed line by line, so a large feed never has to fit in memory.

use std::io::{self, BufRead, Read};

/// Longer lines are cut. Only descriptions get this long, and those are not used.
const MAX_LINE: usize = 64 * 1024;
const MAX_FEED: u64 = 64 * 1024 * 1024;

pub struct Lines<R> {
    input: R,
    /// The start of the next line, read while looking for a continuation of the last one.
    ahead: Option<Vec<u8>>,
    read: u64,
}

pub struct Line {
    pub text: String,
    /// Some of it was too long to keep.
    pub cut: bool,
}

/// A line split into its parts. Parameters that are not needed are left out.
#[derive(Debug, Default, PartialEq)]
pub struct Property<'a> {
    pub name: String,
    pub zone: Option<&'a str>,
    pub range: bool,
    pub value: &'a str,
}

impl<R: BufRead> Lines<R> {
    pub fn new(input: R) -> Self {
        Self { input, ahead: None, read: 0 }
    }

    /// One line of the file, without its line ending.
    fn raw(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut line = vec![];
        let mut size = (&mut self.input).take(MAX_LINE as u64).read_until(b'\n', &mut line)? as u64;
        if size == 0 {
            return Ok(None);
        }
        // Skip the rest of a line that is far too long.
        let mut rest = vec![];
        while size >= MAX_LINE as u64 && !line.ends_with(b"\n") && !rest.ends_with(b"\n") {
            rest.clear();
            match (&mut self.input).take(MAX_LINE as u64).read_until(b'\n', &mut rest)? {
                0 => break,
                more => size += more as u64,
            }
            if self.read + size > MAX_FEED {
                break;
            }
        }
        self.read += size;
        if self.read > MAX_FEED {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        while line.last().is_some_and(|byte| matches!(byte, b'\n' | b'\r')) {
            line.pop();
        }
        Ok(Some(line))
    }

    /// The next full line. Long lines are folded in the file: the next part starts with a space.
    pub fn next(&mut self) -> io::Result<Option<Line>> {
        let first = match self.ahead.take() {
            Some(line) => Some(line),
            None => self.raw()?,
        };
        let Some(mut line) = first else { return Ok(None) };
        let mut cut = line.len() >= MAX_LINE - 2;
        while let Some(more) = self.raw()? {
            if !matches!(more.first(), Some(b' ' | b'\t')) {
                self.ahead = Some(more);
                break;
            }
            let room = MAX_LINE.saturating_sub(line.len());
            cut |= more.len() - 1 > room;
            line.extend(more[1..].iter().take(room));
        }
        // Joined as bytes first, because a fold can land in the middle of a letter.
        Ok(Some(Line { text: String::from_utf8_lossy(&line).into_owned(), cut }))
    }
}

impl<'a> Property<'a> {
    pub fn parse(line: &'a str) -> Option<Self> {
        let mut parts = vec![];
        let (mut start, mut quoted, mut end) = (0, false, None);
        for (at, letter) in line.char_indices() {
            match letter {
                '"' => quoted = !quoted,
                ';' | ':' if !quoted => {
                    parts.push(&line[start..at]);
                    start = at + 1;
                    if letter == ':' {
                        end = Some(at + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        let value = &line[end?..];
        let (name, settings) = parts.split_first()?;
        let mut property = Self { name: name.trim().to_ascii_uppercase(), value, ..Self::default() };
        for (key, setting) in settings.iter().filter_map(|part| part.split_once('=')) {
            match key.to_ascii_uppercase().as_str() {
                "TZID" => property.zone = Some(setting.trim_matches('"')),
                "RANGE" => property.range = true,
                _ => {}
            }
        }
        Some(property)
    }
}

/// Undoes the escapes in a title or place, puts it on one line and limits its length.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        let letter = match letter {
            '\\' => match letters.next() {
                Some('n' | 'N') => ' ',
                Some(other) => other,
                None => break,
            },
            other => other,
        };
        out.push(if letter.is_control() { ' ' } else { letter });
        if out.len() >= 300 {
            break;
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &[u8]) -> Vec<String> {
        let mut lines = Lines::new(text);
        std::iter::from_fn(|| lines.next().unwrap().map(|line| line.text)).collect()
    }

    #[test]
    fn folded_lines_are_joined() {
        assert_eq!(all(b"A:one\r\n  two\r\n\tthree\r\nB:four"), ["A:one twothree", "B:four"]);
        assert_eq!(all("A:\u{e9}".as_bytes()), all(b"A:\xc3\r\n \xa9"));
    }

    #[test]
    fn a_huge_line_is_cut_and_the_next_one_still_read() {
        let mut text = vec![b'x'; MAX_LINE * 3 + 7];
        text.extend(b"\nB:four\n");
        let mut lines = Lines::new(&text[..]);
        let first = lines.next().unwrap().unwrap();
        assert!(first.cut && first.text.len() <= MAX_LINE);
        assert_eq!(lines.next().unwrap().unwrap().text, "B:four");
    }

    #[test]
    fn properties() {
        let property = Property::parse("dtstart;X=\"a:b;c\";TZID=\"Some/Place\":2027:x").unwrap();
        assert_eq!(
            (property.name.as_str(), property.zone, property.value),
            ("DTSTART", Some("Some/Place"), "2027:x")
        );
        assert_eq!(Property::parse("no value here"), None);
    }

    #[test]
    fn escapes() {
        assert_eq!(plain(r"Tea\, cake\; talk\nthen \\ home "), r"Tea, cake; talk then \ home");
    }
}
