//! Text that belongs to the person using the computer, such as a message or a song title.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Prints as `(private)`, so it cannot end up in a log file by accident. Use `.0` to draw it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Private(pub String);

impl fmt::Debug for Private {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(private)")
    }
}

impl From<&str> for Private {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_prints_what_it_holds() {
        assert_eq!(format!("{:?}", Some(Private::from("hello"))), "Some((private))");
    }
}
