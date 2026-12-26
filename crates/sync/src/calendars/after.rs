//! What is still to be said or done once a change is made: a mail to those the server does not tell, what happened to a series
//! while it was cut. It is stored with the outcome, so that a crash forgets none of it, and is the core's to do.

use my_mail_model::{
    CalendarCall, CalendarOutcome, ClaimedAddress, CutSince, DisplayName, EventCall, EventOutcome,
    EventWork, Kept, Mailbox, MoveCall, MoveOutcome, StoredError, Telling, Told, stored,
};
use my_mail_provider::calendar::{looks_as_wished, moved_looks_the_same};
use my_mail_store::{ItemCall, ItemOutcome};
use serde::{Deserialize, Serialize};

const NAME: &str = "after a calendar change";
const FORM: u32 = 1;

/// People who get no mail about a change by itself: it can't be encrypted, and the user always encrypts to them. `Debug` shows neither
/// names nor addresses.
#[derive(Clone, PartialEq, Eq)]
pub struct HeldBack {
    /// Of the mails from the account of the change. Of a move, that it is called off where it was.
    pub here: Vec<Mailbox>,
    /// Of the mails from the account it was moved to.
    pub there: Vec<Mailbox>,
    /// They are marked so. `false` when nobody could find out who is: then everybody counts as marked.
    pub is_certain: bool,
}

impl std::fmt::Debug for HeldBack {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HeldBack")
            .field("here", &self.here.len())
            .field("there", &self.there.len())
            .field("is_certain", &self.is_certain)
            .finish()
    }
}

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
    /// The server made of it what was wished, as far as the user can see it. What a server left out or wrote in another way where nobody
    /// sees it is nothing to be told ([`looks_as_wished`]).
    pub is_as_wished: bool,
    /// What happened to a series while it was cut.
    pub since: CutSince,
    /// The event as it was before, when somebody has to be told by mail: afterwards nobody has it.
    pub before: Option<Kept>,
    /// The addresses the user has at the server, when somebody has to be told by mail: whose meeting it is goes by them.
    pub me: Vec<String>,
    /// And at the server of the other account it was moved to.
    pub me_there: Vec<String>,
    /// So many people should have got a mail and have no mail address. The others got theirs.
    pub no_address: usize,
    /// Those a mail waits for until the user says that it may go readable. Then this is all that is left here: anything else is
    /// written down by itself.
    pub held: Option<HeldBack>,
}

