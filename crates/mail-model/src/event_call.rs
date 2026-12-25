//! One thing to be written to a calendar, as one value: it is stored before the first call, and **the same value handed in
//! again is the same call**. Whatever went wrong, doing it again makes nothing twice.
//!
//! Beside the call stands the [`Kept`](crate::Kept) text of the event **as the user saw it** when they made the change: what
//! somebody else changed since is told from it, and an answer that was lost is settled with it. So it is copied when the call
//! is stored, and what a later round brings does not touch it. A call that waits for another one to the same event gets the
//! kept text that one ends with ([`EventSaved::news`](crate::EventSaved::news)).

use serde::{Deserialize, Serialize};

use crate::{
    CameByMail, EmailAddress, EventDraft, EventWish, NewItemKey, OccurrenceKey, RemoteId, Reply,
    TakenBy, Telling, Timestamp, WholeLosses,
};

/// Something to be written to a calendar. `Debug` shows none of the words in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventCall {
    /// The calendar.
    pub calendar: RemoteId,
    /// What is to be done.
    pub work: EventWork,
    /// Whether people hear of it.
    pub telling: Telling,
    /// When the user asked for it. It is written into files as the time of the change, so that the second call writes the
    /// same file as the first.
    pub at: Timestamp,
}

/// Which event a call is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSeen {
    /// Its id: that of the event whose kept text goes with the call. For one occurrence that is only counted out this is
    /// the series.
    pub id: RemoteId,
    /// Which occurrence; `None` for a single event and for the series as a whole.
    pub occurrence: Option<OccurrenceKey>,
}

/// What is to be done with an event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventWork {
    /// Make it.
    Create {
        /// What it is made under.
        key: NewItemKey,
        /// What it says.
        draft: Box<EventDraft>,
    },
    /// Change it.
    Change {
        /// Which one.
        seen: EventSeen,
        /// To what.
        wish: Box<EventWish>,
        /// What it may take from a series, as the user was shown it ([`WholeLosses`]). When something else would go by the time it is made,
        /// nothing is written ([`EventOutcome::WouldLose`](crate::EventOutcome::WouldLose)).
        #[serde(default, skip_serializing_if = "is_nothing")]
        loses: Box<WholeLosses>,
    },
    /// Answer an invitation.
    Answer {
        /// Which one.
        seen: EventSeen,
        /// What to say.
        reply: Reply,
    },
    /// Delete it: the user's own meeting is called off, somebody else's leaves the calendar.
    Delete {
        /// Which one.
        seen: EventSeen,
        /// A few words to those who were invited; empty for none.
        note: String,
    },
    /// Change this occurrence and all later ones: the series ends before it, and a new one begins there. The kept text that
    /// goes with it is that of the plan ([`CutPlan::kept`](crate::CutPlan::kept)), not that of the event.
    Cut {
        /// The series, and the first occurrence of the new one.
        seen: EventSeen,
        /// What the new one is to be otherwise. A time is that of its first occurrence, and a number of times counts from
        /// there.
        wish: Box<EventWish>,
        /// What the new one is made under.
        key: NewItemKey,
    },
    /// Delete this occurrence and all later ones: the series ends before it. Its kept text is that of the plan, as with
    /// [`Self::Cut`].
    End {
        /// The series, and the first occurrence that is to go.
        seen: EventSeen,
    },
    /// Write down what a mail about a meeting says: an invitation with the user's answer, the organiser's change or cancellation, or
    /// a guest's answer to the user's own meeting. **It is judged against the event as it is at the server when it is written**, so
    /// it needs no kept text. Only for calendars whose events are files; where the server judges such mails itself it is refused.
    Take {
        /// The event it is about; `None` for a meeting the calendar doesn't have.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<EventSeen>,
        /// What the file is called if it has to be made.
        key: NewItemKey,
        /// What came.
        came: Box<CameByMail>,
        /// The address the mail is from.
        from: EmailAddress,
        /// Whether the sender is proven.
        is_checked: bool,
        /// Whether the user pressed for it.
        by: TakenBy,
        /// What the user answers with it; `None` writes only what came. Another time in it is the mail's to say, not the calendar's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answer: Option<Reply>,
        /// How it is shown until the server has it, for a meeting the calendar doesn't have.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown: Option<Box<EventDraft>>,
    },
}

fn is_nothing(losses: &WholeLosses) -> bool {
    losses.is_empty()
}

impl EventWork {
    /// The event it is about; `None` for a new one.
    #[must_use]
    pub const fn seen(&self) -> Option<&EventSeen> {
        match self {
            Self::Create { .. } => None,
            Self::Take { seen, .. } => seen.as_ref(),
            Self::Change { seen, .. }
            | Self::Answer { seen, .. }
            | Self::Delete { seen, .. }
            | Self::Cut { seen, .. }
            | Self::End { seen } => Some(seen),
        }
    }

    /// Whether it is something from a mail that my-mail takes without having asked the user. They hear nothing of it when it
    /// can't be done: the mail is still there, and its card offers the button.
    #[must_use]
    pub const fn is_by_itself(&self) -> bool {
        matches!(
            self,
            Self::Take {
                by: TakenBy::Itself,
                ..
            }
        )
    }
}
