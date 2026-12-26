//! The user's own changes that the server doesn't have yet: those on their way, those that failed, and those that need a decision.
//!
//! The words for them are the interface's. Titles come from whoever wrote the event, and `Debug` shows none.

use std::fmt;

use my_mail_model::{
    AccountId, AttendeeKind, CalendarId, CalendarWork, EventId, EventKind, EventRecord, EventWork,
    ItemChangeId, Kept, Mailbox, OccurrenceKey, RemoteId, Telling, TellingChoice, Timestamp,
};
use my_mail_store::{
    CHANGED_ELSEWHERE, FATE_UNKNOWN, ItemCall, ItemState, LateTold, OpenEvent, ShownCalendar,
    Store, StoreError, ToldGuests, WHICH_OCCURRENCE, WaitingItem, would_come_back,
};
use my_mail_sync::{
    INVITATIONS_UNDECIDED, LOSES_SOMETHING, SERVER_MAY_TELL, WHOLE_SERIES, WOULD_TELL, WhyNot,
};

use super::view::Key;

/// A change of the user's that the server doesn't have yet.
#[derive(Clone, PartialEq, Eq)]
pub struct WaitingChange {
    /// Which one.
    pub id: ItemChangeId,
    /// What was done at once has one number, and is undone at once.
    pub step: i64,
    /// The account it is in.
    pub account: AccountId,
    /// The event; `None` for a change of a calendar, and where the event is not there any more.
    pub key: Option<Key>,
    /// The title of the event, or the name of the calendar. Empty when it has none, or when nobody knows it any more.
    pub title: String,
    /// What was done.
    pub deed: Deed,
    /// How it stands.
    pub stands: Stands,
    /// How many people are in it besides the user. Rooms are none.
    pub guests: usize,
    /// The other changes that go with it when it is let go, as they are about what it makes.
    pub needed_by: Vec<ItemChangeId>,
    /// The mail guests may have got of it already. Whoever lets it go is told so first.
    pub told: ToldGuests,
    /// The mail guests may have got already of the same, with a change that was let go. They would get it a second time.
    pub told_before: ToldGuests,
    /// How far it came, when an event is moved to another calendar ([`Deed::Move`]).
    pub moved: Option<Moving>,
}

/// An event on its way to another calendar, or one that didn't get there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct Moving {
    /// The event, and the meetings of its series that differ from it. What is shown of any of them is on its way.
    pub events: Vec<EventId>,
    /// It is a whole series.
    pub is_series: bool,
    /// Where it was; `None` when that calendar is not there any more.
    pub from: Option<MovePlace>,
    /// Where it goes.
    pub to: Option<MovePlace>,
    /// These meetings were called off and would come back there ([`Asks::WouldComeBack`]). Empty where nobody knows which.
    pub come_back: Vec<OccurrenceKey>,
    /// Something of it may be done: until it is over the event can be in both calendars, and is in one of them at least.
    pub has_begun: bool,
    /// That was a day ago, and it goes on still. Said until [`CalendarCommand::SeenLate`](super::CalendarCommand::SeenLate).
    pub is_late: bool,
    /// That it is late was said in passing already ([`CalendarCommand::SaidLate`](super::CalendarCommand::SaidLate)).
    pub is_said: bool,
    /// It stopped, the event is where it was, and nothing of it is left in the other calendar. Whoever tries it again begins anew, with
    /// [`Act::GoOn`](super::Act::GoOn). Of any other move that stopped nobody can say how far it came: the same one is asked for once more.
    pub begins_anew: bool,
}

/// One of the two calendars of a move.
#[derive(Clone, PartialEq, Eq)]
pub struct MovePlace {
    /// Which.
    pub calendar: CalendarId,
    /// The account it is in.
    pub account: AccountId,
    /// What it is called.
    pub name: String,
}

impl fmt::Debug for MovePlace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MovePlace")
            .field("calendar", &self.calendar)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for WaitingChange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WaitingChange")
            .field("id", &self.id)
            .field("deed", &self.deed)
            .field("stands", &self.stands)
            .field("told", &self.told)
            .field("told_before", &self.told_before)
            .finish_non_exhaustive()
    }
}

