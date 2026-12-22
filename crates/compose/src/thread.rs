//! What ties an answer to its conversation in the message itself (RFC 5322, 3.6.4). Microsoft
//! Graph does this on the server when a reply is made there; a message sent as MIME carries it.

use std::fmt;
use std::str::FromStr;

/// The most earlier messages an answer names. Of a longer conversation the first one and the
/// latest stay, as RFC 1036 advises.
const MAX_REFERENCES: usize = 50;

/// The longest message id, in bytes (a header line holds at most 998).
const MAX_ID_BYTES: usize = 990;

/// The text is no `Message-ID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a message id")]
pub struct ParseMessageIdError;

/// A `Message-ID` header's value, angle brackets included: visible ASCII only, so nothing in it can
/// end the header it is written into.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct MessageIdHeader(String);

impl MessageIdHeader {
    /// The id, `<…>`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Every id in a `References` or `In-Reply-To` header; what is none is left out.
    #[must_use]
    pub fn parse_all(header: &str) -> Vec<Self> {
        header
            .split_inclusive('>')
            .filter_map(|part| part[part.find('<')?..].parse().ok())
            .collect()
    }
}

impl FromStr for MessageIdHeader {
    type Err = ParseMessageIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let inner = text
            .strip_prefix('<')
            .and_then(|text| text.strip_suffix('>'))
            .ok_or(ParseMessageIdError)?;
        let is_valid = !inner.is_empty()
            && inner.len() <= MAX_ID_BYTES
            && inner
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'<' && b != b'>');
        is_valid
            .then(|| Self(text.to_owned()))
            .ok_or(ParseMessageIdError)
    }
}

impl fmt::Debug for MessageIdHeader {
    /// Redacted: ids name servers and sometimes people.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MessageIdHeader(<redacted>)")
    }
}

/// The headers of an answer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThreadHeaders {
    /// `In-Reply-To`.
    pub in_reply_to: Option<MessageIdHeader>,
    /// `References`, the oldest first.
    pub references: Vec<MessageIdHeader>,
}

impl ThreadHeaders {
    /// The headers of an answer to the message with this id and these references.
    #[must_use]
    pub fn answering(message_id: Option<&MessageIdHeader>, references: &[MessageIdHeader]) -> Self {
        let Some(id) = message_id else {
            // Without an id of its own there is nothing to refer to.
            return Self::default();
        };
        let mut chain = Vec::with_capacity(references.len() + 1);
        for reference in references.iter().filter(|reference| *reference != id) {
            // Of an id named twice the first place counts.
            if chain.len() < 2 * MAX_REFERENCES && !chain.contains(reference) {
                chain.push(reference.clone());
            } else if chain.len() >= 2 * MAX_REFERENCES {
                chain.remove(1);
                chain.push(reference.clone());
            }
        }
        chain.push(id.clone());
        if chain.len() > MAX_REFERENCES {
            chain.drain(1..=chain.len() - MAX_REFERENCES);
        }
        Self {
            in_reply_to: Some(id.clone()),
            references: chain,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn id(text: &str) -> MessageIdHeader {
        text.parse().unwrap()
    }

    #[test]
    fn ids_cannot_end_their_header() {
        assert_eq!(id(" <a@example.com> ").as_str(), "<a@example.com>");
        for text in [
            "",
            "a@example.com",
            "<>",
            "<a b>",
            "<a\r\nBcc: x@example.com>",
            "<a<b>",
            "<é@example.com>",
            &format!("<{}>", "a".repeat(1000)),
        ] {
            assert!(text.parse::<MessageIdHeader>().is_err(), "{text:?}");
        }
        assert!(!format!("{:?}", id("<a@example.com>")).contains("example"));
    }

    #[test]
    fn a_header_gives_all_its_ids() {
        let ids = MessageIdHeader::parse_all("<a@x>\r\n <b@x> junk <c d> <e@x><f@x> <g");
        let ids = ids.iter().map(MessageIdHeader::as_str).collect::<Vec<_>>();
        assert_eq!(ids, ["<a@x>", "<b@x>", "<e@x>", "<f@x>"]);
    }

    #[test]
    fn an_answer_names_the_messages_before_it() {
        let references = [id("<1@x>"), id("<2@x>"), id("<1@x>")];
        let headers = ThreadHeaders::answering(Some(&id("<3@x>")), &references);
        assert_eq!(headers.in_reply_to, Some(id("<3@x>")));
        assert_eq!(headers.references, [id("<1@x>"), id("<2@x>"), id("<3@x>")]);
        assert_eq!(
            ThreadHeaders::answering(None, &references),
            ThreadHeaders::default()
        );
    }

    proptest! {
        #[test]
        fn a_long_conversation_keeps_its_start_and_its_end(count in 0_usize..300) {
            let references = (0..count).map(|n| id(&format!("<{n}@x>"))).collect::<Vec<_>>();
            let headers = ThreadHeaders::answering(Some(&id("<last@x>")), &references);
            let chain = headers.references;
            prop_assert_eq!(chain.len(), (count + 1).min(MAX_REFERENCES));
            prop_assert_eq!(chain.last().map(MessageIdHeader::as_str), Some("<last@x>"));
            if count > 0 {
                prop_assert_eq!(chain[0].as_str(), "<0@x>");
                prop_assert_eq!(&chain[chain.len() - 2], &references[count - 1]);
            }
        }
    }
}