impl std::fmt::Debug for Afterwards {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Afterwards")
            .field("told", &self.told)
            .field("told_there", &self.told_there)
            .field("is_as_wished", &self.is_as_wished)
            .field("held", &self.held)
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

/// [`HeldBack`], as it is stored: names and addresses.
#[derive(Serialize, Deserialize)]
struct HeldText {
    here: Vec<(String, String)>,
    there: Vec<(String, String)>,
    is_certain: bool,
}

impl From<&HeldBack> for HeldText {
    fn from(held: &HeldBack) -> Self {
        let written = |people: &[Mailbox]| {
            let people = people.iter();
            let people = people.map(|one| {
                let name = one.name.as_str().to_owned();
                (name, one.address.as_str().to_owned())
            });
            people.collect()
        };
        Self {
            here: written(&held.here),
            there: written(&held.there),
            is_certain: held.is_certain,
        }
    }
}

impl From<HeldText> for HeldBack {
    fn from(text: HeldText) -> Self {
        let read = |people: Vec<(String, String)>| {
            let people = people.into_iter();
            let people = people.map(|(name, address)| Mailbox {
                name: DisplayName::new(&name),
                address: ClaimedAddress::new(&address),
            });
            people.collect()
        };
        Self {
            here: read(text.here),
            there: read(text.there),
            is_certain: text.is_certain,
        }
    }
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
    #[serde(default)]
    me: Vec<String>,
    #[serde(default)]
    me_there: Vec<String>,
    #[serde(default)]
    no_address: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<HeldText>,
}

/// Whether nobody has to do or say anything about it.
fn is_settled(told: &Told) -> bool {
    match told {
        Told::Nobody => true,
        Told::ByServer { not_reached } => not_reached.is_empty(),
        Told::ByMail | Told::Unknown => false,
    }
}

/// Whether my-mail has to write to somebody: it is certain that the server did not tell them.
fn is_by_mail(told: &Told) -> bool {
    !is_settled(told) && *told != Told::Unknown
}

/// Of an account that is silent for good only its server tells people. Whom that did not reach is told nothing.
fn by_server_only(told: Told, telling: Telling) -> Told {
    match told {
        Told::ByServer { .. } if telling == Telling::ByServerOnly => Told::ByServer {
            not_reached: Vec::new(),
        },
        told => told,
    }
}

/// Whether the user sees what they wished, though the server wrote something in another way.
fn looks_right(call: &ItemCall, kept: Option<&Kept>, outcome: &ItemOutcome) -> bool {
    match (call, outcome) {
        (
            ItemCall::Event(call),
            ItemOutcome::Event(EventOutcome::Done(saved) | EventOutcome::Cut { saved, .. }),
        ) => looks_as_wished(call, kept, &saved.news),
        (ItemCall::Move(_), ItemOutcome::Move(MoveOutcome::Done(moved))) => {
            kept.is_some_and(|kept| moved_looks_the_same(kept, &moved.there))
        }
        _ => false,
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
                | EventOutcome::WouldLose(_)
                | EventOutcome::Gone
                | EventOutcome::WouldComeBack(_)
                // It ended with a question or a failure, too.
                | EventOutcome::TakenBack(_),
            )
            | ItemOutcome::Move(
                MoveOutcome::GoesOn(_)
                | MoveOutcome::ChangedElsewhere(_)
                | MoveOutcome::BothStay(_)
                | MoveOutcome::Gone
                | MoveOutcome::WouldComeBack(_),
            )
            | ItemOutcome::Calendar(CalendarOutcome::Gone)
            // Not of calendars.
            | ItemOutcome::Contact(_) => return None,
        };
        let is_as_wished = is_as_wished || looks_right(call, kept, outcome);
        // The mail with an answer that came with the change was stored with it, and is in the outbox by now (`Store::take_meeting`).
        let is_followed = matches!(
            call,
            ItemCall::Event(EventCall {
                work: EventWork::Take {
                    answer: Some(_),
                    ..
                },
                ..
            })
        ) && told != Told::Unknown;
        let told = if is_followed { Told::Nobody } else { told };
        let (telling, telling_there) = match call {
            ItemCall::Event(call) => (call.telling, Telling::Nobody),
            ItemCall::Move(call) => (call.telling_here(), call.telling),
            ItemCall::Calendar(_) | ItemCall::Contact(_) => (Telling::Nobody, Telling::Nobody),
        };
        let told = by_server_only(told, telling);
        let told_there = by_server_only(told_there, telling_there);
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
            me: Vec::new(),
            me_there: Vec::new(),
            no_address: 0,
            held: None,
        })
    }

    /// Whether somebody has to be told by mail: all who are concerned, or those the server says it did not reach.
    #[must_use]
    pub fn needs_mail(&self) -> bool {
        is_by_mail(&self.told) || is_by_mail(&self.told_there)
    }

    /// Whether everybody was told, or need not be. Nobody knows it of an [unknown](Told::Unknown) one.
    #[must_use]
    pub fn all_told(&self) -> bool {
        is_settled(&self.told) && is_settled(&self.told_there)
    }

    /// What is left once the mails are on their way; `None` when it is nothing. `no_address` people could not be written to.
    #[must_use]
    pub(super) fn after_mails(mut self, no_address: usize) -> Option<Self> {
        self.no_address = no_address;
        for told in [&mut self.told, &mut self.told_there] {
            if is_by_mail(told) {
                *told = Told::Nobody;
            }
        }
        if self.all_told() {
            self.before = None;
            (self.me, self.me_there) = (Vec::new(), Vec::new());
            if self.is_as_wished && self.since == CutSince::Nothing && no_address == 0 {
                return None;
            }
        }
        Some(self)
    }

    /// What is left once the user has seen what happened to the series; `None` when it is nothing.
    #[must_use]
    pub fn without_cut(mut self) -> Option<Self> {
        self.since = CutSince::Nothing;
        let is_over =
            self.all_told() && self.is_as_wished && self.no_address == 0 && self.held.is_none();
        (!is_over).then_some(self)
    }

    /// What is left once the user knows who was told and what the server made of it: what happened to the series, or nothing.
    #[must_use]
    pub fn without_telling(self) -> Option<Self> {
        (self.since != CutSince::Nothing).then(|| Self {
            told: Told::Nobody,
            told_there: Told::Nobody,
            is_as_wished: true,
            before: None,
            me: Vec::new(),
            me_there: Vec::new(),
            no_address: 0,
            held: None,
            ..self
        })
    }

    /// What is left about those a mail was held back from; `None` when there are none. It keeps what the mail is written with, and nothing
    /// else that is left: that has its own end.
    #[must_use]
    pub(super) fn held_back(&self, held: Option<HeldBack>) -> Option<Self> {
        let held = held.filter(|held| !held.here.is_empty() || !held.there.is_empty())?;
        Some(Self {
            told: Told::Nobody,
            told_there: Told::Nobody,
            is_as_wished: true,
            since: CutSince::Nothing,
            no_address: 0,
            held: Some(held),
            ..self.clone()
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
            me: self.me.clone(),
            me_there: self.me_there.clone(),
            no_address: self.no_address,
            held: self.held.as_ref().map(HeldText::from),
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
            me: text.me,
            me_there: text.me_there,
            no_address: text.no_address,
            held: text.held.map(HeldBack::from),
        })
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{
        Answer, CameByMail, EventSaved, EventSeen, NewItemKey, Reply, TakenBy, Timestamp,
    };

    use super::*;

    fn take(answer: Option<Answer>) -> ItemCall {
        ItemCall::Event(EventCall {
            calendar: "calendar-1".parse().unwrap(),
            work: EventWork::Take {
                seen: None,
                key: NewItemKey::random(Timestamp::from_unix_millis(0)),
                came: Box::new(CameByMail {
                    text: String::new(),
                    delegates: Vec::new(),
                }),
                from: "ann@example.com".parse().unwrap(),
                is_checked: false,
                by: TakenBy::User,
                answer: answer.map(Reply::new),
                shown: None,
            },
            telling: Telling::People,
            at: Timestamp::from_unix_millis(0),
        })
    }

    fn done(told: Told, is_as_wished: bool) -> ItemOutcome {
        ItemOutcome::Event(EventOutcome::Done(EventSaved {
            news: Vec::new(),
            told,
            is_as_wished,
        }))
    }

    /// The user's yes was to the server alone: whom it did not reach gets no mail of my-mail's either. That nobody knows it is still said.
    #[test]
    fn an_account_that_is_silent_for_good_writes_to_nobody() {
        let deletion = |telling| {
            ItemCall::Event(EventCall {
                calendar: "calendar-1".parse().unwrap(),
                work: EventWork::Delete {
                    seen: EventSeen {
                        id: "event-1".parse().unwrap(),
                        occurrence: None,
                    },
                    note: String::new(),
                },
                telling,
                at: Timestamp::from_unix_millis(0),
            })
        };
        let not_reached = Told::ByServer {
            not_reached: vec!["ann@example.com".parse().unwrap()],
        };
        let of = |telling, told| Afterwards::of(&deletion(telling), None, &done(told, true));
        let left = of(Telling::People, not_reached.clone()).unwrap();
        assert!(left.needs_mail());
        assert_eq!(of(Telling::ByServerOnly, not_reached.clone()), None);
        let left = of(Telling::ByServerOnly, Told::Unknown).unwrap();
        assert!(!left.needs_mail() && !left.all_told());

        // Of a move each account goes by its own.
        for (telling, called_off, is_told) in [
            (Telling::People, Telling::ByServerOnly, [false, true]),
            (Telling::ByServerOnly, Telling::People, [true, false]),
        ] {
            let call = ItemCall::Move(MoveCall {
                from: "calendar-1".parse().unwrap(),
                event: "event-1".parse().unwrap(),
                account: None,
                to: "calendar-2".parse().unwrap(),
                key: NewItemKey::random(Timestamp::from_unix_millis(0)),
                telling,
                called_off: Some(called_off),
                at: Timestamp::from_unix_millis(0),
            });
            let outcome = ItemOutcome::Move(MoveOutcome::Done(Box::new(my_mail_model::Moved {
                here: Vec::new(),
                there: Vec::new(),
                told_here: not_reached.clone(),
                told_there: not_reached.clone(),
                is_as_wished: true,
            })));
            let left = Afterwards::of(&call, None, &outcome).unwrap();
            assert_eq!([&left.told, &left.told_there].map(is_by_mail), is_told);
        }
    }

    /// The mail with an answer is in the outbox by then, so nothing says that it is still to be sent. What nobody knows is said.
    #[test]
    fn an_answer_by_mail_leaves_nothing_to_do() {
        let answer = take(Some(Answer::Accepted));
        let left = |call: &ItemCall, told, is_as_wished| {
            Afterwards::of(call, None, &done(told, is_as_wished)).map(|after| after.told)
        };
        let not_reached = Told::ByServer {
            not_reached: vec!["ann@example.com".parse().unwrap()],
        };
        for told in [Told::ByMail, Told::Nobody, not_reached] {
            assert_eq!(left(&answer, told, true), None);
        }
        assert_eq!(left(&answer, Told::Unknown, true), Some(Told::Unknown));
        // What the server left out is news all the same.
        assert_eq!(left(&answer, Told::ByMail, false), Some(Told::Nobody));
        let after = Afterwards::of(&answer, None, &done(Told::ByMail, false)).unwrap();
        assert!(!after.needs_mail(), "it would go twice");
        assert_eq!(left(&take(None), Told::Nobody, true), None);
        assert_eq!(left(&take(None), Told::ByMail, true), Some(Told::ByMail));
    }
}