/// What the user did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Deed {
    /// A new event.
    Make,
    /// Another time, title or anything else.
    Change,
    /// An answer to an invitation.
    Answer,
    /// Deleted, or called off.
    Delete,
    /// This one and all later ones changed.
    ChangeLater,
    /// This one and all later ones deleted.
    DeleteLater,
    /// Moved to another calendar.
    Move,
    /// A new calendar.
    MakeCalendar,
    /// Another name or colour for a calendar.
    ChangeCalendar,
    /// A calendar deleted.
    DeleteCalendar,
}

/// How a change stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stands {
    /// It goes to the server by itself.
    OnItsWay {
        /// Until then Undo takes it back; `None` when it is too late.
        undo_until: Option<Timestamp>,
        /// It is tried again then.
        retry_at: Option<Timestamp>,
    },
    /// The user has to decide.
    Asks(Asks),
    /// It did not work, and is not tried again by itself.
    Failed(WhyNot),
}

/// What the user has to decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Asks {
    /// Somebody else changed the event meanwhile.
    ChangedElsewhere,
    /// People would hear of it, which was not said before.
    WouldTell,
    /// "Who should tell the others?"
    WhoTells {
        /// Whatever is chosen, the server may write to people as well.
        server_may_tell: bool,
        /// The account whose server doesn't say it, for "Always do this". `None` when it can be either of two: then nothing can be said
        /// once and for all.
        account: Option<AccountId>,
    },
    /// The event became another one, and now something of it would be lost.
    LosesSomething,
    /// Nothing is before this occurrence any more: it would be a change of the whole series.
    WholeSeries,
    /// Meetings that were called off would come back in the other calendar.
    WouldComeBack,
    /// The series was moved, and nobody can say which of its meetings was meant.
    WhichMeeting,
    /// Nobody can say whether it was done, and the event is not as it was wished.
    WasItDone,
    /// Nothing: the calendar refused the answer, and it went out by mail instead. It is only said, as trying again would tell the organiser a
    /// second time.
    MailedInstead,
    /// Something a newer my-mail asked.
    Unknown,
}

impl Asks {
    fn of(problem: Option<&str>, account: Option<AccountId>) -> Self {
        match problem {
            Some(CHANGED_ELSEWHERE) => Self::ChangedElsewhere,
            Some(WOULD_TELL) => Self::WouldTell,
            Some(INVITATIONS_UNDECIDED) => Self::WhoTells {
                server_may_tell: false,
                account,
            },
            Some(SERVER_MAY_TELL) => Self::WhoTells {
                server_may_tell: true,
                account,
            },
            Some(LOSES_SOMETHING) => Self::LosesSomething,
            Some(WHOLE_SERIES) => Self::WholeSeries,
            Some(WHICH_OCCURRENCE) => Self::WhichMeeting,
            Some(FATE_UNKNOWN) => Self::WasItDone,
            Some(problem) if would_come_back(problem).is_some() => Self::WouldComeBack,
            _ => Self::Unknown,
        }
    }
}

/// What the user decided about a change that asks something. Instead of any of these it can be let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// Do it all the same: over what somebody else wrote ([`Asks::ChangedElsewhere`]), though people hear of it
    /// ([`Asks::WouldTell`]), or once more ([`Asks::WasItDone`]).
    GoOn,
    /// Who tells the others ([`Asks::WhoTells`]).
    Tell {
        /// This way.
        choice: TellingChoice,
        /// "Always do this" for the account.
        always: bool,
    },
}

/// Whether something of `told` is news to somebody who knows of `known`.
pub(super) const fn is_news(told: ToldGuests, known: ToldGuests) -> bool {
    (told.invited && !known.invited) || (told.called_off && !known.called_off)
}

/// The mail of both.
pub(super) const fn both(one: ToldGuests, other: ToldGuests) -> ToldGuests {
    ToldGuests {
        invited: one.invited || other.invited,
        called_off: one.called_off || other.called_off,
    }
}

