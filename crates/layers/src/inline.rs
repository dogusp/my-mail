//! OpenPGP written into the text of a message, as programs did before there was a way for mail.

const BEGIN: &str = "-----BEGIN PGP MESSAGE-----";
const END: &str = "-----END PGP MESSAGE-----";
/// The most that are offered in one text.
const MOST: usize = 10;

/// The encrypted messages that stand in this plain text, each on lines of its own. **They are not opened by
/// themselves:** the person asks for one, and gets it alone ([`Reader::inline`](crate::Reader::inline)), never as a part
/// of the text around it, which anybody can have written.
#[must_use]
pub fn inline_messages(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut at, mut begun) = (0, None);
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        match (line.trim_end(), begun) {
            // The one before has no end.
            (BEGIN, _) => begun = Some(start),
            (END, Some(from)) => {
                found.push(&text[from..at]);
                begun = None;
                if found.len() == MOST {
                    break;
                }
            }
            _ => {}
        }
    }
    found
}

/// What stood in one. It is a stranger's text and nothing is known of who wrote it: a signature in it is not mentioned,
/// as nobody could say what of the message it covers. It is shown in a frame of its own and never quoted.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Inline {
    /// The text. It is plain text, whatever it looks like.
    pub text: String,
    /// Whether it was encrypted in a way that is too old to be safe.
    pub is_old: bool,
    /// The key the person chose for it, to be remembered as with [`Layers::chosen`](crate::Layers::chosen).
    pub chosen: Option<my_mail_seal::pgp::Fingerprint>,
}

impl std::fmt::Debug for Inline {
    /// The size only.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Inline({} bytes)", self.text.len())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn each_message_in_a_text_is_found_whole() {
        let one = format!("{BEGIN}\r\n\r\nabc\r\n{END}\r\n");
        let two = format!("{BEGIN}\n\ndef\n{END}");
        let text = format!("Hello\r\n{one}between\n{two}");
        assert_eq!(inline_messages(&text), [&one[..], &two]);
        // Quoted, in the middle of a line, without an end, another thing.
        for none in [
            format!("> {BEGIN}\n> \n> abc\n> {END}\n"),
            format!("see {BEGIN}\n\nabc\n{END}\n"),
            format!("{BEGIN}\n\nabc\n"),
            format!("{END}\n"),
            two.replace("MESSAGE", "SIGNED MESSAGE"),
        ] {
            assert_eq!(inline_messages(&none), [""; 0], "{none}");
        }
        // One that never ends does not swallow the next.
        assert_eq!(inline_messages(&format!("{BEGIN}\nx\n{two}")), [&two[..]]);
        assert_eq!(inline_messages(&one.repeat(MOST + 5)).len(), MOST);
    }

    proptest! {
        #[test]
        fn what_is_found_begins_and_ends_right(lines in prop::collection::vec(prop_oneof![Just(BEGIN), Just(END), Just("ä"), Just("")], 0..12)) {
            for one in inline_messages(&lines.join("\n")) {
                prop_assert!(one.starts_with(BEGIN) && one.trim_end().ends_with(END));
                prop_assert_eq!(one.matches(BEGIN).count(), 1);
            }
        }
    }
}
