//! The private address of a calendar. Anyone who has it can read the whole calendar, so it is
//! treated like a password: it never shows up in logs or error messages.
//!
//! Do not save it in settings.toml. An error about a broken line there repeats that line.

use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub struct FeedAddress(String);

impl FeedAddress {
    /// Accepts a secure web address. The error never repeats what was pasted.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        let rest = text.split_once("://").filter(|(scheme, _)| {
            ["https", "webcal", "webcals"].iter().any(|known| scheme.eq_ignore_ascii_case(known))
        });
        let Some((_, rest)) = rest else {
            return Err("A calendar address starts with https://");
        };
        if rest.is_empty()
            || rest.starts_with('/')
            || rest.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err("This calendar address is not complete");
        }
        if rest.starts_with("calendar.google.com/calendar/") && !rest.ends_with(".ics") {
            return Err("This is a calendar web page. Copy the secret address in iCal format instead");
        }
        Ok(Self(format!("https://{rest}")))
    }

    /// Only for the download itself and for saving.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for FeedAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FeedAddress(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_stays_hidden() {
        let address = FeedAddress::parse(" webcal://example.com/private-abc/basic.ics ").unwrap();
        assert_eq!(address.reveal(), "https://example.com/private-abc/basic.ics");
        assert!(!format!("{address:?}").contains("abc"));
    }

    #[test]
    fn mistakes_are_explained_without_repeating_them() {
        let pasted = [
            "http://example.com/abc.ics",
            "abc",
            "https://",
            "https://calendar.google.com/calendar/embed?src=abc",
        ];
        for text in pasted {
            assert!(!FeedAddress::parse(text).unwrap_err().contains("abc"), "{text}");
        }
    }
}