/// The call that takes the place of `call` when the user decided so; `None` when that is no answer to what is asked. `account` is the one
/// it is of, and `always` what holds for each account of which "Always do this" was said.
pub(super) fn decided(
    call: &ItemCall,
    account: AccountId,
    asks: Asks,
    decision: Decision,
    always: &[(AccountId, TellingChoice)],
) -> Option<ItemCall> {
    let mut call = call.clone();
    let is_silent = |account| always.contains(&(account, TellingChoice::Nobody));
    match (asks, decision, &mut call) {
        (Asks::ChangedElsewhere | Asks::WasItDone, Decision::GoOn, _) => {}
        // An account that is to be silent for good stays silent, but for a server that can't keep quiet: my-mail writes to nobody from it.
        (Asks::WouldTell, Decision::GoOn, ItemCall::Event(call)) => {
            call.telling = if is_silent(account) {
                Telling::ByServerOnly
            } else {
                Telling::People
            };
        }
        // They are fine with people hearing of it, whichever of the two servers can't keep quiet. Where it was chosen who tells them it
        // stays chosen: a server that leaves it open would have that asked again, and so on without end.
        (Asks::WouldTell, Decision::GoOn, ItemCall::Move(call)) => {
            let told = |telling, account| {
                if is_silent(account) {
                    return Telling::ByServerOnly;
                }
                match telling {
                    Telling::Chosen(_) => Telling::Chosen(TellingChoice::ByMail),
                    Telling::People | Telling::Nobody | Telling::ByServerOnly => Telling::People,
                }
            };
            let there = told(call.telling, call.account.unwrap_or(account));
            let here = told(call.telling_here(), account);
            (call.telling, call.called_off) = (there, (here != there).then_some(here));
        }
        (Asks::WhoTells { .. }, Decision::Tell { choice, .. }, ItemCall::Event(call)) => {
            call.telling = Telling::Chosen(choice);
        }
        (Asks::WhoTells { .. }, Decision::Tell { choice, .. }, ItemCall::Move(call)) => {
            let is_always = |account| always.iter().any(|(one, _)| *one == account);
            let there = call.account.unwrap_or(account);
            *call = call.told_by(choice, [is_always(there), is_always(account)]);
        }
        _ => return None,
    }
    Some(call)
}

/// A change as it is told, with what is needed when the user decides about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Waiting {
    pub(super) told: WaitingChange,
    pub(super) call: ItemCall,
    /// The event as the user sees it while they decide. What somebody writes after that is not overwritten unseen.
    pub(super) kept: Option<Kept>,
    /// Since when something of it may be done.
    pub(super) begun_at: Option<Timestamp>,
    /// The user knows that it goes on for long.
    pub(super) is_known: bool,
}

/// So long a move may take before the user hears that it isn't over: a day.
const LATE: i64 = 24 * 60 * 60 * 1000;

impl Waiting {
    /// Whether it is a move that goes on for a day and isn't over, and the user hasn't said that they know.
    pub(super) fn is_late(&self, now: Timestamp) -> bool {
        let Some(begun) = self.begun_at else {
            return false;
        };
        self.told.moved.is_some()
            && !self.is_known
            && matches!(self.told.stands, Stands::OnItsWay { .. })
            && now.unix_millis().saturating_sub(begun.unix_millis()) >= LATE
    }
}

/// Every change of calendars and events that waits, failed or asks something, in the order they were made.
pub(super) async fn read(
    store: &Store,
    accounts: &[AccountId],
) -> Result<Vec<Waiting>, StoreError> {
    let mut items = store.waiting_items().await?;
    items.retain(|item| {
        // Of what my-mail took from a mail by itself the user knows nothing: the mail's card says what is to be decided.
        let is_theirs = match &item.call {
            ItemCall::Contact(_) => false,
            ItemCall::Event(call) => !call.work.is_by_itself(),
            ItemCall::Move(_) | ItemCall::Calendar(_) => true,
        };
        accounts.contains(&item.account) && is_theirs
    });
    let names_calendars =
        |item: &WaitingItem| matches!(item.call, ItemCall::Calendar(_) | ItemCall::Move(_));
    let calendars = if items.iter().any(names_calendars) {
        store.calendars().await?
    } else {
        Vec::new()
    };
    let mut all = Vec::with_capacity(items.len());
    for item in items {
        all.push(one(store, item, &calendars).await?);
    }
    Ok(all)
}

