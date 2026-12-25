//! What is still to be said or done once a change is made: a mail to those the server does not tell, what happened to a series
//! while it was cut. It is stored with the outcome, so that a crash forgets none of it, and is the core's to do.

use my_mail_model::{
    CalendarCall, CalendarOutcome, CutSince, EventCall, EventOutcome, Kept, MoveCall, MoveOutcome,
    StoredError, Told, stored,
};
use my_mail_store::{ItemCall, ItemOutcome};
use serde::{Deserialize, Serialize};

const NAME: &str = "after a calendar change";
const FORM: u32 = 1;

/// What is still to be said or done after a change ([`ItemNotice::what`](my_mail_store::ItemNotice::what)). `Debug` shows no
/// words and no address.
#[derive(Clone, PartialEq, Eq)]
pub struct Afterwards {
    /// What was asked for.
    pub call: ItemCall,
    /// Who was told. Of a move, that it is called off where it was.
    pub told: Told,
    /// Who was told of it where it went.
    pub told_there: Told,
    /// The server made of it what was wished.
    pub is_as_wished: bool,
    /// What happened to a series while it was cut.
    pub since: CutSince,
    /// The event as it was before, when somebody has to be told by mail: afterwards nobody has it.
    pub before: Option<Kept>,
}

impl std::fmt::Debug for Afterwards {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Afterwards")
            .field("told", &self.told)
            .field("told_there", &self.told_there)
            .field("is_as_wished", &self.is_as_wished)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Call {
    Event(EventCall),
    Move(MoveCall),
    Calendar(CalendarCall),
}

/// How it is stored.
#[derive(Serialize, Deserialize)]
struct Text {
    call: Call,
    told: Told,
    told_there: Told,
    is_as_wished: bool,
    since: CutSince,
    before: Option<String>,
}

/// Whether nobody has to do or say anything about it.
fn is_settled(told: &Told) -> bool {
    match told {
        Told::Nobody => true,
        Told::ByServer { not_reached } => not_reached.is_empty(),
        Told::ByMail | Told::Unknown => false,
    }
}

impl Afterwards {
    /// What is left after `call`, which was made with `kept`, came to `outcome`; `None` when it is nothing.
    pub(super) fn of(call: &ItemCall, kept: Option<&Kept>, outcome: &ItemOutcome) -> Option<Self> {
        let nobody = || (Told::Nobody, Told::Nobody);
        let ((told, told_there), is_as_wished, since) = match outcome {
            ItemOutcome::Event(EventOutcome::Done(saved)) => (
                (saved.told.clone(), Told::Nobody),
                saved.is_as_wished,
                CutSince::Nothing,
            ),
            ItemOutcome::Event(EventOutcome::Cut { saved, since }) => (
                (saved.told.clone(), Told::Nobody),
                saved.is_as_wished,
                since.clone(),
            ),
            ItemOutcome::Move(MoveOutcome::Done(moved)) => (
                (moved.told_here.clone(), moved.told_there.clone()),
                moved.is_as_wished,
                CutSince::Nothing,
            ),
            ItemOutcome::Calendar(CalendarOutcome::Saved { is_as_wished, .. }) => {
                (nobody(), *is_as_wished, CutSince::Nothing)
            }
            // What the user decides about has its question, and what is gone was not made.
            ItemOutcome::Event(
                EventOutcome::ChangedElsewhere(_)
                | EventOutcome::Gone
                | EventOutcome::WouldComeBack(_),
            )
            | ItemOutcome::Move(
                MoveOutcome::GoesOn(_)
                | MoveOutcome::ChangedElsewhere(_)
                | MoveOutcome::Gone
                | MoveOutcome::WouldComeBack(_),
            )
            | ItemOutcome::Calendar(CalendarOutcome::Gone)
            // Not of calendars.
            | ItemOutcome::Contact(_) => return None,
        };
        let all_told = [&told, &told_there].into_iter().all(is_settled);
        if all_told && is_as_wished && since == CutSince::Nothing {
            return None;
        }
        Some(Self {
            call: call.clone(),
            before: kept.filter(|_| !all_told).cloned(),
            told,
            told_there,
            is_as_wished,
            since,
        })
    }

    /// As it is stored.
    ///
    /// # Errors
    ///
    /// [`StoredError::Unreadable`] for what JSON has no form for, which this is not.
    pub fn to_stored(&self) -> Result<String, StoredError> {
        let text = Text {
            call: match self.call.clone() {
                ItemCall::Event(call) => Call::Event(call),
                ItemCall::Move(call) => Call::Move(call),
                ItemCall::Calendar(call) => Call::Calendar(call),
                // `of` makes none of these.
                ItemCall::Contact(_) => return Err(StoredError::Unreadable),
            },
            told: self.told.clone(),
            told_there: self.told_there.clone(),
            is_as_wished: self.is_as_wished,
            since: self.since.clone(),
            before: self.before.as_ref().map(|kept| kept.as_str().to_owned()),
        };
        stored::write(NAME, FORM, &text)
    }

    /// Reads what [`Self::to_stored`] wrote.
    ///
    /// # Errors
    ///
    /// [`StoredError`] for anything else, and for what a newer my-mail wrote.
    pub fn from_stored(text: &str) -> Result<Self, StoredError> {
        let text: Text = stored::read(NAME, FORM, text)?;
        Ok(Self {
            call: match text.call {
                Call::Event(call) => ItemCall::Event(call),
                Call::Move(call) => ItemCall::Move(call),
                Call::Calendar(call) => ItemCall::Calendar(call),
            },
            told: text.told,
            told_there: text.told_there,
            is_as_wished: text.is_as_wished,
            since: text.since,
            before: text.before.map(Kept::new),
        })
    }
}
