//! What is looked at before a message is sent (DESIGN §3.2, "Sending").

use my_mail_model::MAX_RECIPIENTS;

use crate::draft::Draft;

/// A recipient field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// To.
    To,
    /// Cc.
    Cc,
    /// Bcc.
    Bcc,
}

/// Why a message cannot be sent as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    /// It goes to nobody.
    NoRecipient,
    /// An entry is no address: the first one, by its place in its field.
    InvalidRecipient {
        /// The field.
        field: Field,
        /// Its place in [`entries`](crate::RecipientList::entries).
        index: usize,
    },
    /// It goes to more people than a server takes ([`MAX_RECIPIENTS`], Exchange Online's most).
    TooManyRecipients {
        /// How many.
        count: usize,
    },
}

/// Something the user may have forgotten. The message can be sent all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    /// It has no subject. DESIGN sends it without asking and says so afterwards.
    NoSubject,
    /// The text speaks of a file and there is none.
    NoAttachment,
}

/// What was found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Checked {
    /// What has to be put right first, in the order it is shown.
    pub blockers: Vec<Blocker>,
    /// What to ask about or mention.
    pub warnings: Vec<Warning>,
}

/// The words that speak of an attached file.
///
/// They are compared without regard to case and as whole words; one with a space in it is a phrase
/// and matches over a line break too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentWords {
    words: Vec<Vec<String>>,
}

impl AttachmentWords {
    /// The English ones.
    #[must_use]
    pub fn english() -> Self {
        Self { words: Vec::new() }.with([
            "attached",
            "attachment",
            "attachments",
            "attaching",
            "enclosed",
        ])
    }

    /// These and `more`: other languages, or words of the user's own.
    #[must_use]
    pub fn with<'a>(mut self, more: impl IntoIterator<Item = &'a str>) -> Self {
        for phrase in more {
            let words = words(phrase).collect::<Vec<_>>();
            if !words.is_empty() && !self.words.contains(&words) {
                self.words.push(words);
            }
        }
        self
    }

    /// Whether `text` has one of them.
    fn are_in(&self, text: &str) -> bool {
        let text = words(text).collect::<Vec<_>>();
        self.words
            .iter()
            .any(|phrase| text.windows(phrase.len()).any(|part| part == phrase))
    }
}

/// The words of a text, in lower case.
fn words(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// Looks at `draft` before it is sent.
///
/// Only what the user wrote is searched for words about files: not the signature, not the quote,
/// not lines the user quoted in the text. The subject counts in a new message; in an answer it is
/// the other's.
#[must_use]
pub fn check(draft: &Draft, words: &AttachmentWords) -> Checked {
    let mut checked = Checked::default();
    let fields = [
        (Field::To, &draft.to),
        (Field::Cc, &draft.cc),
        (Field::Bcc, &draft.bcc),
    ];
    let invalid = fields.iter().find_map(|(field, list)| {
        let index = list
            .entries()
            .iter()
            .position(|entry| entry.recipient().is_none())?;
        Some(Blocker::InvalidRecipient {
            field: *field,
            index,
        })
    });
    if fields.iter().all(|(_, list)| list.is_empty()) {
        checked.blockers.push(Blocker::NoRecipient);
    }
    checked.blockers.extend(invalid);
    let count = draft.envelope().len();
    if count > MAX_RECIPIENTS {
        checked.blockers.push(Blocker::TooManyRecipients { count });
    }
    if draft.subject.is_empty() {
        checked.warnings.push(Warning::NoSubject);
    }
    if draft.attachments.is_empty() && speaks_of_a_file(draft, words) {
        checked.warnings.push(Warning::NoAttachment);
    }
    checked
}

fn speaks_of_a_file(draft: &Draft, words: &AttachmentWords) -> bool {
    let own_lines = draft
        .written
        .text()
        .lines()
        .filter(|line| !line.starts_with('>'))
        .collect::<Vec<_>>()
        .join("\n");
    words.are_in(&own_lines) || (draft.answering.is_none() && words.are_in(draft.subject.as_str()))
}