async fn one(
    store: &Store,
    item: WaitingItem,
    calendars: &[ShownCalendar],
) -> Result<Waiting, StoreError> {
    let occurrence = match &item.call {
        ItemCall::Event(call) => call.work.seen().and_then(|seen| seen.occurrence),
        _ => None,
    };
    let open = match item.event {
        Some(event) => store.open_event(event, occurrence).await?,
        None => None,
    };
    let title = match &open {
        Some(open) => open.event.title.as_str().to_owned(),
        None => name(&item, calendars),
    };
    let told = WaitingChange {
        id: item.id,
        step: item.step,
        account: item.account,
        key: open.as_ref().map(|open| Key::Stored {
            event: open.id,
            occurrence,
        }),
        title,
        deed: deed(&item.call),
        stands: stands(&item),
        guests: open.as_ref().map_or(0, |open| guests(&open.event)),
        needed_by: item.needed_by.clone(),
        told: item.told,
        told_before: item.told_before,
        moved: moving(&item, open.as_ref(), calendars),
    };
    let is_about_telling = matches!(
        told.stands,
        Stands::Asks(Asks::WouldTell | Asks::WhoTells { .. })
    );
    let kept = match (&item.call, open) {
        (ItemCall::Event(call), Some(open)) if !has_plan(&call.work) => {
            kept(store, open, occurrence.is_none()).await?
        }
        // The plan was agreed to, and who tells people changes nothing of it: made anew, it would ask for the same losses again.
        _ if is_about_telling => store.item_plan(item.id).await?,
        // Otherwise it is made anew.
        _ => None,
    };
    Ok(Waiting {
        told,
        call: item.call,
        kept,
        begun_at: item.begun_at,
        is_known: item.late_told == Some(LateTold::Known),
    })
}

/// What is told of a move.
fn moving(
    item: &WaitingItem,
    open: Option<&OpenEvent>,
    calendars: &[ShownCalendar],
) -> Option<Moving> {
    let ItemCall::Move(call) = &item.call else {
        return None;
    };
    let place = |account: AccountId, remote: &RemoteId| {
        let is_it =
            |one: &&ShownCalendar| one.account == account && one.record.calendar.id == *remote;
        calendars.iter().find(is_it).map(|one| MovePlace {
            calendar: one.id,
            account,
            name: one.record.calendar.name.clone(),
        })
    };
    Some(Moving {
        events: item.moves.clone(),
        is_series: open.is_some_and(|open| matches!(open.event.kind, EventKind::Series(_))),
        from: place(item.account, &call.from),
        to: place(call.account.unwrap_or(item.account), &call.to),
        come_back: item
            .problem
            .as_deref()
            .and_then(would_come_back)
            .unwrap_or_default(),
        has_begun: item.begun_at.is_some(),
        is_late: false,
        is_said: item.late_told.is_some(),
        begins_anew: begins_anew(stands(item)),
    })
}

/// Whether a move that stands so has ended for certain, with the event where it was.
pub(super) const fn begins_anew(stands: Stands) -> bool {
    match stands {
        Stands::Asks(Asks::ChangedElsewhere | Asks::WouldComeBack) => true,
        Stands::Asks(_) | Stands::OnItsWay { .. } => false,
        Stands::Failed(why) => match why {
            // It was asked for in vain, or was taken back as far as it came.
            WhyNot::NotAllowed
            | WhyNot::Gone
            | WhyNot::CalendarGone
            | WhyNot::NoRoom
            | WhyNot::TooLarge
            | WhyNot::NotYours
            | WhyNot::NotInvited
            | WhyNot::ProposalPassed
            | WhyNot::MainCalendar
            | WhyNot::NotSupported
            | WhyNot::Refused => true,
            WhyNot::NoAnswer
            | WhyNot::SignInAgain
            | WhyNot::FileGone
            | WhyNot::Unsettled
            | WhyNot::NotSeen
            | WhyNot::BothStay
            | WhyNot::LostHere => false,
        },
    }
}

const fn has_plan(work: &EventWork) -> bool {
    matches!(work, EventWork::Cut { .. } | EventWork::End { .. })
}

/// What goes with a change of this event: of all of it that of the series.
pub(super) async fn kept(
    store: &Store,
    open: OpenEvent,
    is_of_all: bool,
) -> Result<Option<Kept>, StoreError> {
    match open.series.filter(|_| is_of_all) {
        Some(series) => {
            let series = store.open_event(series, None).await?;
            Ok(series.and_then(|series| series.kept))
        }
        None => Ok(open.kept),
    }
}

/// The account whose server doesn't say who tells people, should that be asked. Of a move from one account to another nobody knows which of
/// the two servers it was, so nothing is kept for either.
fn asker(call: &ItemCall, account: AccountId) -> Option<AccountId> {
    let is_between = matches!(call, ItemCall::Move(call) if call.account.is_some());
    (!is_between).then_some(account)
}

