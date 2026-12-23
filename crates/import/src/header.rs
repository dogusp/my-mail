//! What the header of a message says that matters here: when it is from, its number, and what the program that saved
//! it wrote on top.
//!
//! Thunderbird and Google Takeout put fields of their own before those of the message. **Only there are they
//! believed**: anybody can write `X-Mozilla-Status: 0008` into a mail he sends, and it would vanish on the way.

use my_mail_compose::MessageIdHeader;
use my_mail_mime::{Mime, decode_header_text};
use my_mail_model::Timestamp;

use crate::damage::known_field;
use crate::found::{Labels, State};
use crate::labels::{self, Sense};

/// Fields that stand on top, in lower case.
const ON_TOP: [&str; 4] = ["x-account-key", "x-uidl", "x-gm-thrid", "x-gmail-labels"];
const MOZILLA: &str = "x-mozilla-";

/// Thunderbird's marks in `X-Mozilla-Status`.
const READ: u32 = 0x0001;
const REPLIED: u32 = 0x0002;
const MARKED: u32 = 0x0004;
const EXPUNGED: u32 = 0x0008;
/// In `X-Mozilla-Status2`: deleted on the server.
const DELETED_THERE: u32 = 0x0020_0000;

/// What the program that saved a message wrote about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    pub(crate) state: State,
    /// It was deleted, only not taken out of the file.
    pub(crate) is_deleted: bool,
    /// Gmail's labels.
    pub(crate) labels: Vec<String>,
    /// What they mean.
    pub(crate) sense: Sense,
}

/// Every field: its name in lower case and its value, as it is written.
pub(crate) fn fields(header: &[u8]) -> impl Iterator<Item = (String, &[u8])> {
    let mut rest = header;
    std::iter::from_fn(move || {
        let mut end = 0;
        loop {
            let line = rest
                .get(end..)?
                .split_inclusive(|byte| *byte == b'\n')
                .next();
            let Some(line) = line else { break };
            // The first line is part of it whatever it begins with; after it only those that go on with it.
            if end > 0 && !line.starts_with(b" ") && !line.starts_with(b"\t") {
                break;
            }
            end += line.len();
        }
        let (field, after) = rest.split_at(end);
        rest = after;
        if field.trim_ascii().is_empty() {
            return None;
        }
        let colon = field.iter().position(|byte| *byte == b':');
        let (name, value) = field.split_at(colon.unwrap_or(0));
        let name = String::from_utf8_lossy(name).trim().to_ascii_lowercase();
        Some((name, value.get(1..).unwrap_or_default()))
    })
}

fn number(value: &[u8]) -> u32 {
    let text = std::str::from_utf8(value).unwrap_or_default();
    u32::from_str_radix(text.trim(), 16).unwrap_or(0)
}

impl Marks {
    pub(crate) fn read(header: &[u8], answers: &Labels) -> Self {
        let mut marks = Self::default();
        let mut is_on_top = true;
        for (name, value) in fields(header) {
            is_on_top &= name.starts_with(MOZILLA) || ON_TOP.contains(&name.as_str());
            match name.as_str() {
                "x-mozilla-status" if is_on_top => {
                    let status = number(value);
                    marks.state = State {
                        is_read: status & READ != 0,
                        is_flagged: status & MARKED != 0,
                        is_answered: status & REPLIED != 0,
                        is_draft: false,
                    };
                    marks.is_deleted |= status & EXPUNGED != 0;
                }
                "x-mozilla-status2" if is_on_top => {
                    marks.is_deleted |= number(value) & DELETED_THERE != 0;
                }
                "x-gmail-labels" if is_on_top => {
                    marks.labels = labels::split(&decode_header_text(value));
                    marks.sense = labels::understand(&marks.labels, answers);
                    marks.state = marks.sense.state;
                }
                _ => {}
            }
        }
        marks
    }

