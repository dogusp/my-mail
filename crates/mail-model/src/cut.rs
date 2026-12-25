//! "This one and all later ones": what a series loses when it is cut in two.
//!
//! No server can change the later part of a series by itself. So the old series ends before an occurrence and a new one
//! begins there, at every provider. What does not come along is known before ([`CutLosses`]) and is shown to the user, who
//! agrees to it or goes back. The agreement is part of what is stored for the call ([`CutPlan::kept`]): should the series
//! have changed by the time it is cut, nothing is done and the question comes again.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Answer, EventNews, EventWish, Kept, Mailbox, MeetingService, OccurrenceKey};

/// Something an event says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutPart {
    /// Its title.
    Title,
    /// Its description.
    Description,
    /// Where it is.
    Place,
    /// When it begins or ends.
    Time,
    /// How it repeats; never of one occurrence.
    Repeats,
    /// Who is invited.
    People,
    /// What people answered.
    Answers,
    /// How it is joined online.
    Online,
    /// Something else, which stands beside it by the server's names.
    Other,
}

/// A later occurrence that differs, and becomes as the series is.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostChange {
    /// Which one.
    pub key: OccurrenceKey,
    /// What it has of its own; never empty.
    pub parts: Vec<CutPart>,
    /// Who is invited to it and not to the series.
    pub invited: Vec<Mailbox>,
    /// So many answered this one in another way than the series.
    pub answers: usize,
    /// What [`CutPart::Other`] is, by the server's names: for the details.
    pub other: Vec<String>,
}

impl fmt::Debug for LostChange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LostChange")
            .field("key", &self.key)
            .field("parts", &self.parts)
            .finish_non_exhaustive()
    }
}

/// Somebody who is asked again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostAnswer {
    /// Who.
    pub who: Mailbox,
    /// What they had answered.
    pub answer: Answer,
    /// Their words; empty for none.
    pub note: String,
    /// So many more they would bring.
    pub guests: u64,
}

impl fmt::Debug for LostAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "LostAnswer({:?})", self.answer)
    }
}

/// What becomes of the way to join the later occurrences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkLoss {
    /// They get a new link of this service. The old link and telephone numbers do not lead to them, and what was written in
    /// the old meeting stays there.
    Another(MeetingService),
    /// They have none: the old one is of a service, where it is known, that no link can be made of.
    None(Option<MeetingService>),
}

/// What does not come along into the new series. With nothing in it nothing is asked.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutLosses {
    /// Later occurrences that differ, in order.
    pub changed: Vec<LostChange>,
    /// Whoever answered and is asked again.
    pub answers: Vec<LostAnswer>,
    /// The way to join.
    pub online: Option<LinkLoss>,
    /// The names of the files that stay with the old series.
    pub files: Vec<String>,
    /// Anything else of the series, by the server's names: for the details.
    pub other: Vec<String>,
}

impl fmt::Debug for CutLosses {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CutLosses")
            .field("changed", &self.changed)
            .field("answers", &self.answers)
            .field("online", &self.online)
            .field("files", &self.files.len())
            .field("other", &self.other.len())
            .finish()
    }
}

impl CutLosses {
    /// Whether nothing is lost.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A cut that can be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutPlan {
    /// What is lost: to be asked about, unless it is empty.
    pub losses: CutLosses,
    /// Later occurrences that were called off, in order. They stay so. Should the server not let my-mail do that, nothing is
    /// changed ([`EventOutcome::WouldComeBack`](crate::EventOutcome::WouldComeBack)).
    pub called_off: Vec<OccurrenceKey>,
    /// The later occurrences that differ, as they are now. Whoever plans again compares them with what the user saw, as they go with an
    /// end and lose what differs in a cut.
    pub later: Vec<EventNews>,
    /// What is stored with the [`EventWork::Cut`](crate::EventWork::Cut) or
    /// [`EventWork::End`](crate::EventWork::End) as its kept text, in place of the event's: the series
    /// as it is and what the user agreed to.
    pub kept: Kept,
}

/// How "this one and all later ones" is to be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CutStart {
    /// By a cut.
    Cut(Box<CutPlan>),
    /// Nothing is before this occurrence: it is a change of the whole series, to this; without a wish the whole is deleted.
    Whole(Option<Box<EventWish>>),
    /// Somebody changed the series since the user saw it. This is what it is now.
    ChangedElsewhere(Vec<EventNews>),
    /// The series or the occurrence is not there any more.
    Gone,
}

/// What a change of a whole series takes from it, at a server that sets every meeting back to the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WholeLosses {
    /// The occurrences that differ, in order: they become as the series is.
    pub changed: Vec<LostChange>,
    /// Those that were called off, in order: they may come back.
    pub called_off: Vec<OccurrenceKey>,
}

impl WholeLosses {
    /// Whether nothing is lost.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.called_off.is_empty()
    }
}

/// How a change of a whole series is to be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WholeStart {
    /// It can be made, and this goes by it.
    Ready(WholeLosses),
    /// Somebody changed the series since the user saw it. This is what it is now.
    ChangedElsewhere(Vec<EventNews>),
    /// It is not there any more.
    Gone,
}

/// What happened to the old series while it was cut, after the user had agreed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutSince {
    /// Nothing.
    Nothing,
    /// This, and it is not in the new series. The user has to be told; nothing is done about it by itself, as people would
    /// hear of it.
    These(Box<SinceCut>),
    /// The server gives no way to tell.
    CannotTell,
}

/// What happened while a series was cut.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinceCut {
    /// What was changed of the old series itself.
    pub series: Vec<CutPart>,
    /// What [`CutPart::Other`] is there, by the server's names.
    pub other: Vec<String>,
    /// Occurrences somebody called off. They are in the new series.
    pub called_off: Vec<OccurrenceKey>,
    /// Occurrences that are gone, and nobody can say whether they were called off. They are in the new series.
    pub perhaps_called_off: Vec<OccurrenceKey>,
    /// Occurrences that were changed or answered by themselves. In the new series they are like the others.
    pub changed: Vec<LostChange>,
    /// Who answered meanwhile, and is asked again.
    pub answers: Vec<LostAnswer>,
    /// Occurrences **before** the cut that the server put back to what the series says when it ended.
    pub put_back: Vec<LostChange>,
    /// Occurrences **before** the cut that were called off, are there again since the series ended, and cannot be called
    /// off by my-mail.
    pub came_back: Vec<OccurrenceKey>,
    /// There may be more.
    pub may_be_more: bool,
}
