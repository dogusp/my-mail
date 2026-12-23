//! The numbers of parts, as IMAP counts them.

use std::fmt;
use std::str::FromStr;

/// The longest path read: every level can take two numbers.
const MAX_NUMBERS: usize = 2 * super::MAX_DEPTH;

/// The text is no part number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not the number of a part")]
pub struct ParsePartPathError;

/// Where a part is in a message, as in IMAP's `BODY[1.2]` (RFC 9051, 6.4.5.1).
///
/// The parts of a multipart are counted from 1, and a message that is no multipart has one part, `1`. A
/// message inside (`message/rfc822`) is the part itself, and its parts are counted below it. A
/// multipart that is the whole of a message has no number of its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PartPath(Vec<u32>);

impl PartPath {
    /// The numbers, the outermost first. There is at least one, and none is 0.
    #[must_use]
    pub fn numbers(&self) -> &[u32] {
        &self.0
    }

    pub(super) fn below(prefix: &[u32], number: u32) -> Self {
        let mut numbers = Vec::with_capacity(prefix.len() + 1);
        numbers.extend_from_slice(prefix);
        numbers.push(number);
        Self(numbers)
    }
}

impl FromStr for PartPath {
    type Err = ParsePartPathError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut numbers = Vec::new();
        for number in text.split('.') {
            let is_number = number.bytes().all(|byte| byte.is_ascii_digit());
            match number.parse() {
                Ok(number) if number > 0 && is_number && numbers.len() < MAX_NUMBERS => {
                    numbers.push(number);
                }
                _ => return Err(ParsePartPathError),
            }
        }
        Ok(Self(numbers))
    }
}

impl fmt::Display for PartPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, number) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str(".")?;
            }
            write!(formatter, "{number}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_and_written() {
        let path: PartPath = "1.20.3".parse().unwrap();
        assert_eq!(path.numbers(), [1, 20, 3]);
        assert_eq!(path.to_string(), "1.20.3");
        for text in [
            "",
            ".",
            "0",
            "1.0",
            "1.",
            "+1",
            "a",
            "1.2.MIME",
            "4294967296",
        ] {
            assert_eq!(text.parse::<PartPath>(), Err(ParsePartPathError), "{text}");
        }
        assert!(vec!["1"; MAX_NUMBERS].join(".").parse::<PartPath>().is_ok());
        assert!(
            vec!["1"; MAX_NUMBERS + 1]
                .join(".")
                .parse::<PartPath>()
                .is_err()
        );
    }
}
