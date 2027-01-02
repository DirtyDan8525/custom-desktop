//! Getting something from the internet, without saying how. The real one is `cd_win::http`.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// No usable answer: no network, a timeout, or a broken connection.
    Offline(String),
    /// The server answered with something other than 200. `retry_after` is in seconds.
    Status { code: u16, retry_after: Option<u32> },
    /// The answer was bigger than allowed.
    TooBig,
    /// The address is not allowed or the answer made no sense.
    Bad(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline(why) => write!(f, "no connection: {why}"),
            Self::Status { code, .. } => write!(f, "the server answered {code}"),
            Self::TooBig => write!(f, "the answer was too big"),
            Self::Bad(why) => write!(f, "{why}"),
        }
    }
}

/// Blocks until the answer is in, so only call it from a background thread.
///
/// Addresses can be private (a calendar link, a location), so errors and logs leave them out.
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str) -> Result<Vec<u8>, FetchError>;
}

/// Makes text safe to put in the query part of an address.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_spaces_and_accents() {
        assert_eq!(encode("Grand Marais, MN"), "Grand%20Marais%2C%20MN");
        assert_eq!(encode("Åre&x=1"), "%C3%85re%26x%3D1");
    }
}