pub(super) fn stands(item: &WaitingItem) -> Stands {
    match item.state {
        ItemState::Held | ItemState::Ready | ItemState::Asked => Stands::OnItsWay {
            undo_until: item.due_at.filter(|_| item.state == ItemState::Held),
            retry_at: item.retry_at,
        },
        ItemState::Question => {
            let account = asker(&item.call, item.account);
            Stands::Asks(Asks::of(item.problem.as_deref(), account))
        }
        ItemState::Failed if item.is_mailed_instead => Stands::Asks(Asks::MailedInstead),
        ItemState::Failed => {
            Stands::Failed(WhyNot::of(item.problem.as_deref().unwrap_or_default()))
        }
    }
}

const fn deed(call: &ItemCall) -> Deed {
    match call {
        ItemCall::Event(call) => match call.work {
            EventWork::Create { .. } => Deed::Make,
            EventWork::Change { .. } | EventWork::Take { answer: None, .. } => Deed::Change,
            EventWork::Answer { .. }
            | EventWork::Take {
                answer: Some(_), ..
            } => Deed::Answer,
            EventWork::Delete { .. } => Deed::Delete,
            EventWork::Cut { .. } => Deed::ChangeLater,
            EventWork::End { .. } => Deed::DeleteLater,
        },
        ItemCall::Move(_) => Deed::Move,
        ItemCall::Calendar(call) => match call.work {
            CalendarWork::Create { .. } => Deed::MakeCalendar,
            CalendarWork::Change { .. } => Deed::ChangeCalendar,
            CalendarWork::Delete { .. } => Deed::DeleteCalendar,
        },
        // They are left out before.
        ItemCall::Contact(_) => Deed::Change,
    }
}

/// What it is called where no event is there to say it.
fn name(item: &WaitingItem, calendars: &[ShownCalendar]) -> String {
    match &item.call {
        ItemCall::Event(call) => match &call.work {
            EventWork::Create { draft, .. }
            | EventWork::Take {
                shown: Some(draft), ..
            } => draft.says.title.clone(),
            EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => wish.title.clone(),
            _ => None,
        }
        // It was never cleaned, as an event's title is.
        .map(|title| my_mail_model::Subject::new(&title).as_str().to_owned())
        .unwrap_or_default(),
        ItemCall::Calendar(call) => match &call.work {
            CalendarWork::Create { name, .. } => name.clone(),
            CalendarWork::Change { calendar, .. } | CalendarWork::Delete { calendar } => calendars
                .iter()
                .find(|one| one.account == item.account && one.record.calendar.id == *calendar)
                .map(|one| one.record.calendar.name.clone())
                .unwrap_or_default(),
        },
        ItemCall::Move(_) | ItemCall::Contact(_) => String::new(),
    }
}

/// How many people are in it besides the one who holds it and rooms.
pub(super) fn guests(event: &EventRecord) -> usize {
    named(event).count() + event.unread_people
}

