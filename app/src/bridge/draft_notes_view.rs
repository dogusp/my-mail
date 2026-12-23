//! What is said over the text of a mail being written (ARCHITECTURE §9.13; DESIGN §3.23, §3.24): that it is
//! from before my-mail stopped, that another device changed it too, that a link wanted to attach a file.
//! Plain Rust, tested without Qt; the notes themselves are kept with the mail (`writing_desk.rs`).

use my_mail_core::Timestamp;

use super::when::Calendar;

/// The notes of one mail.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Notes {
    /// It was open when my-mail stopped, then.
    pub(crate) recovered: Option<Timestamp>,
    /// Another device changed it too.
    pub(crate) other: Option<Changed>,
    /// The link it was opened with wanted to attach a file.
    pub(crate) link: bool,
}

/// When another device changed a draft; none when that is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Changed(pub(crate) Option<Timestamp>);

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_field_names)] // the names of the properties
pub(crate) struct Face {
    pub(crate) recovered_text: String,
    pub(crate) other_version_text: String,
    pub(crate) link_text: &'static str,
}

/// "09:51", "yesterday 09:51", "Monday 09:51".
fn when(calendar: &Calendar, at: Timestamp) -> String {
    match calendar.behind(at) {
        (day, time) if day == "today" => time,
        (day, time) => format!("{day} {time}"),
    }
}

impl Notes {
    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let recovered = |at| {
            let when = when(calendar, at);
            format!("my-mail stopped unexpectedly. This is your text as of {when}.")
        };
        let other = |Changed(at)| {
            let changed = "This draft was also changed on another device";
            match at.map(|at| calendar.behind(at)) {
                None => format!("{changed}."),
                Some((day, time)) if day == "today" => format!("{changed}, at {time}."),
                Some((day, time)) => format!("{changed}, {day} at {time}."),
            }
        };
        Face {
            recovered_text: self.recovered.map_or_else(String::new, recovered),
            other_version_text: self.other.map_or_else(String::new, other),
            link_text: if self.link {
                "The link wanted to attach a file. my-mail doesn't let links do that."
            } else {
                ""
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn at(hours: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + hours * 3_600_000)
    }

    #[test]
    fn each_note_has_its_words() {
        let face = |notes: Notes| notes.face(&calendar(NOW));
        assert_eq!(face(Notes::default()), Face::default());
        for (hours, words) in [
            (-1, "09:00."),
            (-25, "yesterday 09:00."),
            (-73, "Monday 09:00."),
        ] {
            let text = face(Notes {
                recovered: Some(at(hours)),
                ..Notes::default()
            })
            .recovered_text;
            assert_eq!(
                text,
                format!("my-mail stopped unexpectedly. This is your text as of {words}")
            );
        }
        for (when, words) in [
            (None, "."),
            (Some(at(-1)), ", at 09:00."),
            (Some(at(-25)), ", yesterday at 09:00."),
        ] {
            let text = face(Notes {
                other: Some(Changed(when)),
                ..Notes::default()
            })
            .other_version_text;
            let said = "This draft was also changed on another device";
            assert_eq!(text, format!("{said}{words}"));
        }
        let link = face(Notes {
            link: true,
            ..Notes::default()
        });
        assert_eq!(
            link.link_text,
            "The link wanted to attach a file. my-mail doesn't let links do that."
        );
    }
}
