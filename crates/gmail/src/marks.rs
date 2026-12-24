//! What the user does with messages: labels on and off, the bin and back.
//!
//! Everything here sets a state, so it may be repeated and settles by itself after a lost answer.
//! Nothing deletes for good: that needs a wider permission than my-mail asks for.

use std::sync::Arc;

use serde_json::json;

use crate::GmailEndpoint;
use crate::client::{Call, GmailClient, Partly, Repeat};
use crate::error::{ErrorKind, GmailError};
use crate::ids::{LabelId, MessageId, SystemLabel};
use crate::multipart::BatchRequest;
use crate::tokens::AccessTokens;

/// The most messages in one `batchModify`, and the most labels put on or taken off at once.
const MAX_IDS: usize = 1_000;
const MAX_LABELS: usize = 100;
/// Up to so many messages are changed one by one (5 units each, and each one's fate is known); from
/// there on `batchModify` is the cheaper one (50 for up to a thousand).
const ONE_BY_ONE: usize = 10;

/// Labels to put on messages and to take off them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelChange {
    add: Vec<LabelId>,
    remove: Vec<LabelId>,
}

impl LabelChange {
    /// Puts `add` on and takes `remove` off.
    ///
    /// # Errors
    ///
    /// [`GmailError::InvalidInput`] when there is nothing to do, a label is on both sides, there
    /// are more than a hundred on one, or one is Gmail's alone to set (Sent, Drafts).
    pub fn new(
        add: impl IntoIterator<Item = LabelId>,
        remove: impl IntoIterator<Item = LabelId>,
    ) -> Result<Self, GmailError> {
        let once = |labels: &mut dyn Iterator<Item = LabelId>| {
            let mut all: Vec<LabelId> = labels.collect();
            all.sort();
            all.dedup();
            all
        };
        let add = once(&mut add.into_iter());
        let remove = once(&mut remove.into_iter());
        if add.is_empty() && remove.is_empty() {
            return Err(GmailError::InvalidInput("no label is to be changed"));
        }
        if add.len() > MAX_LABELS || remove.len() > MAX_LABELS {
            return Err(GmailError::InvalidInput("too many labels at once"));
        }
        if add.iter().any(|label| remove.contains(label)) {
            return Err(GmailError::InvalidInput(
                "a label is to be put on and taken off",
            ));
        }
        if add
            .iter()
            .chain(&remove)
            .filter_map(LabelId::system)
            .any(|label| !label.can_be_changed())
        {
            return Err(GmailError::InvalidInput(
                "only Gmail puts this label on a message",
            ));
        }
        Ok(Self { add, remove })
    }

    fn one(label: SystemLabel, on: bool) -> Self {
        let label = vec![label.id()];
        if on {
            Self {
                add: label,
                remove: Vec::new(),
            }
        } else {
            Self {
                add: Vec::new(),
                remove: label,
            }
        }
    }

    /// Marks as read, or as unread.
    #[must_use]
    pub fn read(is_read: bool) -> Self {
        Self::one(SystemLabel::Unread, !is_read)
    }

    /// Gives a star, or takes it away.
    #[must_use]
    pub fn starred(is_starred: bool) -> Self {
        Self::one(SystemLabel::Starred, is_starred)
    }

    /// Takes messages out of the inbox and leaves them in All mail.
    #[must_use]
    pub fn archive() -> Self {
        Self::one(SystemLabel::Inbox, false)
    }

    /// Reports as spam, or says that it is none and puts it back into the inbox.
    #[must_use]
    pub fn spam(is_spam: bool) -> Self {
        let (spam, inbox) = (vec![SystemLabel::Spam.id()], vec![SystemLabel::Inbox.id()]);
        if is_spam {
            Self {
                add: spam,
                remove: inbox,
            }
        } else {
            Self {
                add: inbox,
                remove: spam,
            }
        }
    }

    /// The labels put on.
    #[must_use]
    pub fn added(&self) -> &[LabelId] {
        &self.add
    }

    /// The labels taken off.
    #[must_use]
    pub fn removed(&self) -> &[LabelId] {
        &self.remove
    }

    /// What undoes it, for messages that had none of the labels put on and all those taken off.
    #[must_use]
    pub fn undone(&self) -> Self {
        Self {
            add: self.remove.clone(),
            remove: self.add.clone(),
        }
    }

    fn json(&self) -> serde_json::Value {
        let mut body = json!({});
        if !self.add.is_empty() {
            body["addLabelIds"] = json!(LabelId::texts(&self.add));
        }
        if !self.remove.is_empty() {
            body["removeLabelIds"] = json!(LabelId::texts(&self.remove));
        }
        body
    }
}

/// What became of one message.
#[derive(Debug)]
pub enum Marked {
    /// It is as asked.
    Done,
    /// It is gone.
    Gone,
    /// It failed; the others may not have. One failure can be that of many messages. After a lost
    /// connection it may have been done all the same; asking again is harmless.
    Failed(Arc<GmailError>),
}

/// Whether a failure of a request about many messages can be that of one among them.
fn may_be_of_one(error: &GmailError) -> bool {
    match error.kind() {
        ErrorKind::ServiceUnavailable => {
            error.service_error().is_some() && error.retry_after().is_none()
        }
        ErrorKind::AccessDenied | ErrorKind::NotFound => true,
        _ => matches!(error, GmailError::Rejected(_)),
    }
}

/// Gives every message its fate. A failure is an error only while nothing was changed: after that
/// the messages it struck, and those never asked about, are told one by one.
fn told(
    marked: Vec<Option<Marked>>,
    stopped: Option<GmailError>,
) -> Result<Vec<Marked>, GmailError> {
    let Some(error) = stopped else {
        return Ok(marked.into_iter().flatten().collect());
    };
    if marked.iter().all(Option::is_none) {
        return Err(error);
    }
    let error = Arc::new(error);
    Ok(marked
        .into_iter()
        .map(|marked| marked.unwrap_or_else(|| Marked::Failed(Arc::clone(&error))))
        .collect())
}