/// Those of them who can be read.
pub(super) fn named(event: &EventRecord) -> impl Iterator<Item = &Mailbox> {
    let organizer = event.organizer.as_ref().map(|who| who.address.key());
    let guests = event.people.iter().filter(move |person| {
        person.kind != AttendeeKind::Resource && Some(person.who.address.key()) != organizer
    });
    guests.map(|person| &person.who)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{EventCall, EventSeen};

    use super::*;

    fn deletion() -> ItemCall {
        ItemCall::Event(EventCall {
            calendar: "calendar-1".parse().unwrap(),
            work: EventWork::Delete {
                seen: EventSeen {
                    id: "event-1".parse().unwrap(),
                    occurrence: None,
                },
                note: String::new(),
            },
            telling: Telling::Nobody,
            at: Timestamp::from_unix_millis(0),
        })
    }

    fn account(byte: u8) -> AccountId {
        AccountId::from_bytes([byte; 16]).unwrap()
    }

    fn telling(call: Option<ItemCall>) -> Option<Telling> {
        match call? {
            ItemCall::Event(call) => Some(call.telling),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_question_of_the_store_and_the_engine_is_known() {
        let account = Some(account(7));
        for (word, asks) in [
            (CHANGED_ELSEWHERE, Asks::ChangedElsewhere),
            (WOULD_TELL, Asks::WouldTell),
            (LOSES_SOMETHING, Asks::LosesSomething),
            (WHOLE_SERIES, Asks::WholeSeries),
            ("would_come_back", Asks::WouldComeBack),
            ("would_come_back 20270112", Asks::WouldComeBack),
            (WHICH_OCCURRENCE, Asks::WhichMeeting),
            (FATE_UNKNOWN, Asks::WasItDone),
            ("something newer", Asks::Unknown),
        ] {
            assert_eq!(Asks::of(Some(word), account), asks);
        }
        for (word, server_may_tell) in [(INVITATIONS_UNDECIDED, false), (SERVER_MAY_TELL, true)] {
            assert_eq!(
                Asks::of(Some(word), account),
                Asks::WhoTells {
                    server_may_tell,
                    account
                }
            );
        }
        assert_eq!(Asks::of(None, account), Asks::Unknown);
    }

    #[test]
    fn only_an_answer_to_the_question_changes_the_call() {
        let call = deletion();
        let tell = |choice| Decision::Tell {
            choice,
            always: false,
        };
        let who = Asks::WhoTells {
            server_may_tell: true,
            account: None,
        };
        let by_mail = tell(TellingChoice::ByMail);
        let now = |asks, decision| telling(decided(&call, account(7), asks, decision, &[]));
        assert_eq!(
            now(Asks::ChangedElsewhere, Decision::GoOn),
            Some(Telling::Nobody)
        );
        assert_eq!(now(Asks::WasItDone, Decision::GoOn), Some(Telling::Nobody));
        assert_eq!(now(Asks::WouldTell, Decision::GoOn), Some(Telling::People));
        // An account that is to be silent for good hears its yes for the server alone; what holds for another one is nothing to it.
        for (always, expected) in [
            ((7, TellingChoice::Nobody), Telling::ByServerOnly),
            ((7, TellingChoice::ByMail), Telling::People),
            ((8, TellingChoice::Nobody), Telling::People),
        ] {
            let always = [(account(always.0), always.1)];
            let call = decided(&call, account(7), Asks::WouldTell, Decision::GoOn, &always);
            assert_eq!(telling(call), Some(expected));
        }
        let chosen = Telling::Chosen(TellingChoice::ByMail);
        assert_eq!(now(who, by_mail), Some(chosen));
        assert_eq!(now(who, Decision::GoOn), None);
        assert_eq!(now(Asks::WouldTell, by_mail), None);
        for asks in [
            Asks::LosesSomething,
            Asks::WholeSeries,
            Asks::WouldComeBack,
            Asks::WhichMeeting,
            Asks::MailedInstead,
            Asks::Unknown,
        ] {
            assert_eq!(now(asks, Decision::GoOn), None);
        }
    }

    #[test]
    fn an_answer_about_a_move_leaves_what_was_said_before() {
        let silent = Telling::Chosen(TellingChoice::Nobody);
        let by_mail = Telling::Chosen(TellingChoice::ByMail);
        let call = |telling, called_off| {
            ItemCall::Move(my_mail_model::MoveCall {
                from: "c-main".parse().unwrap(),
                event: "event-1".parse().unwrap(),
                account: Some(account(8)),
                to: "c-club".parse().unwrap(),
                key: my_mail_model::NewItemKey::random(Timestamp::from_unix_millis(0)),
                telling,
                called_off,
                at: Timestamp::from_unix_millis(0),
            })
        };
        let decides = |telling, here, asks, decision, always: &[(AccountId, TellingChoice)]| {
            let call = call(telling, Some(here));
            match decided(&call, account(7), asks, decision, always) {
                Some(ItemCall::Move(call)) => (call.telling, call.telling_here()),
                other => panic!("{other:?}"),
            }
        };
        let told = |asks, decision| decides(Telling::People, silent, asks, decision, &[]);
        let who = Asks::WhoTells {
            server_may_tell: true,
            account: None,
        };
        let choice = TellingChoice::ByMail;
        let tell = Decision::Tell {
            choice,
            always: false,
        };
        assert_eq!(told(who, tell), (Telling::Chosen(choice), silent));
        let go_on = Decision::GoOn;
        assert_eq!(told(Asks::WasItDone, go_on), (Telling::People, silent));
        assert_eq!(told(Asks::WouldTell, go_on), (Telling::People, by_mail));
        let both = decides(silent, silent, Asks::WouldTell, go_on, &[]);
        assert_eq!(both, (by_mail, by_mail), "nothing is asked again");

        // An account that is to be silent for good is told only by a server that can't keep quiet, in either direction and for both.
        let only = Telling::ByServerOnly;
        let never = |number| (account(number), TellingChoice::Nobody);
        for (always, expected) in [
            (vec![never(7)], (by_mail, only)),
            (vec![never(8)], (only, by_mail)),
            (vec![never(7), never(8)], (only, only)),
            (
                vec![(account(7), TellingChoice::ByMail)],
                (by_mail, by_mail),
            ),
        ] {
            let told = decides(silent, silent, Asks::WouldTell, go_on, &always);
            assert_eq!(told, expected, "{always:?}");
        }

        // "Nobody" is about all of it, whatever was answered before for the other calendar.
        let nobody = Decision::Tell {
            choice: TellingChoice::Nobody,
            always: false,
        };
        for (there, here) in [
            (Telling::People, by_mail),
            (by_mail, Telling::People),
            (Telling::People, Telling::People),
            (by_mail, by_mail),
        ] {
            let told = decides(there, here, who, nobody, &[]);
            assert_eq!(told, (silent, silent), "{there:?} {here:?}");
        }
        // But for what always holds.
        let always = |number| [(account(number), TellingChoice::ByMail)];
        let told = decides(Telling::People, by_mail, who, nobody, &always(7));
        assert_eq!(told, (silent, by_mail));
        let told = decides(by_mail, Telling::People, who, nobody, &always(8));
        assert_eq!(told, (by_mail, silent));
    }

    #[test]
    fn what_came_by_mail_is_an_answer_or_a_change() {
        let item = |answer, title: Option<&str>| {
            let first = my_mail_model::Day::EPOCH;
            let draft = title.map(|title| {
                Box::new(my_mail_model::EventDraft {
                    time: my_mail_model::EventTime::AllDay {
                        first,
                        until: first.plus(1),
                    },
                    says: my_mail_model::EventWish {
                        title: Some(title.to_owned()),
                        ..my_mail_model::EventWish::default()
                    },
                })
            });
            WaitingItem {
                id: ItemChangeId::from_raw(1).unwrap(),
                step: 1,
                account: account(1),
                event: None,
                contact: None,
                group: None,
                call: ItemCall::Event(EventCall {
                    calendar: "calendar-1".parse().unwrap(),
                    work: EventWork::Take {
                        seen: None,
                        key: my_mail_model::NewItemKey::random(Timestamp::from_unix_millis(0)),
                        came: Box::new(my_mail_model::CameByMail {
                            text: String::new(),
                            delegates: Vec::new(),
                        }),
                        from: "ann@example.com".parse().unwrap(),
                        is_checked: false,
                        by: my_mail_model::TakenBy::User,
                        answer,
                        shown: draft,
                    },
                    telling: Telling::People,
                    at: Timestamp::from_unix_millis(0),
                }),
                state: ItemState::Ready,
                due_at: None,
                retry_at: None,
                problem: None,
                needed_by: Vec::new(),
                is_import: false,
                told: ToldGuests::default(),
                told_before: ToldGuests::default(),
                is_mailed_instead: false,
                begun_at: None,
                late_told: None,
                moves: Vec::new(),
            }
        };
        let yes = Some(my_mail_model::Reply::new(my_mail_model::Answer::Accepted));
        let answer = item(yes, Some("Q1\u{202e} planning"));
        assert_eq!(deed(&answer.call), Deed::Answer);
        // A stranger's title is cleaned, as everywhere.
        assert_eq!(
            name(&answer, &[]),
            my_mail_model::Subject::new("Q1\u{202e} planning").as_str()
        );
        let change = item(None, None);
        assert_eq!(
            (deed(&change.call), name(&change, &[])),
            (Deed::Change, String::new())
        );
        // An answer that went out by mail instead is not offered again; any other refusal is.
        let refused = |is_mailed_instead| WaitingItem {
            state: ItemState::Failed,
            problem: Some("QuotaExceeded: full".to_owned()),
            is_mailed_instead,
            ..answer.clone()
        };
        assert_eq!(stands(&refused(true)), Stands::Asks(Asks::MailedInstead));
        assert_eq!(stands(&refused(false)), Stands::Failed(WhyNot::NoRoom));
    }

    #[test]
    fn only_a_move_that_left_nothing_behind_begins_anew() {
        for why in [WhyNot::Refused, WhyNot::NoRoom, WhyNot::CalendarGone] {
            assert!(begins_anew(Stands::Failed(why)), "{why:?}");
        }
        for why in [
            WhyNot::NoAnswer,
            WhyNot::NotSeen,
            WhyNot::BothStay,
            WhyNot::Unsettled,
        ] {
            assert!(!begins_anew(Stands::Failed(why)), "{why:?}");
        }
        assert!(begins_anew(Stands::Asks(Asks::ChangedElsewhere)));
        assert!(begins_anew(Stands::Asks(Asks::WouldComeBack)));
        assert!(!begins_anew(Stands::Asks(Asks::WasItDone)));
        assert!(!begins_anew(Stands::Asks(Asks::LosesSomething)));
        let on_its_way = Stands::OnItsWay {
            undo_until: None,
            retry_at: None,
        };
        assert!(!begins_anew(on_its_way));
    }

    #[test]
    fn a_move_is_late_after_a_day_and_nothing_else_ever_is() {
        let day = 86_400_000;
        let at = Timestamp::from_unix_millis;
        let waiting = |begun_at, moved: bool, stands| Waiting {
            told: WaitingChange {
                id: ItemChangeId::from_raw(1).unwrap(),
                step: 1,
                account: account(1),
                key: None,
                title: String::new(),
                deed: Deed::Move,
                stands,
                guests: 0,
                needed_by: Vec::new(),
                told: ToldGuests::default(),
                told_before: ToldGuests::default(),
                moved: moved.then(|| Moving {
                    events: Vec::new(),
                    is_series: false,
                    from: None,
                    to: None,
                    come_back: Vec::new(),
                    has_begun: true,
                    is_late: false,
                    is_said: false,
                    begins_anew: false,
                }),
            },
            call: deletion(),
            kept: None,
            begun_at,
            is_known: false,
        };
        let goes = Stands::OnItsWay {
            undo_until: None,
            retry_at: None,
        };
        let begun = Some(at(1_000));
        assert!(!waiting(begun, true, goes).is_late(at(999 + day)));
        assert!(waiting(begun, true, goes).is_late(at(1_000 + day)));
        // It never got to a server, stopped, or is no move.
        assert!(!waiting(None, true, goes).is_late(at(9 * day)));
        let stopped = Stands::Failed(WhyNot::Refused);
        assert!(!waiting(begun, true, stopped).is_late(at(9 * day)));
        assert!(!waiting(begun, false, goes).is_late(at(9 * day)));
        // Or the user knows.
        let mut known = waiting(begun, true, goes);
        known.is_known = true;
        assert!(!known.is_late(at(9 * day)));
    }

    #[test]
    fn only_mail_the_user_does_not_know_of_is_news() {
        let mail = |invited, called_off| ToldGuests {
            invited,
            called_off,
        };
        assert!(!is_news(mail(false, false), mail(false, false)));
        assert!(!is_news(mail(true, true), mail(true, true)));
        assert!(!is_news(mail(false, true), mail(true, true)));
        assert!(is_news(mail(true, false), mail(false, true)));
        assert!(is_news(mail(false, true), mail(true, false)));
        assert_eq!(both(mail(true, false), mail(false, true)), mail(true, true));
    }

    #[test]
    fn of_a_move_between_two_accounts_nobody_knows_which_server_leaves_it_open() {
        let [here, there] = [1, 2].map(account);
        let to = |account| {
            ItemCall::Move(my_mail_model::MoveCall {
                from: "calendar-1".parse().unwrap(),
                event: "event-1".parse().unwrap(),
                account,
                to: "calendar-2".parse().unwrap(),
                key: my_mail_model::NewItemKey::random(Timestamp::from_unix_millis(0)),
                telling: Telling::People,
                called_off: None,
                at: Timestamp::from_unix_millis(0),
            })
        };
        assert_eq!(asker(&deletion(), here), Some(here));
        assert_eq!(asker(&to(None), here), Some(here));
        assert_eq!(asker(&to(Some(there)), here), None);
    }
}
