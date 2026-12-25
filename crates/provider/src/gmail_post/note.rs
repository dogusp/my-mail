//! What is stored of a message at Gmail between the steps, as text with a version number.

use std::fmt;

use my_mail_gmail::{Draft, DraftId, HistoryId, MessageId, SendAttempt, ThreadId};
use my_mail_model::{InternetId, ServerId, Timestamp};
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;

/// Where a message stands at Gmail. The store keeps its text ([`AtGmail::to_text`]) and does not look into it.
#[derive(Clone, PartialEq, Eq)]
pub struct AtGmail(pub(super) State);

#[derive(Clone, PartialEq, Eq)]
pub(super) enum State {
    /// A draft was asked for, once for each of these sealings: an answer that was lost can have been for any of them.
    Asked {
        since: HistoryId,
        at: Timestamp,
        named: Vec<InternetId>,
    },
    /// This draft has another text of the mail.
    Draft(Draft),
    /// This draft holds the message.
    Laid(Laid),
    /// It was asked to be sent.
    Handed(Laid),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Laid {
    pub(super) draft: Draft,
    /// Which sealing lies in it.
    pub(super) internet_id: InternetId,
    /// The `Message-ID` as Gmail has it.
    pub(super) header: Option<String>,
    /// Where the mailbox stood before the message was laid there, and when that was. What was sent since is looked through for it:
    /// another device can send the draft from then on, long before we ask for it.
    pub(super) since: (HistoryId, Timestamp),
}

impl Laid {
    /// What is asked for, and looked for afterwards.
    pub(super) fn attempt(&self) -> SendAttempt {
        let (since, at) = self.since;
        SendAttempt {
            draft: self.draft.clone(),
            since,
            at,
            message_id_header: self.header.clone(),
        }
    }
}

impl fmt::Debug for AtGmail {
    /// Without the `Message-ID`, which holds the sender's domain.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self.0 {
            State::Asked { .. } => "asked for",
            State::Draft(_) => "a draft",
            State::Laid(_) => "laid down",
            State::Handed(_) => "handed over",
        };
        write!(formatter, "AtGmail({state})")
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    v: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    internet_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    header: Option<String>,
    /// The sealings a draft was asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    asked: Vec<String>,
    /// The history's number and the moment, of a draft that was asked for or holds the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<(u64, i64)>,
    /// Whether it was asked to be sent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_handed: bool,
}

impl AtGmail {
    /// A draft that holds the user's text by now, and not the sealed message: its number and its message's, as they were last seen.
    /// `None` when these are no ids of Gmail's.
    #[must_use]
    pub fn draft(draft: &str, message: &ServerId) -> Option<Self> {
        Some(Self(State::Draft(Draft {
            id: DraftId::new(draft)?,
            message_id: MessageId::new(message.as_str())?,
            thread_id: None,
        })))
    }

    /// The number of its draft, once it has one.
    #[must_use]
    pub fn draft_id(&self) -> Option<&str> {
        match &self.0 {
            State::Asked { .. } => None,
            State::Draft(draft) => Some(draft.id.as_str()),
            State::Laid(laid) | State::Handed(laid) => Some(laid.draft.id.as_str()),
        }
    }

    /// Whether it may have been sent.
    #[must_use]
    pub const fn was_handed_over(&self) -> bool {
        matches!(self.0, State::Handed(_))
    }

    /// As text for the store.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut written = Written {
            v: VERSION,
            draft: None,
            message: None,
            thread: None,
            internet_id: None,
            header: None,
            asked: Vec::new(),
            since: None,
            is_handed: self.was_handed_over(),
        };
        let draft = match &self.0 {
            State::Asked { since, at, named } => {
                written.asked = named.iter().map(|id| id.as_str().to_owned()).collect();
                written.since = Some((since.get(), at.unix_millis()));
                None
            }
            State::Draft(draft) => Some(draft),
            State::Laid(laid) | State::Handed(laid) => {
                let (since, at) = laid.since;
                written.since = Some((since.get(), at.unix_millis()));
                written.internet_id = Some(laid.internet_id.as_str().to_owned());
                written.header.clone_from(&laid.header);
                Some(&laid.draft)
            }
        };
        if let Some(draft) = draft {
            written.draft = Some(draft.id.as_str().to_owned());
            written.message = Some(draft.message_id.as_str().to_owned());
            written.thread = draft.thread_id.as_ref().map(|id| id.as_str().to_owned());
        }
        // Numbers and strings alone: it cannot fail, and an empty text is read as damaged.
        serde_json::to_string(&written).unwrap_or_default()
    }

    /// From the store. `None` when it is damaged or a newer my-mail wrote it: then nobody knows what lies at Gmail.
    #[must_use]
    pub fn from_text(text: &str) -> Option<Self> {
        let written: Written = serde_json::from_str(text).ok()?;
        if written.v != VERSION {
            return None;
        }
        let since = written
            .since
            .map(|(since, at)| (HistoryId::new(since), Timestamp::from_unix_millis(at)));
        let Some(draft) = written.draft else {
            let (since, at) = since?;
            let named: Option<Vec<InternetId>> =
                written.asked.iter().map(|id| InternetId::new(id)).collect();
            let named = named.filter(|named| !named.is_empty())?;
            let is_bare = written.message.is_none() && written.internet_id.is_none();
            return (is_bare && !written.is_handed).then_some(Self(State::Asked {
                since,
                at,
                named,
            }));
        };
        if !written.asked.is_empty() {
            return None;
        }
        let thread_id = match written.thread {
            Some(id) => Some(ThreadId::new(&id)?),
            None => None,
        };
        let draft = Draft {
            id: DraftId::new(&draft)?,
            message_id: MessageId::new(&written.message?)?,
            thread_id,
        };
        let Some(internet_id) = written.internet_id else {
            return (since.is_none() && !written.is_handed).then_some(Self(State::Draft(draft)));
        };
        let laid = Laid {
            draft,
            internet_id: InternetId::new(&internet_id)?,
            header: written.header,
            since: since?,
        };
        Some(Self(if written.is_handed {
            State::Handed(laid)
        } else {
            State::Laid(laid)
        }))
    }
}