impl<T: AccessTokens> GmailClient<T> {
    /// Changes the labels of messages, and says for each what became of it. Five quota units a
    /// message up to ten; more go by the thousand for fifty, and share one fate: Google's page
    /// promises nothing about a message among them that is gone, so there `Done` says only that
    /// Gmail took the request. The history tells the rest.
    ///
    /// # Errors
    ///
    /// A failure before anything was changed. One that comes later is told for each message it
    /// struck ([`Marked::Failed`]), so that those already changed are not taken for unchanged.
    /// Repeating the whole is harmless.
    pub async fn change_labels(
        &self,
        ids: &[MessageId],
        change: &LabelChange,
    ) -> Result<Vec<Marked>, GmailError> {
        let one_by_one = change.json();
        if ids.len() <= ONE_BY_ONE {
            let (marked, stopped) = self.each(ids, "modify", 5, Some(&one_by_one)).await;
            return told(marked, stopped);
        }
        let mut marked: Vec<Option<Marked>> = Vec::with_capacity(ids.len());
        let mut stopped = None;
        for chunk in ids.chunks(MAX_IDS) {
            let mut body = change.json();
            body["ids"] = json!(chunk.iter().map(MessageId::as_str).collect::<Vec<_>>());
            let url = self.me(["messages", "batchModify"]);
            let sent = self
                .done(&Call::post(url, Repeat::Harmless, 50).json(&body))
                .await;
            match sent {
                Ok(()) => marked.extend(chunk.iter().map(|_| Some(Marked::Done))),
                // One message may have failed all of them: only then is each asked for itself.
                Err(error) if may_be_of_one(&error) => {
                    let (each, failed) = self.each(chunk, "modify", 5, Some(&one_by_one)).await;
                    marked.extend(each);
                    stopped = failed;
                }
                Err(error) => stopped = Some(error),
            }
            if stopped.is_some() {
                break;
            }
        }
        marked.resize_with(ids.len(), || None);
        told(marked, stopped)
    }

    /// Moves messages into the bin, where Gmail deletes them after 30 days. Twenty quota units
    /// each.
    ///
    /// # Errors
    ///
    /// As [`GmailClient::change_labels`].
    pub async fn trash(&self, ids: &[MessageId]) -> Result<Vec<Marked>, GmailError> {
        let (marked, stopped) = self.each(ids, "trash", 20, None).await;
        told(marked, stopped)
    }

    /// Takes messages out of the bin. Five quota units each. Whether the label Inbox comes back
    /// with it, no page says: set it after this when it had one.
    ///
    /// # Errors
    ///
    /// As [`GmailClient::change_labels`].
    pub async fn untrash(&self, ids: &[MessageId]) -> Result<Vec<Marked>, GmailError> {
        let (marked, stopped) = self.each(ids, "untrash", 5, None).await;
        told(marked, stopped)
    }

    async fn each(
        &self,
        ids: &[MessageId],
        what: &str,
        units: u32,
        body: Option<&serde_json::Value>,
    ) -> (Vec<Option<Marked>>, Option<GmailError>) {
        let requests: Vec<BatchRequest> = ids
            .iter()
            .map(|id| BatchRequest {
                method: "POST",
                path: GmailEndpoint::path_in_batch(&self.me(["messages", id.as_str(), what])),
                json: body.map(ToString::to_string),
            })
            .collect();
        let Partly { answers, stopped } = self.batch_partly(&requests, units).await;
        let marked = answers
            .into_iter()
            .map(|answer| {
                Some(match answer? {
                    Ok(_) => Marked::Done,
                    Err(error) if error.is_not_found() => Marked::Gone,
                    Err(error) => Marked::Failed(Arc::new(error)),
                })
            })
            .collect();
        (marked, stopped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(text: &str) -> LabelId {
        LabelId::new(text).unwrap()
    }

    #[test]
    fn a_change_is_checked() {
        let change = LabelChange::new([label("b"), label("a"), label("b")], [label("c")]).unwrap();
        assert_eq!(change.added(), [label("a"), label("b")]);
        assert_eq!(
            change.json(),
            json!({"addLabelIds": ["a", "b"], "removeLabelIds": ["c"]})
        );
        assert_eq!(change.undone().undone(), change);
        let many = |count: usize| (0..count).map(|n| label(&format!("l{n}")));
        assert!(LabelChange::new(many(100), []).is_ok());
        for bad in [
            LabelChange::new([], []),
            LabelChange::new([label("a")], [label("a")]),
            LabelChange::new(many(101), []),
            LabelChange::new([SystemLabel::Sent.id()], []),
            LabelChange::new([], [SystemLabel::Draft.id()]),
        ] {
            assert!(matches!(bad, Err(GmailError::InvalidInput(_))));
        }
    }

    #[test]
    fn the_usual_changes_are_right() {
        assert_eq!(
            LabelChange::read(true).json(),
            json!({"removeLabelIds": ["UNREAD"]})
        );
        assert_eq!(
            LabelChange::read(false).json(),
            json!({"addLabelIds": ["UNREAD"]})
        );
        assert_eq!(
            LabelChange::starred(true).json(),
            json!({"addLabelIds": ["STARRED"]})
        );
        assert_eq!(LabelChange::archive().removed(), [SystemLabel::Inbox.id()]);
        assert_eq!(LabelChange::spam(true).undone(), LabelChange::spam(false));
    }
}
