//! What is looked at before a message is sent (DESIGN §3.2, "Sending").

use std::fmt;

use my_mail_model::MAX_RECIPIENTS;

use crate::draft::Draft;
use crate::original::AnswerKind;
use crate::recipient::RecipientEntry;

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

/// Something the user may have forgotten, which the interface asks about before it sends. The
/// message can be sent all the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// It has no subject: "Add a subject" or "Send anyway".
    NoSubject,
    /// The text speaks of a file and there is none.
    NoAttachment(Mention),
}

/// Where the words are that speak of a file, for underlining them.
///
/// The editor counts positions its own way, so this says which words to look for in it (whole words,
/// in any case) and how many of the same come before them.
#[derive(Clone, PartialEq, Eq)]
pub struct Mention {
    /// The words in lower case, with one space between them; in the text there can be more, or a
    /// line break.
    pub phrase: String,
    /// How many times the same words stand before these, quotes in the text included.
    pub occurrence: usize,
    /// Whether they are in the subject rather than in the text.
    pub is_in_subject: bool,
}

impl fmt::Debug for Mention {
    /// Without the words: they can be the user's own.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Mention")
            .field("occurrence", &self.occurrence)
            .field("is_in_subject", &self.is_in_subject)
            .finish_non_exhaustive()
    }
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

    /// The first of them in `lines` that is not in a quoted one.
    fn first_in(&self, lines: &[(String, bool)], is_in_subject: bool) -> Option<Mention> {
        let text = lines
            .iter()
            .flat_map(|(line, is_quoted)| words(line).map(move |word| (word, *is_quoted)))
            .collect::<Vec<_>>();
        let is_at = |phrase: &[String], start: usize| {
            text.get(start..start + phrase.len())
                .is_some_and(|part| part.iter().map(|(word, _)| word).eq(phrase))
        };
        let is_own = |start: usize, len: usize| text[start..start + len].iter().all(|word| !word.1);
        let (start, phrase) = (0..text.len()).find_map(|start| {
            let phrase = self
                .words
                .iter()
                .find(|phrase| is_at(phrase, start) && is_own(start, phrase.len()))?;
            Some((start, phrase))
        })?;
        Some(Mention {
            phrase: phrase.join(" "),
            occurrence: (0..start).filter(|before| is_at(phrase, *before)).count(),
            is_in_subject,
        })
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
            .position(|entry| matches!(entry, RecipientEntry::Invalid(_)))?;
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
    // A picture in the text, such as the logo in a signature, is not the file meant.
    let has_file = draft
        .attachments
        .iter()
        .any(|attachment| attachment.content_id.is_none());
    if !has_file && let Some(mention) = mention_of_a_file(draft, words) {
        checked.warnings.push(Warning::NoAttachment(mention));
    }
    checked
}

fn mention_of_a_file(draft: &Draft, words: &AttachmentWords) -> Option<Mention> {
    words.first_in(&draft.written.lines(), false).or_else(|| {
        let subject = (draft.subject.to_string(), false);
        let is_own = draft.answering.is_none();
        is_own.then(|| words.first_in(&[subject], true)).flatten()
    })
}

/// From how many people on an answer says how many it goes to (DESIGN §3.2, "Sending").
pub const MANY_PEOPLE: usize = 20;

/// How many people an answer goes to, when they are [`MANY_PEOPLE`] or more in To and Cc: "This goes
/// to 24 people." It is said while the user writes and is no question on sending. The interface
/// offers beside it to answer only those that
/// [`answer_recipients`](crate::Original::answer_recipients) gives for a [`Reply`](AnswerKind::Reply).
#[must_use]
pub fn large_audience(draft: &Draft) -> Option<usize> {
    let kind = draft.answering.as_ref()?.kind;
    let envelope = draft.envelope();
    let count = envelope.to.len() + envelope.cc.len();
    (kind != AnswerKind::Forward && count >= MANY_PEOPLE).then_some(count)
}