    /// The marks of mutt, Pine and Dovecot in an mbox file: at the end of the header, where these programs put them, and
    /// only if no other program has written its own on top. A sender can put them there too, so nothing that matters
    /// is taken from them: read, flagged, answered. Whether it is a draft is not.
    pub(crate) fn read_at_the_end(&mut self, header: &[u8]) {
        let is_written = |name: &str| {
            let own = [
                "status",
                "x-status",
                "x-keywords",
                "x-uid",
                "content-length",
                "lines",
            ];
            own.contains(&name)
        };
        let has_top = fields(header)
            .next()
            .is_some_and(|(name, _)| name.starts_with(MOZILLA) || ON_TOP.contains(&name.as_str()));
        if has_top {
            return;
        }
        let mut last = Vec::new();
        for (name, value) in fields(header) {
            if is_written(&name) {
                last.push((name, value));
            } else {
                last.clear();
            }
        }
        for (name, value) in last {
            match name.as_str() {
                "status" => self.state.is_read |= value.contains(&b'R'),
                "x-status" => {
                    self.state.is_flagged |= value.contains(&b'F');
                    self.state.is_answered |= value.contains(&b'A');
                }
                _ => {}
            }
        }
    }
}

/// What the message says itself.
#[derive(Debug, Default)]
pub(crate) struct Own {
    /// When it came: the time of the last server.
    came: Option<Timestamp>,
    sent: Option<Timestamp>,
    pub(crate) number: Option<MessageIdHeader>,
}

impl Own {
    pub(crate) fn read(header: Vec<u8>) -> Self {
        let Ok(mime) = Mime::read(header) else {
            return Self::default();
        };
        let message = mime.message();
        Self {
            came: message.received_at(),
            sent: message.date(),
            number: message.message_id(),
        }
    }

    pub(crate) fn date(&self) -> Option<Timestamp> {
        self.came.or(self.sent)
    }
}

/// Whether a text begins like the header of a message, and not just with any word with a colon behind it.
pub(crate) fn begins_like_mail(mut header: &[u8]) -> bool {
    // UUCP puts lines of its own there.
    while header.starts_with(b">From ") || header.starts_with(b"From ") {
        let end = header.iter().position(|byte| *byte == b'\n');
        header = &header[end.map_or(header.len(), |end| end + 1)..];
    }
    let is_field =
        |name: &str| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_graphic());
    fields(header)
        .next()
        .is_some_and(|(name, _)| is_field(&name))
        && fields(header).any(|(name, _)| known_field(&name).is_some())
}

