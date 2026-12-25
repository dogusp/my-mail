//! What the user saw of an event or a contact when they wished a change, while earlier changes of their own still waited.
//!
//! A change is always compared with what the user saw when they made it. Once an earlier change of theirs was done, the server says
//! something else in the fields that one wrote, and these alone are taken from its answer. Whatever else the answer says was written by
//! somebody else, and the user has not seen it.

use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::Kept;
use crate::stored::{self, StoredError};

const WHAT: &str = "seen";
const FORM: u32 = 1;

/// What the user saw, as text to be handed to the provider's side in place of a plain [`Kept`]. `F` are the fields of what it is about.
#[derive(Clone, PartialEq, Eq)]
pub struct Seen<F> {
    /// What was kept when they made the change.
    pub first: Kept,
    /// What earlier changes of their own made of it since, in their order: of two that wrote the same field the later counts.
    pub own: Vec<OwnFields<F>>,
    /// These fields of [`Self::first`] the user never saw as they are there: somebody wrote them after the user had made it and before its
    /// server was heard.
    pub unseen: Vec<F>,
}

/// Fields the user wrote themselves, and what says them.
#[derive(Clone, PartialEq, Eq)]
pub struct OwnFields<F> {
    /// What was kept when they were written.
    pub answer: Kept,
    /// The fields; the others of the answer say nothing about what the user saw.
    pub fields: Vec<F>,
}

impl<F: fmt::Debug> fmt::Debug for Seen<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let own: Vec<_> = self.own.iter().map(|one| &one.fields).collect();
        formatter
            .debug_struct("Seen")
            .field("own", &own)
            .field("unseen", &self.unseen)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
struct Text<F> {
    first: String,
    own: Vec<OwnText<F>>,
    unseen: Vec<F>,
}

#[derive(Serialize, Deserialize)]
struct OwnText<F> {
    answer: String,
    fields: Vec<F>,
}

impl<F: Clone + PartialEq + Serialize + DeserializeOwned> Seen<F> {
    /// What was kept, and nothing written since.
    #[must_use]
    pub const fn new(first: Kept) -> Self {
        Self {
            first,
            own: Vec::new(),
            unseen: Vec::new(),
        }
    }

    /// What goes with a change. A text that is none of [`Self::to_kept`] is what was kept alone.
    ///
    /// # Errors
    ///
    /// [`StoredError::NewerForm`] when a newer my-mail wrote it.
    pub fn read(kept: &Kept) -> Result<Self, StoredError> {
        let text: Text<F> = match stored::read(WHAT, FORM, kept.as_str()) {
            Ok(text) => text,
            Err(StoredError::Unreadable) => return Ok(Self::new(kept.clone())),
            Err(StoredError::NewerForm) => return Err(StoredError::NewerForm),
        };
        let own = text.own.into_iter().map(|one| OwnFields {
            answer: Kept::new(one.answer),
            fields: one.fields,
        });
        Ok(Self {
            first: Kept::new(text.first),
            own: own.collect(),
            unseen: text.unseen,
        })
    }

    /// As text; what was kept alone when there is nothing else to say.
    ///
    /// # Errors
    ///
    /// None that is known; see [`stored::write`](crate::stored::write).
    pub fn to_kept(&self) -> Result<Kept, StoredError> {
        if self.own.is_empty() && self.unseen.is_empty() {
            return Ok(self.first.clone());
        }
        let own = self.own.iter().map(|one| OwnText {
            answer: one.answer.as_str().to_owned(),
            fields: one.fields.clone(),
        });
        let text = Text {
            first: self.first.as_str().to_owned(),
            own: own.collect(),
            unseen: self.unseen.clone(),
        };
        stored::write(WHAT, FORM, &text).map(Kept::new)
    }

    /// An earlier change of the user's own was done: these fields are from now on what `answer` says. The answers before it stay, also those
    /// about the same fields: each says what the next was made from.
    pub fn wrote(&mut self, answer: &Kept, fields: &[F]) {
        if fields.is_empty() {
            return;
        }
        self.unseen.retain(|field| !fields.contains(field));
        self.own.push(OwnFields {
            answer: answer.clone(),
            fields: fields.to_vec(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ContactField;

    type SeenContact = Seen<ContactField>;

    fn kept(text: &str) -> Kept {
        Kept::new(text.to_owned())
    }

    #[test]
    fn it_is_the_same_after_it_was_stored() {
        let mut seen = SeenContact::new(kept("{\"a\":1}"));
        assert_eq!(seen.to_kept().unwrap(), seen.first);
        assert_eq!(SeenContact::read(&seen.first).unwrap(), seen);
        seen.wrote(&kept("secret"), &[]);
        assert!(seen.own.is_empty());
        seen.unseen = vec![ContactField::Notes, ContactField::Phones];
        seen.wrote(&kept("secret"), &[ContactField::Name, ContactField::Phones]);
        assert_eq!(seen.unseen, [ContactField::Notes]);
        let text = seen.to_kept().unwrap();
        assert_ne!(text, seen.first);
        assert_eq!(SeenContact::read(&text).unwrap(), seen);
        assert!(!format!("{seen:?}").contains("secret"));
    }

    #[test]
    fn every_answer_stays_in_its_order() {
        let mut seen = SeenContact::new(kept("first"));
        seen.wrote(&kept("one"), &[ContactField::Name]);
        seen.wrote(&kept("two"), &[ContactField::Name, ContactField::Notes]);
        let own = seen.own.iter().map(|one| one.answer.as_str());
        assert_eq!(own.collect::<Vec<_>>(), ["one", "two"]);
    }

    #[test]
    fn one_of_a_newer_version_is_no_plain_text() {
        let newer = kept("{\"form\":2,\"what\":\"seen\",\"value\":{}}");
        assert_eq!(SeenContact::read(&newer), Err(StoredError::NewerForm));
    }
}
