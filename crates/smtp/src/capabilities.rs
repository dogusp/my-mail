//! What a server says it can do (the answer to `EHLO`).

use crate::reply::Answer;

/// The most names of sign-in mechanisms kept.
const MAX_MECHANISMS: usize = 40;
/// The longest one kept; RFC 4422 allows 20 characters.
const MAX_MECHANISM_LEN: usize = 32;

/// What the server announced inside the encrypted connection. What it does not announce is not used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one independent extension of the server"
)]
pub struct Capabilities {
    pub(crate) starttls: bool,
    pub(crate) pipelining: bool,
    pub(crate) mechanisms: Vec<String>,
    /// Whether `SIZE` may be declared.
    pub(crate) size: bool,
    max_size: Option<u64>,
    eight_bit: bool,
    international: bool,
}

impl Capabilities {
    pub(crate) fn read(answer: &Answer) -> Self {
        let mut found = Self::default();
        // The first line is the server's name and a greeting.
        for line in answer.lines.iter().skip(1) {
            // Every keyword and parameter is ASCII; a line with anything else is none of ours.
            let Ok(line) = std::str::from_utf8(line) else {
                continue;
            };
            let mut words = line.split_ascii_whitespace();
            let Some(keyword) = words.next() else {
                continue;
            };
            match keyword.to_ascii_uppercase().as_str() {
                "STARTTLS" => found.starttls = true,
                "PIPELINING" => found.pipelining = true,
                "8BITMIME" => found.eight_bit = true,
                "SMTPUTF8" => found.international = true,
                "SIZE" => {
                    found.size = true;
                    // 0 says that there is no fixed limit (RFC 1870).
                    found.max_size = words
                        .next()
                        .and_then(|limit| limit.parse().ok())
                        .filter(|limit| *limit > 0);
                }
                "AUTH" => found.add_mechanisms(words),
                // `AUTH=LOGIN PLAIN`, an old form some servers still send beside the right one.
                other if other.starts_with("AUTH=") => {
                    found.add_mechanisms(line["AUTH=".len()..].split_ascii_whitespace());
                }
                _ => {}
            }
        }
        found
    }

    /// Whether an answer is one to `EHLO`. Among all answers of a server this one can be recognised: no
    /// other lists extensions.
    pub(crate) fn are_in(answer: &Answer) -> bool {
        answer.code == 250 && Self::read(answer) != Self::default()
    }

    fn add_mechanisms<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        for name in names {
            let name = name.to_ascii_uppercase();
            if self.mechanisms.len() < MAX_MECHANISMS
                && name.len() <= MAX_MECHANISM_LEN
                && !self.mechanisms.contains(&name)
            {
                self.mechanisms.push(name);
            }
        }
    }

    /// The largest message the server takes, in bytes, when it names a limit.
    #[must_use]
    pub fn max_message_len(&self) -> Option<u64> {
        self.max_size
    }

    /// Whether the server takes messages with bytes outside ASCII (`8BITMIME`).
    #[must_use]
    pub fn takes_8bit(&self) -> bool {
        self.eight_bit
    }

    /// Whether the server takes addresses with letters outside ASCII before the `@` (`SMTPUTF8`).
    #[must_use]
    pub fn takes_international(&self) -> bool {
        self.international
    }

    /// The names of the ways to sign in that the server offers.
    pub fn mechanisms(&self) -> impl Iterator<Item = &str> {
        self.mechanisms.iter().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reply::answer;

    #[test]
    fn capabilities_are_read_in_any_case() {
        let found = Capabilities::read(&answer(
            "250-STARTTLS AUTH PLAIN\r\n250-pipelining\r\n250-Size 35882577\r\n250-8bitmime\r\n\
             250-SMTPUTF8\r\n250-AUTH=LOGIN PLAIN\r\n250-AUTH plain  SCRAM-SHA-256\r\n\
             250-ENHANCEDSTATUSCODES\r\n250-\r\n250 X-NEW thing",
        ));
        assert!(!found.starttls, "the first line is a name");
        assert!(found.pipelining && found.takes_8bit() && found.takes_international());
        assert!(found.size);
        assert_eq!(found.max_message_len(), Some(35_882_577));
        let names: Vec<_> = found.mechanisms().collect();
        assert_eq!(names, ["LOGIN", "PLAIN", "SCRAM-SHA-256"]);
        assert!(Capabilities::read(&answer("250-x\r\n250 STARTTLS")).starttls);
    }

    #[test]
    fn a_size_without_a_limit_is_none() {
        for size in ["SIZE", "SIZE 0", "SIZE -5", "SIZE 99999999999999999999999"] {
            let found = Capabilities::read(&answer(&format!("250-x\r\n250 {size}")));
            assert!(found.size, "{size}");
            assert_eq!(found.max_message_len(), None, "{size}");
        }
        assert_eq!(
            Capabilities::read(&answer("250 x")),
            Capabilities::default()
        );
    }

    #[test]
    fn mechanisms_are_bounded() {
        let many: Vec<_> = (0..200).map(|n| format!("M{n}")).collect();
        let found = Capabilities::read(&answer(&format!("250-x\r\n250 AUTH {}", many.join(" "))));
        assert_eq!(found.mechanisms().count(), MAX_MECHANISMS);
        let long = "A".repeat(MAX_MECHANISM_LEN + 1);
        let found = Capabilities::read(&answer(&format!("250-x\r\n250 AUTH {long} PLAIN")));
        assert_eq!(found.mechanisms().collect::<Vec<_>>(), ["PLAIN"]);
    }
}