/// Whether this can be the header of a message.
pub(crate) fn is_mail(header: &[u8]) -> bool {
    begins_like_mail(header) && Mime::read(header.to_vec()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(header: &[u8]) -> Marks {
        Marks::read(header, &Labels::default())
    }

    #[test]
    fn thunderbirds_marks() {
        let of = |status: &str| read(status.as_bytes());
        let marks = of(
            "X-Account-Key: account1\r\nX-UIDL: 7\r\nX-Mozilla-Status: 0007\r\n\
             X-Mozilla-Status2: 00000000\r\nX-Mozilla-Keys:     \r\nFrom: a@example.com\r\n\r\n",
        );
        assert_eq!(
            marks.state,
            State {
                is_read: true,
                is_flagged: true,
                is_answered: true,
                is_draft: false
            }
        );
        assert!(!marks.is_deleted);
        assert_eq!(of("X-Mozilla-Status: 0000\n").state, State::default());
        assert!(of("X-Mozilla-Status: 0009\n").is_deleted);
        assert!(of("X-Mozilla-Status: 0001\nX-Mozilla-Status2: 00200000\n").is_deleted);
        assert!(!of("X-Mozilla-Status: zzzz\n").is_deleted);
    }

    #[test]
    fn marks_below_the_top_are_the_senders() {
        for header in [
            "From: a@example.com\nX-Mozilla-Status: 0008\n",
            "Received: x\nX-Mozilla-Status2: 00200000\n",
            "Subject: x\nX-Gmail-Labels: Trash\n",
            "no field\nX-Mozilla-Status: 0008\n",
        ] {
            assert_eq!(read(header.as_bytes()), Marks::default(), "{header}");
        }
        // Behind the header there is only text.
        let text = read(b"\nX-Mozilla-Status: 0008\n");
        assert_eq!(text, Marks::default());
    }

    #[test]
    fn marks_at_the_end_are_those_of_a_program() {
        let of = |header: &str| {
            let mut marks = read(header.as_bytes());
            marks.read_at_the_end(header.as_bytes());
            let state = marks.state;
            assert!(!state.is_draft, "{header}");
            [state.is_read, state.is_flagged, state.is_answered]
        };
        assert_eq!(
            of("From: a\nStatus: RO\nX-Status: TFA\nLines: 3\n"),
            [true; 3]
        );
        assert_eq!(
            of("From: a\nX-Status: A\nContent-Length: 3\n"),
            [false, false, true]
        );
        // The sender's own: before other fields, or below what the program that saved it wrote.
        assert_eq!(of("Status: RO\nX-Status: TFA\nFrom: a\n"), [false; 3]);
        assert_eq!(
            of("X-Mozilla-Status: 0000\nFrom: a\nStatus: RO\n"),
            [false; 3]
        );
        assert_eq!(
            of("X-Gmail-Labels: Unread\nFrom: a\nX-Status: FA\n"),
            [false; 3]
        );
    }

    #[test]
    fn a_text_is_told_from_a_header() {
        for header in [
            "Subject: x\n",
            ">From x remote from y\nDate: x\n",
            "X: 1\nto: a\n",
        ] {
            assert!(begins_like_mail(header.as_bytes()), "{header}");
        }
        for text in [
            "",
            "\n",
            ">From x",
            "more of the text\nSubject: x\n",
            "Note: this\n",
            "a b: c\nTo: x\n",
        ] {
            assert!(!begins_like_mail(text.as_bytes()), "{text}");
        }
    }

    #[test]
    fn gmails_labels_are_decoded_and_unfolded() {
        let marks = read(
            b"X-GM-THRID: 1\r\nX-Gmail-Labels: =?UTF-8?Q?B=C3=BCro/Reisen,?=\r\n =?UTF-8?Q?Starred?=\r\nFrom: a\r\n",
        );
        assert_eq!(marks.labels, ["Büro/Reisen", "Starred"]);
        assert!(marks.state.is_read && marks.state.is_flagged);
    }

    #[test]
    fn a_message_says_when_it_came_or_was_sent() {
        let of = |header: &str| Own::read(header.as_bytes().to_vec());
        let date = |header| of(header).date().map(|date| date.unix_millis() / 1000);
        let both = "Received: by a; Mon, 3 Mar 2014 10:12:00 +0000\r\n\
             Received: by b; Mon, 3 Mar 2014 09:00:00 +0000\r\nDate: Sun, 2 Mar 2014 10:12:00 +0000\r\n\
             Message-ID: <1@example.com>\r\n\r\n";
        assert_eq!(date(both), Some(1_393_841_520));
        let number = of(both).number;
        assert_eq!(
            number.as_ref().map(MessageIdHeader::as_str),
            Some("<1@example.com>")
        );
        assert_eq!(
            date("Received: by a\nDate: Sun, 2 Mar 2014 10:12:00 +0000\n"),
            Some(1_393_755_120)
        );
        assert_eq!(date("Subject: x\n"), None);
        assert_eq!(date("no header"), None);
    }

    #[test]
    fn not_every_text_is_mail() {
        assert!(is_mail(b"Subject: x\n\ntext"));
        assert!(is_mail(b"X-A: 1\r\nfrom: a\r\n\r\n"));
        assert!(!is_mail(b"title: x\n"));
        assert!(!is_mail(b"%PDF-1.7\nSubject: x\n"));
        assert!(!is_mail(b"Dear Alex: x\nSubject: x\n"));
        assert!(!is_mail(b"\nSubject: x\n"));
        assert!(!is_mail(b""));
        assert!(!is_mail(b"\xff\xfeS\0u\0b\0"));
    }
}
