//! What the user wants of calendars and contacts and the server does not have yet. Every change is one call, stored with everything it
//! says before it is made, and **the same value handed in again is the same call**: what was asked once is never changed or
//! dropped until it has an outcome.
//!
//! A change waits for the earlier ones about the same series, and for the calendar it needs. That is asked of the rows each
//! time, so nothing can go stale. An event that is deleted before any server was asked for it never goes out. What an outcome says, the end of the change and what follows for the later ones is one
//! transaction (`outcomes.rs`).

use std::collections::BTreeSet;

use my_mail_model::{
    AccountId, CalendarCall, CalendarId, CalendarWork, ContactCall, ContactGroupId, ContactId,
    ContactPlaceId, EventCall, EventKind, EventSeen, EventWork, ItemChangeId, Kept, MoveCall,
    NewItemKey, RemoteId, Timestamp,
};
use rusqlite::params;

use super::again;
use super::files;
use super::handed::{self, ToldGuests};
use super::large::{Safe, columns};
use super::outcomes::ItemEnd;
use super::rows::{self, ChangeRow, EventRow};
use super::saw;
use super::saw::EventSight;
use super::seen::{self, Words};
use super::shown::{self, Touched};
use crate::actions::pace;
use crate::contacts::changes as contacts;
use crate::contacts::shown::Touched as TouchedContacts;
use crate::db::Db;
use crate::meeting_orders::takes;
use crate::{Store, StoreError};

/// One thing that is to be written to a calendar or an address book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemCall {
    /// To an event.
    Event(EventCall),
    /// An event goes to another calendar.
    Move(MoveCall),
    /// To the calendars themselves.
    Calendar(CalendarCall),
    /// To contacts and their groups.
    Contact(ContactCall),
}

impl ItemCall {
    const fn kind(&self) -> &'static str {
        match self {
            Self::Event(_) => "event",
            Self::Move(_) => "move",
            Self::Calendar(_) => "calendar",
            Self::Contact(_) => "contact",
        }
    }

    pub(crate) fn to_text(&self) -> Option<String> {
        match self {
            Self::Event(call) => call.to_stored(),
            Self::Move(call) => call.to_stored(),
            Self::Calendar(call) => call.to_stored(),
            Self::Contact(call) => call.to_stored(),
        }
        .ok()
    }

    pub(crate) fn from_text(kind: &str, text: &str) -> Option<Self> {
        match kind {
            "event" => EventCall::from_stored(text).ok().map(Self::Event),
            "move" => MoveCall::from_stored(text).ok().map(Self::Move),
            "calendar" => CalendarCall::from_stored(text).ok().map(Self::Calendar),
            "contact" => ContactCall::from_stored(text).ok().map(Self::Contact),
            _ => None,
        }
    }

    pub(crate) const fn key(&self) -> Option<&NewItemKey> {
        match self {
            Self::Event(EventCall {
                work:
                    EventWork::Create { key, .. }
                    | EventWork::Cut { key, .. }
                    | EventWork::Take {
                        seen: None, key, ..
                    },
                ..
            })
            | Self::Move(MoveCall { key, .. })
            | Self::Calendar(CalendarCall {
                work: CalendarWork::Create { key, .. },
                ..
            }) => Some(key),
            Self::Contact(call) => call.key(),
            Self::Event(_) | Self::Calendar(_) => None,
        }
    }

    /// Whether the text that goes with it is that of a plan the user agreed to, and not that of the event.
    pub(crate) const fn has_plan(&self) -> bool {
        matches!(
            self,
            Self::Move(_)
                | Self::Event(EventCall {
                    work: EventWork::Cut { .. } | EventWork::End { .. },
                    ..
                })
        )
    }

    /// Whether anything has to go with it.
    pub(crate) const fn needs_kept(&self) -> bool {
        if let Self::Contact(call) = self {
            return call.work.seen().is_some();
        }
        !matches!(
            self,
            Self::Calendar(_)
                | Self::Event(EventCall {
                    // What comes by mail is judged against what the server has.
                    work: EventWork::Create { .. } | EventWork::Take { .. },
                    ..
                })
        )
    }

    /// The same about an event or a calendar with another id.
    pub(crate) fn renamed(&self, from: &RemoteId, to: &RemoteId) -> Self {
        match self {
            Self::Event(call) => Self::Event(call.renamed(from, to)),
            Self::Move(call) => Self::Move(call.renamed(from, to)),
            Self::Calendar(call) => Self::Calendar(call.renamed(from, to)),
            // What contacts are known by changes with them (`contacts/news.rs`).
            Self::Contact(call) => Self::Contact(call.clone()),
        }
    }
}

/// Where a change stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemState {
    /// Undo can still take it back.
    Held,
    /// It goes to the server as soon as nothing stands before it.
    Ready,
    /// The server was asked, and has not answered.
    Asked,
    /// The user has to decide.
    Question,
    /// It did not work.
    Failed,
}

impl ItemState {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Ready => "ready",
            Self::Asked => "asked",
            Self::Question => "question",
            Self::Failed => "failed",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        [
            Self::Held,
            Self::Ready,
            Self::Asked,
            Self::Question,
            Self::Failed,
        ]
        .into_iter()
        .find(|state| state.name() == name)
    }
}

/// A change to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewItemChange {
    /// The account it is asked of.
    pub account: AccountId,
    /// What is to be done.
    pub call: ItemCall,
    /// What was kept of the event or contact as the user saw it: of the series for a change of all of it ([`OpenEvent::series`](super::OpenEvent::series)), or the plan's text for a cut, an end and a move. `None` for something
    /// new, and for what no server has yet.
    pub kept: Option<Kept>,
}

/// What became of changes that were to be stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemsAdded {
    /// They are stored, as this step.
    Step(i64),
    /// The event is being moved: nothing else can be changed about it until that is over.
    StillMoving,
    /// Somebody else wrote to the event since the user saw it ([`Store::add_seen_change`]). Nothing is stored.
    Changed,
    /// The event, the calendar, or somebody a change of contacts names is not there any more, or is just being deleted.
    Gone,
}

/// A change that waits, failed, or asks something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingItem {
    /// Which one.
    pub id: ItemChangeId,
    /// What was done at once has one number.
    pub step: i64,
    /// The account.
    pub account: AccountId,
    /// The event in question, as it is stored here.
    pub event: Option<my_mail_model::EventId>,
    /// The contact in question, for a change of contacts.
    pub contact: Option<ContactId>,
    /// The group.
    pub group: Option<ContactGroupId>,
    /// What is to be done.
    pub call: ItemCall,
    /// Where it stands.
    pub state: ItemState,
    /// Until when Undo can take it back.
    pub due_at: Option<Timestamp>,
    /// When it is tried again.
    pub retry_at: Option<Timestamp>,
    /// Why it stopped, in the core's words.
    pub problem: Option<String>,
    /// The other changes that would go with it if it were let go, as they are about what it makes.
    pub needed_by: Vec<ItemChangeId>,
    /// It is one of an import ([`Store::send_import_thing`]): when it stops nobody is asked, and what became of it is told there.
    pub is_import: bool,
    /// What guests may have got of it already; nothing where nobody was to hear of it. Whoever lets it go is told so.
    pub told: ToldGuests,
    /// What guests may have got already of the same with a change that is let go, and would get a second time with this one.
    pub told_before: ToldGuests,
    /// The calendar refused the user's answer to a meeting, and it went out by mail instead. It can't be tried again: the server would tell the
    /// organiser a second time.
    pub is_mailed_instead: bool,
    /// Since when something of it may be done, as it is planned now; `None` when nothing of it was ever asked for.
    pub begun_at: Option<Timestamp>,
    /// What the user knows of it going on for long ([`Store::note_late`]); `None`: nothing.
    pub late_told: Option<LateTold>,
    /// For a move: the event, and the meetings of its series that have a row of their own. What is shown of any of them is about it.
    pub moves: Vec<my_mail_model::EventId>,
}

/// What the user knows of a move that goes on for long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LateTold {
    /// It was said once, in passing.
    Said,
    /// They read what stands over the event, and said so.
    Known,
}

/// What came of [`Store::let_item_change_go_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LetGone {
    /// It is gone, with those the user agreed to.
    Gone,
    /// It is on its way.
    OnItsWay,
    /// Others need it that the user was not told of: nothing was done.
    MoreGoes,
}

/// What came of [`Store::exchange_item_change`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exchanged {
    /// The other one was to be stored. Only with [`ItemsAdded::Step`] it was; after anything else all is as it was before.
    Added(ItemsAdded),
    /// The first one is on its way, or over: nothing was done.
    TooLate,
    /// Others need it that the user was not told of: nothing was done.
    MoreGoes,
}

/// A change whose turn it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemToAsk {
    /// Which one.
    pub id: ItemChangeId,
    /// The account it is done in, for a move the one the event is in: ids in the call are unique only within it.
    pub account: AccountId,
    /// The calendar; `None` for one that is still to be made.
    pub calendar: Option<CalendarId>,
    /// The address book, for a change of contacts.
    pub place: Option<ContactPlaceId>,
    /// What is to be done.
    pub call: ItemCall,
    /// It was asked for before, in these words or in others, and may have been done.
    pub is_open: bool,
    /// The event became another one since this was agreed to: it has to be planned again ([`Store::plan_item_change`]) before it
    /// can be asked.
    pub has_to_be_planned: bool,
}

/// A change the server is about to be asked for. It is on the disk that it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedItem {
    /// The call, always the same value.
    pub call: ItemCall,
    /// What goes with it.
    pub kept: Option<Kept>,
    /// When it was asked for before: in these words or in others, with this change or with another one that would have sent the same to
    /// the same people. `None` only when no server ever was: then alone it is asked as something new, and otherwise looked for first.
    pub last_at: Option<Timestamp>,
}

/// After so many answers about a change that led to nothing it is given up.
pub const MOST_TRIES: u32 = 5;

/// Why a change stopped: what is kept of the event for asking the server in the same words again is lost on this computer. When it
/// was asked before, the event is read again ([`Store::events_to_read`]), and then the change is over or a question
/// ([`FATE_UNKNOWN`](super::FATE_UNKNOWN)); until that, trying again only has it read.
pub const KEPT_LOST: &str = "kept_lost";

impl Store {
    /// Stores what the user did as one step. Until `due_at` it can be undone as a whole. It is on the disk when this returns.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; nothing is stored then.
    pub async fn add_item_changes(
        &self,
        changes: Vec<NewItemChange>,
        due_at: Option<Timestamp>,
    ) -> Result<ItemsAdded, StoreError> {
        self.step_with(Safe::AtOnce, changes, move |db, changes| {
            add(db, changes, due_at)
        })
        .await
    }

    /// What there is to see of an event now, for [`Self::add_seen_change`]. `None` when it is not there any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn event_sight(
        &self,
        event: my_mail_model::EventId,
    ) -> Result<Option<EventSight>, StoreError> {
        self.call(move |connection, path| EventSight::of(Db::new(connection, path), event.raw()))
            .await
    }

    /// Stores a change of an event the user saw as `sight`. Nobody else may have written to it since: then nothing is stored, and it is
    /// [`ItemsAdded::Changed`]. That an earlier change of their own reached the server meanwhile is no difference: this one goes with what
    /// is known of the event now.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_seen_change(
        &self,
        change: NewItemChange,
        event: my_mail_model::EventId,
        sight: EventSight,
        due_at: Option<Timestamp>,
    ) -> Result<ItemsAdded, StoreError> {
        self.step_with(Safe::AtOnce, vec![change], move |db, changes| {
            add_seen(db, changes, event, &sight, due_at)
        })
        .await
    }

    /// Stores what was written in a form, as [`Self::add_seen_change`] or, without an event the user saw, [`Self::add_item_changes`] does,
    /// and ends the draft with it, which only waits for Undo from then on: whatever happens, it is there once, as one or as the other, and nobody is invited twice.
    /// When the draft is not there any more it was sent already, or its account is gone: then nothing is stored, and it is
    /// [`ItemsAdded::Gone`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn send_event_draft(
        &self,
        draft: i64,
        change: NewItemChange,
        seen: Option<(my_mail_model::EventId, EventSight)>,
        due_at: Option<Timestamp>,
    ) -> Result<ItemsAdded, StoreError> {
        self.step_with(Safe::AtOnce, vec![change], move |db, changes| {
            if !db.exists(
                "SELECT 1 FROM event_drafts WHERE id = ?1 AND sent_step IS NULL",
                [draft],
            )? {
                return Ok(ItemsAdded::Gone);
            }
            let added = match &seen {
                Some((event, sight)) => add_seen(db, changes, *event, sight, due_at)?,
                None => add(db, changes, due_at)?,
            };
            if let ItemsAdded::Step(step) = added {
                let can_come_back = db.run(
                    "UPDATE event_drafts SET sent_step = ?2 WHERE id = ?1 \
                     AND EXISTS (SELECT 1 FROM item_changes WHERE step = ?2 AND state = 'held')",
                    params![draft, step],
                )?;
                if can_come_back == 0 {
                    db.run("DELETE FROM event_drafts WHERE id = ?1", [draft])?;
                }
            }
            Ok(added)
        })
        .await
    }

    /// Takes a step back, and keeps what was sent with it from a form as a draft again, under the number it had: that number comes back
    /// with it. Whether it was taken back is as with [`Self::undo_item_step`]: when it is too late there is no draft either.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn undo_sent_draft(&self, step: i64) -> Result<(bool, Option<i64>), StoreError> {
        self.durable_step(move |db| {
            // It would go with its change.
            let draft: Option<i64> = db.first(
                "UPDATE event_drafts SET sent_step = NULL WHERE sent_step = ?1 RETURNING id",
                [step],
                |row| row.get(0),
            )?;
            if undo(db, step)? {
                return Ok((true, draft));
            }
            if let Some(draft) = draft {
                db.run(
                    "UPDATE event_drafts SET sent_step = ?2 WHERE id = ?1",
                    params![draft, step],
                )?;
            }
            Ok((false, None))
        })
        .await
    }

    /// The mail guests may have got already of what this change would bring, with another one that was let go or has no certain end.
    /// Whoever wishes the same anew is told so first. Nothing is stored.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn told_before(&self, change: NewItemChange) -> Result<ToldGuests, StoreError> {
        // What is kept of the event says nothing about it, and can be large.
        let change = NewItemChange {
            kept: None,
            ..change
        };
        self.step(move |db| {
            db.run("SAVEPOINT only_looked_at", [])?;
            let told = add(db, std::slice::from_ref(&change), None).and_then(|added| match added {
                ItemsAdded::Step(step) => match ChangeRow::of(db, step)? {
                    Some(change) => handed::with_others(db, &change),
                    None => Ok(ToldGuests::default()),
                },
                ItemsAdded::StillMoving | ItemsAdded::Changed | ItemsAdded::Gone => {
                    Ok(ToldGuests::default())
                }
            });
            db.run("ROLLBACK TO only_looked_at", [])?;
            db.run("RELEASE only_looked_at", [])?;
            told
        })
        .await
    }

    /// Takes a step back. `false` when it is too late: something of it was already asked, or something later goes by it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn undo_item_step(&self, step: i64) -> Result<bool, StoreError> {
        self.durable_step(move |db| undo(db, step)).await
    }

    /// Everything that waits, failed or asks something, in the order the user did it.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn waiting_items(&self) -> Result<Vec<WaitingItem>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let changes = ChangeRow::all(db)?;
            let placed = Placed::all(db, &changes)?;
            placed.iter().map(|one| waiting(db, one, &placed)).collect()
        })
        .await
    }

    /// The changes of calendars and events whose turn it is; those of contacts are [`Store::contact_changes_to_ask`]. One that waits
    /// for a time further ahead than anything ever waits got it while the clock was set ahead, and is due.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn items_to_ask(&self, now: Timestamp) -> Result<Vec<ItemToAsk>, StoreError> {
        self.step(move |db| to_ask(db, now, Queue::Calendars)).await
    }

    /// The changes of contacts and groups whose turn it is, as [`Store::items_to_ask`]: another engine asks for them.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn contact_changes_to_ask(
        &self,
        now: Timestamp,
    ) -> Result<Vec<ItemToAsk>, StoreError> {
        self.step(move |db| to_ask(db, now, Queue::Contacts)).await
    }

    /// Puts back what an account's work on calendars was asking for when it ended, with my-mail or by itself; how many. The next time it is
    /// asked as something that may have been done. **Before the first request**, when nobody waits for an answer any more: what
    /// is on its way is handed out to nobody.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_changes_after_start(&self, account: AccountId) -> Result<usize, StoreError> {
        self.step(move |db| after_start(db, account, Queue::Calendars))
            .await
    }

    /// The same for an account's work on contacts, as [`Store::item_changes_after_start`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn contact_changes_after_start(
        &self,
        account: AccountId,
    ) -> Result<usize, StoreError> {
        self.step(move |db| after_start(db, account, Queue::Contacts))
            .await
    }

    /// Notes that the server is asked for a change now, and hands it out. `None` when it is not its turn. It is on the disk
    /// when this returns, so the request may go out.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]: then nothing may be asked.
    pub async fn ask_item_change(
        &self,
        id: ItemChangeId,
        now: Timestamp,
    ) -> Result<Option<AskedItem>, StoreError> {
        // Whether its text can be read is known before anybody notes that the server was asked.
        let named = self
            .call(move |connection, path| {
                let db = Db::new(connection, path);
                let change = ChangeRow::of(db, id.raw())?;
                change.map_or(Ok(Words::default()), |change| words_of(db, &change))
            })
            .await?;
        let text = match self.whole_words(named.clone()).await? {
            Ok(text) => text,
            Err(hash) => {
                self.forget_file(hash).await?;
                return Ok(None);
            }
        };
        let Some((asked, words)) = self.durable_step(move |db| ask(db, id, now)).await? else {
            return Ok(None);
        };
        if words == named {
            return Ok(Some(AskedItem {
                kept: text,
                ..asked
            }));
        }
        self.with_text(asked, words).await
    }

    /// The new plan of a change that has to be planned again and asks nothing new of the user. What the plan was made from is stored before
    /// ([`Store::put_read_event`]). Where that is not what the user saw when they made the change, somebody else wrote it: the change asks, and
    /// this is [`ItemEnd::Question`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn plan_item_change(
        &self,
        id: ItemChangeId,
        kept: Kept,
    ) -> Result<ItemEnd, StoreError> {
        self.step_with(Safe::AtOnce, kept, move |db, kept| {
            let is_to_plan = |change: &ChangeRow| !change.has_begun && change.call.has_plan();
            let Some(change) = ChangeRow::of(db, id.raw())?.filter(is_to_plan) else {
                return Ok(ItemEnd::Unknown);
            };
            if !saw::is_untouched(db, &change)? {
                stop(db, change.id, ItemState::Question, super::CHANGED_ELSEWHERE)?;
                return Ok(ItemEnd::Question);
            }
            keep(db, change.id, Some(kept))?;
            Ok(ItemEnd::GoesOn)
        })
        .await
    }

    /// It was not done, or nobody knows whether it was: the server is asked for the same again from `retry_at` on.
    ///
    /// `is_about_it` says that the server answered about this very change. After [`MOST_TRIES`] of these it is given up, and
    /// stays as failed. A server that is busy or away, a lost connection or a missing sign-in never end a change, however long
    /// that lasts. Says where the change stands now; `None` when it was not on its way. One that may have been done before
    /// ([`Store::item_change_doubted`]) can be a question then.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_again(
        &self,
        id: ItemChangeId,
        retry_at: Timestamp,
        problem: Option<String>,
        is_about_it: bool,
    ) -> Result<Option<ItemState>, StoreError> {
        self.durable_step(move |db| again(db, id.raw(), retry_at, problem.as_deref(), is_about_it))
            .await
    }

    /// The same when **nobody knows whether it was done**, so that people may have heard of it. Of an answer to a meeting
    /// ([`Store::take_meeting`]) that is remembered: when it is given up later, no mail goes to an organiser whom the server may have told, and
    /// the change is a question ([`FATE_UNKNOWN`](super::FATE_UNKNOWN)).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_doubted(
        &self,
        id: ItemChangeId,
        retry_at: Timestamp,
        problem: Option<String>,
        is_about_it: bool,
    ) -> Result<Option<ItemState>, StoreError> {
        self.durable_step(move |db| {
            takes::doubt(db, id.raw())?;
            again(db, id.raw(), retry_at, problem.as_deref(), is_about_it)
        })
        .await
    }

    /// The server was asked and cannot say yet whether an **earlier** request did it, and nothing was done by this one. So it does not
    /// count as asked: `last_at` is when it was asked before that ([`AskedItem::last_at`]), and the time until the server has to know
    /// goes on running from there. Without this it would never end. After a crash in between it only takes longer once.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_not_known_yet(
        &self,
        id: ItemChangeId,
        retry_at: Timestamp,
        last_at: Timestamp,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let asked = |change: &ChangeRow| change.state == ItemState::Asked;
            let Some(change) = ChangeRow::of(db, id.raw())?.filter(asked) else {
                return Ok(());
            };
            db.run(
                "UPDATE item_changes SET state = 'ready', retry_at = ?2 WHERE id = ?1",
                params![id.raw(), retry_at.unix_millis()],
            )?;
            handed::not_counted(db, &change, last_at)
        })
        .await
    }

    /// Nothing of the change was done, and asking again would not help. It stays until the user tries again or lets it go. An answer to
    /// a meeting that waited for it ([`Store::take_meeting`]) goes to the organiser all the same, unless an earlier try may have told them: then
    /// it is a question, as in [`Store::item_change_doubted`].
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_failed(
        &self,
        id: ItemChangeId,
        problem: String,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| failed(db, id.raw(), &problem))
            .await
    }

    /// The same for a cut whose new series was made and **is certainly deleted again**. Nothing may be made under its key once more, so the next
    /// try gets another ([`Store::retry_item_change`], [`Store::replace_item_change`]). Never after an outcome nobody knows: what may be there
    /// is only found by its key.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_taken_back(
        &self,
        id: ItemChangeId,
        problem: String,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            again::taken_back(db, id.raw())?;
            failed(db, id.raw(), &problem)
        })
        .await
    }

    /// Something has to be asked before the change can be made. What was handed out for it stays known: an earlier try can have been done.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_question(
        &self,
        id: ItemChangeId,
        problem: String,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| stop(db, id.raw(), ItemState::Question, &problem))
            .await
    }

    /// The same when it was handed out as something new ([`AskedItem::last_at`] is `None`), and **refused on this computer before anything of it was
    /// sent**: guests got no mail by it, and what the user decides goes out as something new.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn item_change_not_sent(
        &self,
        id: ItemChangeId,
        problem: String,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let asked = |change: &ChangeRow| change.state == ItemState::Asked;
            if let Some(change) = ChangeRow::of(db, id.raw())?.filter(asked) {
                handed::not_sent(db, &change)?;
            }
            stop(db, id.raw(), ItemState::Question, &problem)
        })
        .await
    }

    /// Notes what the user knows of a change that goes on for long. Who said that they know it isn't told as less. Nothing happens when it is
    /// over.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn note_late(&self, id: ItemChangeId, told: LateTold) -> Result<(), StoreError> {
        let sql = match told {
            LateTold::Said => {
                "UPDATE item_changes SET late_told = 'said' WHERE id = ?1 AND late_told IS NULL"
            }
            LateTold::Known => "UPDATE item_changes SET late_told = 'known' WHERE id = ?1",
        };
        self.durable_step(move |db| {
            db.run(sql, [id.raw()])?;
            Ok(())
        })
        .await
    }

    /// Tries a failed change again, as the same call; a cut whose new series was taken back makes it under another key. One that may have been done and can't be asked in the same words any more
    /// ([`KEPT_LOST`]) is looked for instead. Nothing happens to an answer that went out by mail in its place, when its server would tell
    /// the organiser once more ([`WaitingItem::is_mailed_instead`]).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn retry_item_change(&self, id: ItemChangeId) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let Some(change) = ChangeRow::of(db, id.raw())? else {
                return Ok(());
            };
            if change.is_lost() {
                return super::large::read_again(db, &change);
            }
            if takes::is_final(db, &change)? {
                return Ok(());
            }
            if change.state == ItemState::Failed && again::under_a_new_key(db, &change)? {
                // What was handed out under the old key stays written: whoever heard of it did.
                db.run(
                    "UPDATE item_changes SET began = 0, plan = plan + 1, stage = 0 WHERE id = ?1",
                    [id.raw()],
                )?;
            }
            db.run(
                "UPDATE item_changes SET state = 'ready', tries = 0, retry_at = NULL, problem = NULL \
                 WHERE id = ?1 AND state = 'failed'",
                [id.raw()],
            )?;
            touch(db, id.raw())?;
            end_without_words(db, id.raw())
        })
        .await
    }

    /// What the user decided about a change that failed or asked something: another call takes its place, which was never
    /// made. `false` when it is on its way. When anything was ever asked for it, the server is still asked as if it could have been
    /// done, whatever became of it.
    ///
    /// Without `kept` it is compared with what is known of the event or the contact now: a contact that is to be deleted after it is
    /// nowhere to be opened.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn replace_item_change(
        &self,
        id: ItemChangeId,
        call: ItemCall,
        kept: Option<Kept>,
    ) -> Result<bool, StoreError> {
        self.step_with(Safe::AtOnce, kept, move |db, kept| {
            replace(db, id.raw(), &call, kept.as_ref())
        })
        .await
    }

    /// Takes a change that failed or asked something away with those that need what it would have made, and stores another in its
    /// place, both or neither. The user was told of `others` ([`WaitingItem::needed_by`]): when more would go by now, nothing is done.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn exchange_item_change(
        &self,
        id: ItemChangeId,
        change: NewItemChange,
        others: Vec<ItemChangeId>,
    ) -> Result<Exchanged, StoreError> {
        self.step_with(Safe::AtOnce, vec![change], move |db, changes| {
            let Some(change) = ChangeRow::of(db, id.raw())? else {
                return Ok(Exchanged::TooLate);
            };
            // Nobody asked them about that, and the other one is made of what is known now.
            let is_hidden = saw::is_hidden(db, &change)?;
            // Whether the other one can be stored is only known without the first one, which comes back when it can't.
            db.run("SAVEPOINT exchanged", [])?;
            match let_go_with(db, id.raw(), Some(&others))? {
                LetGone::Gone => {}
                LetGone::OnItsWay => {
                    db.run("RELEASE exchanged", [])?;
                    return Ok(Exchanged::TooLate);
                }
                LetGone::MoreGoes => {
                    db.run("RELEASE exchanged", [])?;
                    return Ok(Exchanged::MoreGoes);
                }
            }
            let added = add(db, changes, None)?;
            match added {
                ItemsAdded::Step(step) if is_hidden => saw::hide(db, step)?,
                ItemsAdded::Step(_) => {}
                ItemsAdded::StillMoving | ItemsAdded::Changed | ItemsAdded::Gone => {
                    db.run("ROLLBACK TO exchanged", [])?;
                }
            }
            db.run("RELEASE exchanged", [])?;
            Ok(Exchanged::Added(added))
        })
        .await
    }

    /// What is known now of the event a change is about: a plan is made anew with it. `None` when there is none any more.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn item_kept(&self, id: ItemChangeId) -> Result<Option<Kept>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            match ChangeRow::of(db, id.raw())? {
                Some(change) => kept_now(db, &change),
                None => Ok(None),
            }
        })
        .await
    }

    /// The plan the user agreed to for a move or a cut that waits. `None` when it has none any more, and for every other change.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn item_plan(&self, id: ItemChangeId) -> Result<Option<Kept>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            match ChangeRow::of(db, id.raw())? {
                Some(change) if change.call.has_plan() => Ok(seen::of(db, change.id)?.kept),
                _ => Ok(None),
            }
        })
        .await
    }

    /// Gives up a change that failed or asked something, and those that need what it would have made. `false` when it is on
    /// its way.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn let_item_change_go(&self, id: ItemChangeId) -> Result<bool, StoreError> {
        self.durable_step(move |db| let_go(db, id.raw())).await
    }

    /// The same by a user who was told of `others` ([`WaitingItem::needed_by`]): when more would go by now, nothing is done.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn let_item_change_go_with(
        &self,
        id: ItemChangeId,
        others: Vec<ItemChangeId>,
    ) -> Result<LetGone, StoreError> {
        self.durable_step(move |db| let_go_with(db, id.raw(), Some(&others)))
            .await
    }
}

fn waiting(db: Db<'_>, one: &Placed<'_>, all: &[Placed<'_>]) -> Result<WaitingItem, StoreError> {
    let going = going_with(one, all);
    let is_mailed_instead = takes::is_final(db, one.change)?;
    let change = one.change.clone();
    let event = change.makes.or(change.event);
    let is_telling = match &change.call {
        ItemCall::Event(call) => call.telling.is_wanted(),
        ItemCall::Move(call) => call.tells_people(),
        ItemCall::Calendar(_) | ItemCall::Contact(_) => false,
    };
    let (told, told_before) = if is_telling {
        (
            handed::with(db, &change)?,
            handed::with_others(db, &change)?,
        )
    } else {
        (ToldGuests::default(), ToldGuests::default())
    };
    let begun_at = handed::first(db, &change)?;
    let late_told: Option<Option<String>> = db.first(
        "SELECT late_told FROM item_changes WHERE id = ?1",
        [change.id],
        |row| row.get(0),
    )?;
    let late_told = match late_told.flatten().as_deref() {
        None => None,
        Some("said") => Some(LateTold::Said),
        Some("known") => Some(LateTold::Known),
        Some(_) => return Err(db.invalid("item_changes", "late_told")),
    };
    let moves = moved_rows(db, &change)?;
    Ok(WaitingItem {
        id: rows::change_id(db, change.id)?,
        step: change.step,
        account: change.account,
        event: event.map(|event| rows::event_id(db, event)).transpose()?,
        contact: change
            .contact
            .map(|contact| crate::contacts::rows::contact_id(db, contact))
            .transpose()?,
        group: change
            .group
            .map(|group| crate::contacts::rows::group_id(db, group))
            .transpose()?,
        call: change.call,
        state: change.state,
        due_at: change.due_at,
        retry_at: change.retry_at,
        problem: change.problem,
        needed_by: going
            .iter()
            .skip(1)
            .map(|other| rows::change_id(db, other.change.id))
            .collect::<Result<_, _>>()?,
        is_import: crate::imports::things::is_of_import(db, one.change.id)?,
        told,
        told_before,
        is_mailed_instead,
        begun_at,
        late_told,
        moves,
    })
}

/// The rows of the event a move is about.
fn moved_rows(db: Db<'_>, change: &ChangeRow) -> Result<Vec<my_mail_model::EventId>, StoreError> {
    let Some(event) = change
        .event
        .filter(|_| matches!(change.call, ItemCall::Move(_)))
    else {
        return Ok(Vec::new());
    };
    let Some(root) = EventRow::of(db, event)? else {
        return Ok(Vec::new());
    };
    let parts = EventRow::parts(db, root.calendar, root.family())?;
    let all = std::iter::once(root.id).chain(parts.iter().map(|part| part.id));
    all.map(|id| rows::event_id(db, id)).collect()
}

/// What [`Store::item_change_again`] does.
fn again(
    db: Db<'_>,
    id: i64,
    retry_at: Timestamp,
    problem: Option<&str>,
    is_about_it: bool,
) -> Result<Option<ItemState>, StoreError> {
    let tries: Option<u32> = db.first(
        "UPDATE item_changes SET state = 'ready', retry_at = ?2, problem = ?3, tries = tries + ?4 \
         WHERE id = ?1 AND state = 'asked' RETURNING tries",
        params![id, retry_at.unix_millis(), problem, is_about_it],
        |row| row.get(0),
    )?;
    let Some(tries) = tries else {
        return Ok(None);
    };
    if tries < MOST_TRIES {
        return Ok(Some(ItemState::Ready));
    }
    stop(db, id, ItemState::Failed, problem.unwrap_or(""))?;
    if is_about_it && !takes::refused(db, id)? {
        stop(db, id, ItemState::Question, super::FATE_UNKNOWN)?;
        return Ok(Some(ItemState::Question));
    }
    Ok(Some(ItemState::Failed))
}

/// Writes the text that goes with a change, or takes it away.
pub(crate) fn keep(db: Db<'_>, change: i64, kept: Option<&Kept>) -> Result<(), StoreError> {
    let (text, file) = columns(kept);
    // What was written since belongs to the text before.
    db.run("DELETE FROM change_own WHERE change_id = ?1", [change])?;
    db.run(
        "UPDATE item_changes SET lost = NULL WHERE id = ?1 AND lost IS NOT NULL",
        [change],
    )?;
    match kept {
        Some(_) => db.run(
            "INSERT INTO change_kept (change_id, text, file) VALUES (?1, ?2, ?3) \
             ON CONFLICT (change_id) DO UPDATE SET text = excluded.text, file = excluded.file, unseen = excluded.unseen",
            params![change, text, file],
        )?,
        None => db.run("DELETE FROM change_kept WHERE change_id = ?1", [change])?,
    };
    Ok(())
}

/// What a change is about, found in the tables.
#[derive(Default)]
struct Place {
    calendar: Option<i64>,
    other: Option<i64>,
    event: Option<i64>,
    makes: Option<i64>,
    contacts: contacts::About,
}

fn calendar_row(
    db: Db<'_>,
    account: AccountId,
    remote: &RemoteId,
) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT id FROM calendars WHERE account_id = ?1 AND remote_id = ?2 AND gone_since IS NULL",
        params![account.to_string(), remote.as_str()],
        |row| row.get(0),
    )
}

pub(crate) fn add(
    db: Db<'_>,
    changes: &[NewItemChange],
    due_at: Option<Timestamp>,
) -> Result<ItemsAdded, StoreError> {
    let mut step = None;
    let mut touched = Touched::default();
    let mut people = TouchedContacts::default();
    let mut about = Vec::new();
    let mut made = BTreeSet::new();
    // All are looked at first, so that a step is stored whole or not at all.
    for change in changes {
        if let Some(problem) = check(db, change, &made)? {
            return Ok(problem);
        }
        made.extend(change.call.key().and_then(NewItemKey::as_id));
    }
    for change in changes {
        let Some(place) = place(db, change)? else {
            return Err(db.invalid("item_changes", "event_id"));
        };
        let text = change
            .call
            .to_text()
            .ok_or_else(|| db.invalid("item_changes", "call"))?;
        let state = if due_at.is_some() {
            ItemState::Held
        } else {
            ItemState::Ready
        };
        db.run(
            "INSERT INTO item_changes (step, account_id, calendar_id, other_calendar_id, event_id, makes_id, kind, call, \
             new_key, state, due_at, place_id, contact_id, group_id, made_at) \
             VALUES (coalesce(?1, 0), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                step,
                change.account.to_string(),
                place.calendar,
                place.other,
                place.event,
                place.makes,
                change.call.kind(),
                text,
                change.call.key().map(NewItemKey::id),
                state.name(),
                due_at.map(Timestamp::unix_millis),
                place.contacts.place,
                place.contacts.contact,
                place.contacts.group,
                Timestamp::now().unix_millis()
            ],
        )?;
        let id = db.connection.last_insert_rowid();
        if step.is_none() {
            step = Some(id);
            db.run("UPDATE item_changes SET step = id WHERE id = ?1", [id])?;
        }
        if change.call.needs_kept() {
            let row = ChangeRow::of(db, id)?.ok_or_else(|| db.invalid("item_changes", "id"))?;
            // What there was to see can be lost already.
            keep_or_lose(db, &row, change.kept.as_ref())?;
            crate::contacts::outcomes::note_hidden(db, &row)?;
        }
        files::go_with(db, id, &change.call)?;
        note_seen(db, id, &change.call, change.kept.as_ref(), false)?;
        for event in [place.event, place.makes].into_iter().flatten() {
            touch_event(db, event, &mut touched)?;
            about.push(event);
        }
        if matches!(change.call, ItemCall::Contact(_)) {
            contacts::link(db, id, &place.contacts)?;
            touch_contacts(db, id, &mut people)?;
        }
    }
    shown::work_out(db, touched)?;
    contacts::work_out(db, people)?;
    super::search::index_now(db, &about)?;
    Ok(step.map_or(ItemsAdded::Gone, ItemsAdded::Step))
}

/// Notes what the user saw, if it is what there is to see: a plan is made from that, and otherwise what goes with the change says of which
/// state it is.
fn note_seen(
    db: Db<'_>,
    id: i64,
    call: &ItemCall,
    kept: Option<&Kept>,
    is_agreed: bool,
) -> Result<(), StoreError> {
    let row = ChangeRow::of(db, id)?.and_then(|change| change.event);
    let row = row.map(|event| EventRow::of(db, event)).transpose()?;
    let now = row.flatten().map(|row| kept_for(db, call, &row));
    let now = now.transpose()?;
    // With what comes by mail goes nothing that was seen, as it is judged against what the server has.
    let goes_alone = !call.needs_kept();
    if call.has_plan() || goes_alone || columns(now.flatten().as_ref()) == columns(kept) {
        if is_agreed {
            saw::note_agreed(db, id)?;
        } else {
            saw::note(db, id)?;
        }
    }
    Ok(())
}

fn touch_contacts(db: Db<'_>, id: i64, touched: &mut TouchedContacts) -> Result<(), StoreError> {
    match ChangeRow::of(db, id)? {
        Some(change) => contacts::touch(db, &change, touched),
        None => Ok(()),
    }
}

/// Why a change cannot be stored. `made` are the ids of what the same step makes before it.
fn check(
    db: Db<'_>,
    change: &NewItemChange,
    made: &BTreeSet<RemoteId>,
) -> Result<Option<ItemsAdded>, StoreError> {
    let account = change.account;
    let calendar = match &change.call {
        ItemCall::Contact(call) => return contacts::check(db, change, call, made),
        ItemCall::Event(call) => &call.calendar,
        ItemCall::Move(call) => {
            let there = call.account.unwrap_or(account);
            let Some(to) = calendar_row(db, there, &call.to)? else {
                return Ok(Some(ItemsAdded::Gone));
            };
            if is_being_deleted(db, to)? {
                return Ok(Some(ItemsAdded::Gone));
            }
            &call.from
        }
        ItemCall::Calendar(call) => match &call.work {
            CalendarWork::Create { .. } => return Ok(None),
            CalendarWork::Change { calendar, .. } | CalendarWork::Delete { calendar } => calendar,
        },
    };
    let Some(calendar) = calendar_row(db, account, calendar)? else {
        return Ok(Some(ItemsAdded::Gone));
    };
    if is_being_deleted(db, calendar)? {
        return Ok(Some(ItemsAdded::Gone));
    }
    let event = match &change.call {
        ItemCall::Calendar(_) | ItemCall::Contact(_) => return Ok(None),
        ItemCall::Move(call) => EventRow::root(db, calendar, call.event.as_str())?,
        ItemCall::Event(call) => match call.work.seen() {
            None => return Ok(None),
            Some(seen) => EventRow::named(db, calendar, seen.id.as_str())?
                .into_iter()
                .next(),
        },
    };
    let Some(event) = event else {
        return Ok(Some(ItemsAdded::Gone));
    };
    let is_moving = family_changes(db, &event)?.iter().any(|other| {
        // One that stopped leaves it where it is: what is done with it since waits until the user has decided about the move.
        let is_at_rest = matches!(other.state, ItemState::Question | ItemState::Failed);
        matches!(other.call, ItemCall::Move(_)) && !is_at_rest
    });
    Ok(is_moving.then_some(ItemsAdded::StillMoving))
}

fn is_being_deleted(db: Db<'_>, calendar: i64) -> Result<bool, StoreError> {
    let changes = ChangeRow::of_calendar(db, calendar)?;
    Ok(changes.iter().any(deletes_calendar))
}

pub(crate) fn deletes_calendar(change: &ChangeRow) -> bool {
    matches!(
        &change.call,
        ItemCall::Calendar(CalendarCall {
            work: CalendarWork::Delete { .. },
            ..
        })
    ) && change.state != ItemState::Failed
}

/// The changes to anything of the series of `event`.
pub(crate) fn family_changes(db: Db<'_>, event: &EventRow) -> Result<Vec<ChangeRow>, StoreError> {
    let mut changes = Vec::new();
    if let Some(root) = EventRow::root(db, event.calendar, event.family())? {
        changes.extend(ChangeRow::of_event(db, root.id)?);
    }
    for part in EventRow::parts(db, event.calendar, event.family())? {
        changes.extend(ChangeRow::of_event(db, part.id)?);
    }
    changes.sort_by_key(|change| change.id);
    Ok(changes)
}

fn place(db: Db<'_>, change: &NewItemChange) -> Result<Option<Place>, StoreError> {
    let account = change.account;
    match &change.call {
        ItemCall::Contact(call) => {
            let found = contacts::place(db, change, call)?;
            Ok(found.map(|contacts| Place {
                contacts,
                ..Place::default()
            }))
        }
        ItemCall::Calendar(call) => {
            let calendar = match &call.work {
                CalendarWork::Create {
                    key, name, colour, ..
                } => Some(super::list::make(db, account, key, name, *colour)?),
                CalendarWork::Change { calendar, .. } | CalendarWork::Delete { calendar } => {
                    calendar_row(db, account, calendar)?
                }
            };
            Ok(calendar.map(|calendar| Place {
                calendar: Some(calendar),
                ..Place::default()
            }))
        }
        ItemCall::Move(call) => {
            let from = calendar_row(db, account, &call.from)?;
            let to = calendar_row(db, call.account.unwrap_or(account), &call.to)?;
            let (Some(from), Some(to)) = (from, to) else {
                return Ok(None);
            };
            let event = EventRow::root(db, from, call.event.as_str())?;
            Ok(event.map(|event| Place {
                calendar: Some(from),
                other: Some(to),
                event: Some(event.id),
                ..Place::default()
            }))
        }
        ItemCall::Event(call) => {
            let Some(calendar) = calendar_row(db, account, &call.calendar)? else {
                return Ok(None);
            };
            let (event, makes) = match &call.work {
                EventWork::Create { key, .. }
                | EventWork::Take {
                    seen: None, key, ..
                } => {
                    let made = make(db, calendar, key)?;
                    (Some(made), Some(made))
                }
                EventWork::Cut { seen, key, .. } => {
                    let series = EventRow::root(db, calendar, seen.id.as_str())?;
                    let made = make(db, calendar, key)?;
                    (series.map(|series| series.id), Some(made))
                }
                EventWork::End { seen } => {
                    let series = EventRow::root(db, calendar, seen.id.as_str())?;
                    (series.map(|series| series.id), None)
                }
                EventWork::Change { seen, .. }
                | EventWork::Answer { seen, .. }
                | EventWork::Delete { seen, .. }
                | EventWork::Take {
                    seen: Some(seen), ..
                } => (about(db, calendar, seen)?, None),
            };
            Ok(event.map(|event| Place {
                calendar: Some(calendar),
                event: Some(event),
                makes,
                ..Place::default()
            }))
        }
    }
}

/// A row for something no server has yet.
fn make(db: Db<'_>, calendar: i64, key: &NewItemKey) -> Result<i64, StoreError> {
    let id = key
        .as_id()
        .ok_or_else(|| db.invalid("item_changes", "new_key"))?;
    db.run(
        "INSERT INTO events (calendar_id, remote_id) VALUES (?1, ?2)",
        params![calendar, id.as_str()],
    )?;
    Ok(db.connection.last_insert_rowid())
}

/// The row a change is about. An occurrence that is only counted out gets one.
fn about(db: Db<'_>, calendar: i64, seen: &EventSeen) -> Result<Option<i64>, StoreError> {
    let rows = EventRow::named(db, calendar, seen.id.as_str())?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let Some(key) = seen.occurrence else {
        return Ok(Some(first.id));
    };
    let key = key.to_string();
    if !first.key.is_empty() && first.series.as_deref() != Some(seen.id.as_str()) {
        // The server's own id of this occurrence.
        return Ok(Some(first.id));
    }
    if let Some(part) = EventRow::part(db, calendar, seen.id.as_str(), &key)? {
        return Ok(Some(part.id));
    }
    db.run(
        "INSERT INTO events (calendar_id, remote_id, series, key, kind) VALUES (?1, ?2, ?2, ?3, 2)",
        params![calendar, seen.id.as_str(), key],
    )?;
    Ok(Some(db.connection.last_insert_rowid()))
}

pub(super) fn touch_event(db: Db<'_>, event: i64, touched: &mut Touched) -> Result<(), StoreError> {
    if let Some(row) = EventRow::of(db, event)? {
        touched.family(row.calendar, row.family());
        // What is wished of a series is shown of its occurrences too.
        db.run(
            "UPDATE events SET to_index = to_index + 1 WHERE id = ?1 OR (calendar_id = ?2 AND series = ?3 AND ?4)",
            params![event, row.calendar, row.remote, row.key.is_empty()],
        )?;
    }
    Ok(())
}

/// What is shown of whatever a change is about, worked out again.
fn touch(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let mut touched = Touched::default();
    let mut people = TouchedContacts::default();
    if let Some(change) = ChangeRow::of(db, id)? {
        for event in [change.event, change.makes].into_iter().flatten() {
            touch_event(db, event, &mut touched)?;
        }
        contacts::touch(db, &change, &mut people)?;
    }
    shown::work_out(db, touched)?;
    contacts::work_out(db, people)
}

fn failed(db: Db<'_>, id: i64, problem: &str) -> Result<(), StoreError> {
    stop(db, id, ItemState::Failed, problem)?;
    if !takes::refused(db, id)? {
        stop(db, id, ItemState::Question, super::FATE_UNKNOWN)?;
    }
    Ok(())
}

pub(crate) fn stop(db: Db<'_>, id: i64, state: ItemState, problem: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE item_changes SET state = ?2, problem = ?3, retry_at = NULL WHERE id = ?1",
        params![id, state.name(), problem],
    )?;
    touch(db, id)
}

/// The words of a change that may have been done are gone: it can't be asked for again. What it is about is read, and then `look_for_lost`
/// ends it or asks the user.
pub(crate) fn lose(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    stop(db, change.id, ItemState::Failed, KEPT_LOST)?;
    super::large::read_again(db, change)
}

/// Which series, or single event, something belongs to.
type Family = Option<(i64, String)>;

/// A change with what it is about and what it makes, so that many can be compared without asking for that each time.
pub(crate) struct Placed<'a> {
    pub(crate) change: &'a ChangeRow,
    about: Family,
    makes: Family,
    /// Whom a change of contacts names.
    pub(crate) who: contacts::Who,
}

impl<'a> Placed<'a> {
    pub(crate) fn all(db: Db<'_>, changes: &'a [ChangeRow]) -> Result<Vec<Self>, StoreError> {
        let family = |event: Option<i64>| {
            let row = event.map(|event| EventRow::of(db, event)).transpose()?;
            Ok(row
                .flatten()
                .map(|row| (row.calendar, row.family().to_owned())))
        };
        changes
            .iter()
            .map(|change| {
                Ok(Self {
                    change,
                    about: family(change.event)?,
                    makes: family(change.makes)?,
                    who: contacts::Who::of(db, change)?,
                })
            })
            .collect()
    }

    /// The server was asked for it, and what became of it is not known.
    pub(crate) fn is_open(&self) -> bool {
        self.change.may_be_done && matches!(self.change.state, ItemState::Ready | ItemState::Asked)
    }

    /// Whether it cannot be done as long as `earlier` was not: it is about what that one makes.
    fn needs(&self, earlier: &Self) -> bool {
        if matches!(self.change.call, ItemCall::Contact(_)) {
            return contacts::needs(self, earlier);
        }
        if self.change.id <= earlier.change.id {
            return false;
        }
        if let ItemCall::Calendar(CalendarCall {
            work: CalendarWork::Create { .. },
            ..
        }) = &earlier.change.call
        {
            let made = earlier.change.calendar;
            return made.is_some() && (self.change.calendar == made || self.change.other == made);
        }
        earlier.makes.is_some() && self.about == earlier.makes
    }

    /// Whether `other` stopped and nothing is left of what it was about once this is done, so that nobody has to decide about it.
    pub(crate) fn ends(&self, other: &Self) -> bool {
        if matches!(self.change.call, ItemCall::Contact(_)) {
            return contacts::ends(self, other);
        }
        let ItemCall::Event(EventCall {
            work: EventWork::Delete { seen, .. },
            ..
        }) = &self.change.call
        else {
            return false;
        };
        let is_all_of_it = self.about.is_some()
            && self.about == other.about
            && (seen.occurrence.is_none() || self.change.event == other.change.event);
        is_all_of_it
            && self.change.id > other.change.id
            && matches!(other.change.state, ItemState::Question | ItemState::Failed)
    }

    /// Whether it has to wait for `other`. One that failed, or asks something, holds up those that were made on top of it: the user
    /// has one thing to decide, and then the rest goes on.
    fn waits_for(&self, other: &Self) -> bool {
        if matches!(self.change.call, ItemCall::Contact(_)) {
            return contacts::waits_for(self, other);
        }
        if self.needs(other) {
            return true;
        }
        let is_later = self.change.id > other.change.id;
        if let ItemCall::Calendar(call) = &self.change.call {
            let calendar = self.change.calendar;
            let touches = calendar.is_some()
                && (other.change.calendar == calendar || other.change.other == calendar);
            // A calendar is deleted after everything that was to happen in it.
            return is_later
                && touches
                && other.change.state != ItemState::Failed
                && (matches!(call.work, CalendarWork::Delete { .. })
                    || matches!(other.change.call, ItemCall::Calendar(_)));
        }
        if self.about.is_none()
            || self.about != other.about
            || self.change.id == other.change.id
            || self.ends(other)
        {
            return false;
        }
        // One the server was asked for already goes first: its call can't be changed any more, and what the others do would be
        // taken for somebody else's work. It can stand behind them when two turned out to be about the same series.
        match (self.is_open(), other.is_open()) {
            (true, false) => false,
            (false, true) => true,
            _ => is_later,
        }
    }
}

/// Whose work a change is. Calendars and contacts have an engine each, and neither may take, or put back, what is the other's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Queue {
    Calendars,
    Contacts,
}

impl Queue {
    const fn of(call: &ItemCall) -> Self {
        match call {
            ItemCall::Event(_) | ItemCall::Move(_) | ItemCall::Calendar(_) => Self::Calendars,
            ItemCall::Contact(_) => Self::Contacts,
        }
    }
}

fn after_start(db: Db<'_>, account: AccountId, queue: Queue) -> Result<usize, StoreError> {
    if queue == Queue::Calendars {
        takes::doubt_all(db, account)?;
    }
    db.run(
        "UPDATE item_changes SET state = 'ready' WHERE account_id = ?1 AND state = 'asked' AND (kind = 'contact') = ?2",
        params![account.to_string(), queue == Queue::Contacts],
    )
}

fn to_ask(db: Db<'_>, now: Timestamp, queue: Queue) -> Result<Vec<ItemToAsk>, StoreError> {
    pace::is_due(db, "item_changes", "due_at", pace::LONGEST_MILLIS, now)?;
    pace::is_due(
        db,
        "item_changes",
        "retry_at",
        pace::DOUBTED_RETRY_MILLIS,
        now,
    )?;
    let mut changes = ChangeRow::all(db)?;
    if queue == Queue::Calendars && drop_never_there(db, &changes, now)? {
        changes = ChangeRow::all(db)?;
    }
    let placed = Placed::all(db, &changes)?;
    let mut found = Vec::new();
    for one in &placed {
        let change = one.change;
        let is_ours = Queue::of(&change.call) == queue;
        if !is_ours || !is_due(change, now) || !is_free(db, one, &placed)? {
            continue;
        }
        found.push(ItemToAsk {
            id: rows::change_id(db, change.id)?,
            account: change.account,
            calendar: change
                .calendar
                .map(|id| rows::calendar_id(db, id))
                .transpose()?,
            place: change
                .place
                .map(|id| crate::contacts::rows::place_id(db, id))
                .transpose()?,
            call: change.call.clone(),
            is_open: handed::before(db, change)?.is_some(),
            has_to_be_planned: has_to_be_planned(db, change)?,
        });
    }
    Ok(found)
}

/// The deletion that takes back what `one` makes, where no server was ever asked for that event: neither has to go out then, and nobody
/// gets an invitation with a cancellation right behind it. What an import makes is left to go its way, as its result is told there.
fn deletion_of<'a, 'b>(
    db: Db<'_>,
    one: &Placed<'_>,
    all: &'b [Placed<'a>],
) -> Result<Option<&'b Placed<'a>>, StoreError> {
    let waits = |change: &ChangeRow| {
        !change.has_begun
            && !change.may_be_done
            && matches!(change.state, ItemState::Held | ItemState::Ready)
    };
    let is_new = matches!(
        &one.change.call,
        ItemCall::Event(EventCall {
            work: EventWork::Create { .. },
            ..
        })
    );
    if !is_new || !waits(one.change) {
        return Ok(None);
    }
    let deletes_all = |later: &&Placed<'_>| {
        matches!(
            &later.change.call,
            ItemCall::Event(EventCall { work: EventWork::Delete { seen, .. }, .. })
                if seen.occurrence.is_none()
        )
    };
    let mut later = all.iter().filter(|later| later.needs(one));
    let Some(deletion) = later.find(|later| deletes_all(later) && waits(later.change)) else {
        return Ok(None);
    };
    let is_known_there = crate::imports::things::is_of_import(db, one.change.id)?
        || handed::before(db, one.change)?.is_some();
    Ok((!is_known_there).then_some(deletion))
}

/// Takes out events that were made and deleted again before any server heard of them, once the deletion can't be undone any more. Says
/// whether there were any.
fn drop_never_there(db: Db<'_>, changes: &[ChangeRow], now: Timestamp) -> Result<bool, StoreError> {
    let placed = Placed::all(db, changes)?;
    let mut gone = BTreeSet::new();
    for one in &placed {
        if deletion_of(db, one, &placed)?.is_some_and(|deletion| is_due(deletion.change, now)) {
            gone.extend(going_with(one, &placed).iter().map(|one| one.change.id));
        }
    }
    let gone: Vec<_> = gone.into_iter().collect();
    if !gone.is_empty() {
        take_out(db, &gone, changes)?;
    }
    Ok(!gone.is_empty())
}

fn is_due(change: &ChangeRow, now: Timestamp) -> bool {
    match change.state {
        ItemState::Held => change.due_at.is_none_or(|due| due <= now),
        ItemState::Ready => change.retry_at.is_none_or(|retry| retry <= now),
        // Somebody waits for the answer, or `item_changes_after_start` puts it back.
        ItemState::Asked | ItemState::Question | ItemState::Failed => false,
    }
}

fn has_to_be_planned(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let has_text = db.exists(
        "SELECT 1 FROM change_kept WHERE change_id = ?1",
        [change.id],
    )?;
    Ok(change.call.has_plan() && !change.has_begun && !has_text)
}

/// Whether nothing stands before a change.
fn is_free(db: Db<'_>, one: &Placed<'_>, all: &[Placed<'_>]) -> Result<bool, StoreError> {
    let change = one.change;
    if all.iter().any(|other| one.waits_for(other)) {
        return Ok(false);
    }
    if !change.has_begun && change.goes_with_removed(db)? {
        return Ok(false);
    }
    // The deletion can still be undone: until then nobody hears of the event.
    if deletion_of(db, one, all)?.is_some() {
        return Ok(false);
    }
    if let ItemCall::Event(EventCall {
        work: EventWork::Answer { seen, .. },
        ..
    }) = &change.call
        && db.exists(
            "SELECT 1 FROM meeting_answers WHERE account_id = ?1 AND event_id = ?2 AND asked_at IS NOT NULL",
            [change.account.to_string().as_str(), seen.id.as_str()],
        )?
    {
        // The agenda of before asked for an answer already: it could arrive after this one.
        return Ok(false);
    }
    // Later changes say which occurrence they mean by when it was planned, and moving the series changes that: where each
    // one goes has to be known before.
    let moves = matches!(&change.call, ItemCall::Event(call) if call.work.moves());
    let Some(root) = change
        .makes
        .or(change.event)
        .filter(|_| moves && !change.has_begun)
    else {
        return Ok(true);
    };
    let Some(row) = EventRow::of(db, root)? else {
        return Ok(true);
    };
    let is_counting = db.exists(
        "SELECT 1 FROM events WHERE id = ?1 AND to_count = 1",
        [root],
    )?;
    let names_one = family_changes(db, &row)?
        .iter()
        .any(|later| later.id > change.id && later.event != Some(root));
    Ok(!(is_counting && names_one))
}

/// The text a change goes with. For one that was made after something of the user's own, before any server had it, that is what is kept of the
/// event now; one that lost its text takes what is there only when that shows just what the user saw. **What the user didn't see is never taken for it**:
/// somebody else's change would be written over without a word ([`settle_lost`]).
fn words_of(db: Db<'_>, change: &ChangeRow) -> Result<Words, StoreError> {
    let words = seen::of(db, change.id)?;
    if words.kept.is_some()
        || !change.call.needs_kept()
        || change.call.has_plan()
        || change.has_begun
    {
        return Ok(words);
    }
    if let Some(lost) = lost(db, change)?
        && lost != shown_now(db, change)?
    {
        return Ok(words);
    }
    Ok(kept_now(db, change)?.into())
}

/// A print of what is shown now of the event or the contact a change is about: of a series with those that speak for themselves, of one of them with
/// its series.
fn shown_now(db: Db<'_>, change: &ChangeRow) -> Result<Vec<u8>, StoreError> {
    if let Some(contact) = change.contact {
        return crate::contacts::rows::shown_print(db, contact);
    }
    let shown: Vec<(String, Option<String>)> = db.all(
            "SELECT t.record, t.description FROM events AS one \
             JOIN events AS e ON e.calendar_id = one.calendar_id AND (e.id = one.id OR e.remote_id = one.series \
               OR e.remote_id = (SELECT kept_with FROM event_texts WHERE event_id = one.id) \
               OR (one.series IS NULL AND e.series = one.remote_id)) \
             JOIN event_texts AS t ON t.event_id = e.id WHERE one.id = ?1 ORDER BY e.id",
            [change.event],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
    let texts: Vec<_> = shown
        .iter()
        .flat_map(|(record, description)| [Some(record.as_str()), description.as_deref()])
        .collect();
    Ok(rows::print_of(&texts))
}

/// The kept text that goes with a call about `event`: of the event the call names.
///
/// Some servers list every occurrence as an event of its own, also where it says what its series says. Whoever saw it there saw the series, and
/// the call names that; the text of the occurrence alone would not fit it.
pub(super) fn kept_for(
    db: Db<'_>,
    call: &ItemCall,
    event: &EventRow,
) -> Result<Option<Kept>, StoreError> {
    let named = match call {
        ItemCall::Event(call) => call.work.seen().map(|seen| seen.id.as_str()),
        _ => None,
    };
    let is_plain = || -> Result<bool, StoreError> {
        let text = rows::text(db, event.id)?;
        Ok(text.is_some_and(|text| {
            matches!(
                text.event.kind,
                EventKind::Occurrence { differs: false, .. }
            )
        }))
    };
    if !event.key.is_empty()
        && named.is_some()
        && named == event.series.as_deref()
        && is_plain()?
        && let Some(series) = EventRow::root(db, event.calendar, event.family())?
        && let Some(kept) = rows::kept(db, &series)?
    {
        return Ok(Some(kept));
    }
    rows::kept(db, event)
}

/// What is kept now of the event or the contact a change is about.
fn kept_now(db: Db<'_>, change: &ChangeRow) -> Result<Option<Kept>, StoreError> {
    let row = change
        .event
        .map(|event| EventRow::of(db, event))
        .transpose()?;
    match (row.flatten(), change.contact) {
        (Some(row), _) => kept_for(db, &change.call, &row),
        (None, Some(contact)) => crate::contacts::rows::kept(db, contact),
        (None, None) => Ok(None),
    }
}

/// Whether what is kept of the event or the contact a change is about is broken, so that nobody can say what there was to see.
fn is_broken(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    if let Some(contact) = change.contact {
        return db.exists(
            "SELECT 1 FROM contact_texts WHERE contact_id = ?1 AND kept IS NULL AND kept_file IS NULL",
            [contact],
        );
    }
    // What breaks leaves a print of no text there can be (`large::forget_file`); beside it is an event that has nothing to keep of its own.
    db.exists(
        "SELECT 1 FROM events AS one JOIN events AS e ON e.calendar_id = one.calendar_id AND (e.id = one.id OR e.remote_id = one.series \
           OR e.remote_id = (SELECT kept_with FROM event_texts WHERE event_id = one.id)) \
         JOIN event_texts AS t ON t.event_id = e.id \
         WHERE one.id = ?1 AND t.kept IS NULL AND t.kept_file IS NULL AND t.print = zeroblob(32)",
        [change.event],
    )
}

/// Keeps what is known now, for a change that goes on from there. When that is broken too, nobody knows it.
pub(super) fn keep_or_lose(
    db: Db<'_>,
    change: &ChangeRow,
    kept: Option<&Kept>,
) -> Result<(), StoreError> {
    if kept.is_none() && is_broken(db, change)? {
        return forget_words(db, change.id, None);
    }
    keep(db, change.id, kept)
}

/// What was shown with the text a change goes with, if that is what is shown now: the texts are the same, and no change of the user's own came on top.
pub(super) fn shown_with_words(
    db: Db<'_>,
    change: &ChangeRow,
) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(now) = kept_now(db, change)? else {
        return Ok(None);
    };
    let (text, file) = columns(Some(&now));
    let is_so = db.exists(
        "SELECT 1 FROM change_kept WHERE change_id = ?1 AND text IS ?2 AND file IS ?3 AND unseen = '[]' \
           AND NOT EXISTS (SELECT 1 FROM change_own WHERE change_id = ?1)",
        params![change.id, text, file],
    )?;
    is_so.then(|| shown_now(db, change)).transpose()
}

/// Notes what was shown with the text a change goes with, before that is taken away.
pub(crate) fn remember_shown(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    let shown = shown_with_words(db, change)?;
    db.run(
        "UPDATE item_changes SET lost = ?2 WHERE id = ?1",
        params![change.id, shown],
    )?;
    Ok(())
}

fn lost(db: Db<'_>, change: &ChangeRow) -> Result<Option<Vec<u8>>, StoreError> {
    let lost = db.first(
        "SELECT lost FROM item_changes WHERE id = ?1",
        [change.id],
        |row| row.get(0),
    )?;
    Ok(lost.flatten())
}

/// The contact a change is about has another id from now on, and what the user saw names the one before, so no call can go with it. They are
/// asked only when it isn't shown as it was. To be called before anything is written of it.
pub(crate) fn renumbered(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    let is_refused = matches!(change.state, ItemState::Failed | ItemState::Ready)
        && change.problem.as_deref() == Some(super::GONE);
    if is_refused {
        // It wasn't gone, only not there under that id: nothing was done, and it is asked for again.
        db.run(
            "UPDATE item_changes SET state = 'ready', began = 0, problem = NULL, tries = 0, retry_at = NULL WHERE id = ?1",
            [change.id],
        )?;
    } else if change.has_begun {
        return Ok(());
    }
    // What was made here and gets its first id at a server has nothing the user saw there.
    let has_words = db.exists(
        "SELECT 1 FROM change_kept WHERE change_id = ?1",
        [change.id],
    )?;
    if has_words && !change.call.has_plan() {
        let shown = match shown_with_words(db, change)? {
            Some(shown) => Some(shown),
            None => lost(db, change)?,
        };
        forget_words(db, change.id, shown)?;
    }
    Ok(())
}

/// The text the user saw when they wished this can't be read any more. `shown` is a print of what was shown with it ([`shown_now`]), if anybody
/// knows.
pub(super) fn forget_words(
    db: Db<'_>,
    change: i64,
    shown: Option<Vec<u8>>,
) -> Result<(), StoreError> {
    keep(db, change, None)?;
    db.run(
        "UPDATE item_changes SET lost = ?2 WHERE id = ?1",
        params![change, shown.unwrap_or_else(|| vec![0; 32])],
    )?;
    Ok(())
}

/// A change that was never asked and lost its text, once what it is about was read again. It goes on when the same is shown; otherwise
/// the user is asked, as if somebody else had changed the same, because nobody can say that they didn't.
pub(super) fn settle_lost(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    let is_lost = db.exists(
        "SELECT 1 FROM item_changes WHERE id = ?1 AND lost IS NOT NULL AND began = 0 AND state IN ('held', 'ready')",
        [change.id],
    )?;
    if !is_lost
        || change.call.has_plan()
        || super::large::is_to_read(db, change)?
        || words_of(db, change)?.kept.is_some()
    {
        return Ok(());
    }
    let Some(now) = kept_now(db, change)? else {
        return Ok(());
    };
    let problem = match contacts::would_write_over(db, change)? {
        // It says all of it already: there is nothing to write over.
        Some(fields) if fields.is_empty() => return keep(db, change.id, Some(&now)),
        Some(fields) => crate::contacts::outcomes::changed_elsewhere(db, &fields)?,
        None => super::CHANGED_ELSEWHERE.to_owned(),
    };
    stop(db, change.id, ItemState::Question, &problem)
}

/// Nothing is kept of the event, so nobody can be asked: it is read again. When that brings nothing either, the change is given up.
fn has_no_text(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    if change.has_begun {
        // It had failed, its words were lost, and it is tried again.
        return lose(db, change);
    }
    end_without_words(db, change.id)?;
    if ChangeRow::of(db, change.id)?.is_none_or(|now| now.state == ItemState::Failed) {
        return Ok(());
    }
    if change.call.has_plan() || super::large::is_to_read(db, change)? {
        return Ok(());
    }
    settle_lost(db, change)?;
    if ChangeRow::of(db, change.id)?.is_none_or(|now| now.state == ItemState::Question) {
        return Ok(());
    }
    let tries: Option<u32> = db.first(
        "UPDATE item_changes SET tries = tries + 1 WHERE id = ?1 RETURNING tries",
        [change.id],
        |row| row.get(0),
    )?;
    if tries.is_some_and(|tries| tries >= MOST_TRIES) {
        return stop(db, change.id, ItemState::Failed, KEPT_LOST);
    }
    super::large::read_again(db, change)
}

/// A change that has nothing to be asked with, and is about something nobody can read any more, would wait for ever: it ends here. One
/// that has its words is asked, and then the server says what became of it.
pub(crate) fn end_without_words(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let waits = |change: &ChangeRow| !change.has_begun && change.state == ItemState::Ready;
    let Some(change) = ChangeRow::of(db, id)?.filter(waits) else {
        return Ok(());
    };
    if contacts::names_nobody(db, &change)? {
        return stop(db, id, ItemState::Failed, super::GONE);
    }
    if !change.call.needs_kept() {
        return Ok(());
    }
    if words_of(db, &change)?.kept.is_some() {
        return Ok(());
    }
    let is_calendar_gone = db.exists(
        "SELECT 1 FROM calendars WHERE id IN (?1, ?2) AND gone_since IS NOT NULL",
        params![change.calendar, change.other],
    )?;
    if is_calendar_gone {
        return stop(db, id, ItemState::Failed, super::CALENDAR_GONE);
    }
    if let Some(place) = change.place
        && !crate::contacts::rows::is_place_there(db, place)?
    {
        return stop(db, id, ItemState::Failed, crate::contacts::PLACE_GONE);
    }
    if change.event.is_none() && change.contact.is_none() {
        return stop(db, id, ItemState::Failed, super::GONE);
    }
    Ok(())
}

fn ask(
    db: Db<'_>,
    id: ItemChangeId,
    now: Timestamp,
) -> Result<Option<(AskedItem, Words)>, StoreError> {
    let all = ChangeRow::all(db)?;
    let placed = Placed::all(db, &all)?;
    let Some(one) = placed.iter().find(|one| one.change.id == id.raw()) else {
        return Ok(None);
    };
    let change = one.change;
    if !is_due(change, now) || !is_free(db, one, &placed)? {
        return Ok(None);
    }
    if saw::is_blind(db, change)? {
        stop(db, change.id, ItemState::Question, super::CHANGED_ELSEWHERE)?;
        return Ok(None);
    }
    let words = words_of(db, change)?;
    if words.kept.is_some() && seen::of(db, change.id)?.kept.is_none() {
        keep(db, change.id, words.kept.as_ref())?;
    }
    if words.kept.is_none() && change.call.needs_kept() {
        has_no_text(db, change)?;
        return Ok(None);
    }
    if let ItemCall::Event(EventCall {
        work: EventWork::Answer { seen, .. },
        ..
    }) = &change.call
    {
        // One the agenda of before was still to give is not given any more. Not before now: until then Undo can take this one back.
        db.run(
            "DELETE FROM meeting_answers WHERE account_id = ?1 AND event_id = ?2 AND asked_at IS NULL",
            [change.account.to_string().as_str(), seen.id.as_str()],
        )?;
    }
    db.run(
        "UPDATE item_changes SET state = 'asked', began = 1, retry_at = NULL, problem = NULL WHERE id = ?1",
        [change.id],
    )?;
    let last_at = handed::before(db, change)?;
    if last_at.is_some() {
        crate::imports::things::is_asked_again(db, change.id)?;
    }
    handed::note(db, change, now)?;
    let asked = AskedItem {
        call: change.call.clone(),
        kept: None,
        last_at,
    };
    Ok(Some((asked, words)))
}

/// Stores changes of an event the user saw as `sight`, when that is what there is to see.
fn add_seen(
    db: Db<'_>,
    changes: &[NewItemChange],
    event: my_mail_model::EventId,
    sight: &EventSight,
    due_at: Option<Timestamp>,
) -> Result<ItemsAdded, StoreError> {
    if EventSight::of(db, event.raw())?.as_ref() != Some(sight) {
        return Ok(ItemsAdded::Changed);
    }
    let mut changes = changes.to_vec();
    for change in &mut changes {
        // The text of a plan is that of the plan.
        if change.call.needs_kept() && !change.call.has_plan() && change.kept.is_some() {
            let row = EventRow::of(db, event.raw())?;
            change.kept = row.map(|row| rows::kept(db, &row)).transpose()?.flatten();
        }
    }
    add(db, &changes, due_at)
}

fn undo(db: Db<'_>, step: i64) -> Result<bool, StoreError> {
    let all = ChangeRow::all(db)?;
    let of_step: Vec<_> = all.iter().filter(|change| change.step == step).collect();
    if of_step.is_empty() || of_step.iter().any(|change| change.state != ItemState::Held) {
        return Ok(false);
    }
    let (undone, others): (Vec<_>, Vec<_>) = Placed::all(db, &all)?
        .into_iter()
        .partition(|one| one.change.step == step);
    if others
        .iter()
        .any(|other| undone.iter().any(|one| other.waits_for(one)))
    {
        return Ok(false);
    }
    let ids: Vec<_> = of_step.iter().map(|change| change.id).collect();
    take_out(db, &ids, &all)?;
    Ok(true)
}

/// Deletes changes, and what stands here only for them.
pub(crate) fn take_out(db: Db<'_>, ids: &[i64], all: &[ChangeRow]) -> Result<(), StoreError> {
    let mut touched = Touched::default();
    let mut people = TouchedContacts::default();
    let mut calendars = Vec::new();
    let (gone, left): (Vec<_>, Vec<_>) = all.iter().partition(|change| ids.contains(&change.id));
    let later = saw::untouched(db, &gone)?;
    saw::remember(db, &gone, None)?;
    contacts::strip(db, &gone, &left, &mut people)?;
    for change in gone {
        contacts::touch(db, change, &mut people)?;
        for event in [change.event, change.makes].into_iter().flatten() {
            touch_event(db, event, &mut touched)?;
        }
        calendars.extend([change.calendar, change.other].into_iter().flatten());
        db.run("DELETE FROM item_changes WHERE id = ?1", [change.id])?;
    }
    for later in later {
        saw::note(db, later)?;
    }
    shown::work_out(db, touched)?;
    contacts::work_out(db, people)?;
    for calendar in calendars {
        super::list::leave(db, calendar)?;
    }
    crate::contacts::places::leave_all(db)
}

fn replace(db: Db<'_>, id: i64, call: &ItemCall, kept: Option<&Kept>) -> Result<bool, StoreError> {
    let Some(change) = ChangeRow::of(db, id)? else {
        return Ok(false);
    };
    let is_stopped = matches!(change.state, ItemState::Question | ItemState::Failed);
    let is_same_kind = change.call.kind() == call.kind()
        && change.call.key().map(NewItemKey::id) == call.key().map(NewItemKey::id);
    if !is_stopped || !is_same_kind {
        return Ok(false);
    }
    let text = call
        .to_text()
        .ok_or_else(|| db.invalid("item_changes", "call"))?;
    let later = saw::untouched(db, &[&change])?;
    let asked = asked_by(db, &change, kept)?;
    if asked != Asked::OfOthers {
        saw::remember(db, &[&change], None)?;
    }
    let is_hidden = asked == Asked::Lost && saw::is_hidden(db, &change)?;
    // Whom it named until now, too.
    let mut before = TouchedContacts::default();
    contacts::touch(db, &change, &mut before)?;
    if let ItemCall::Contact(call) = call
        && !contacts::relink(db, &change, call)?
    {
        return Ok(false);
    }
    // These words were never asked. What was handed out for the change before stays written.
    db.run(
        "UPDATE item_changes SET call = ?2, state = 'ready', began = 0, tries = 0, plan = plan + 1, stage = 0, retry_at = NULL, \
           problem = NULL WHERE id = ?1",
        params![id, text],
    )?;
    files::go_with(db, id, call)?;
    if let Some(change) = ChangeRow::of(db, id)? {
        again::under_a_new_key(db, &change)?;
    }
    if asked != Asked::Nothing {
        take_as_seen(
            db,
            id,
            call,
            kept,
            (asked == Asked::Lost).then_some(is_hidden),
        )?;
    }
    for later in later {
        if asked == Asked::OfOthers {
            saw::shown_with(db, later, &change)?;
        }
        saw::note(db, later)?;
    }
    contacts::work_out(db, before)?;
    touch(db, id)?;
    end_without_words(db, id)?;
    Ok(true)
}

/// What the user knew when they decided about a change that had stopped.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// They were asked about what somebody else wrote, or shown what a plan comes to with it.
    OfOthers,
    /// They were asked something else, or nothing: the change stays compared with what they saw when they made it.
    Nothing,
    /// The same, but nothing is there to compare it with: whether something is hidden from them is what is known.
    Lost,
}

fn asked_by(db: Db<'_>, change: &ChangeRow, kept: Option<&Kept>) -> Result<Asked, StoreError> {
    let problem: Option<Option<String>> = db.first(
        "SELECT problem FROM item_changes WHERE id = ?1",
        [change.id],
        |row| row.get(0),
    )?;
    let is_of_others = change.state == ItemState::Question
        && problem.flatten().is_some_and(|problem| {
            crate::contacts::outcomes::fields_changed_elsewhere(&problem).is_some()
        });
    let is_plan = change.call.has_plan();
    Ok(if is_of_others || (is_plan && kept.is_some()) {
        Asked::OfOthers
    } else if !is_plan && change.call.needs_kept() && seen::of(db, change.id)?.kept.is_some() {
        Asked::Nothing
    } else {
        Asked::Lost
    })
}

/// The user decided by what is known now, and not by what will be when it is asked. `hidden` is `None` when they were asked about others;
/// otherwise it says whether these wrote something under the change, which stays something they did not see.
fn take_as_seen(
    db: Db<'_>,
    id: i64,
    call: &ItemCall,
    kept: Option<&Kept>,
    hidden: Option<bool>,
) -> Result<(), StoreError> {
    db.run("UPDATE item_changes SET seen = NULL WHERE id = ?1", [id])?;
    // What it went with until now goes first, or it would be taken for what is known.
    keep(db, id, kept.filter(|_| call.needs_kept()))?;
    if kept.is_none()
        && call.needs_kept()
        && !call.has_plan()
        && let Some(change) = ChangeRow::of(db, id)?
    {
        keep_or_lose(db, &change, kept_now(db, &change)?.as_ref())?;
    }
    if hidden.is_some()
        && let ItemCall::Contact(call) = call
    {
        crate::contacts::outcomes::all_hidden(db, id, &call.work)?;
    }
    let kept = seen::of(db, id)?.kept;
    note_seen(db, id, call, kept.as_ref(), hidden != Some(true))?;
    if hidden == Some(true) {
        saw::hide(db, id)?;
    }
    Ok(())
}

/// A change with those that cannot be without it.
pub(crate) fn going_with<'a, 'b>(
    one: &'b Placed<'a>,
    all: &'b [Placed<'a>],
) -> Vec<&'b Placed<'a>> {
    let mut going = vec![one];
    for later in all.iter().filter(|later| later.change.id > one.change.id) {
        // A change of contacts can go on without somebody who is never made.
        let is_nothing = |earlier: &&Placed<'_>| match later.change.call {
            ItemCall::Contact(_) => contacts::goes_with(later, earlier),
            _ => later.needs(earlier),
        };
        if going.iter().any(is_nothing) {
            going.push(later);
        }
    }
    going
}

pub(crate) fn let_go(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    Ok(let_go_with(db, id, None)? == LetGone::Gone)
}

/// `agreed`: the only others that may go too; `None` for whoever they are.
fn let_go_with(
    db: Db<'_>,
    id: i64,
    agreed: Option<&[ItemChangeId]>,
) -> Result<LetGone, StoreError> {
    let all = ChangeRow::all(db)?;
    let placed = Placed::all(db, &all)?;
    let Some(one) = placed.iter().find(|one| one.change.id == id) else {
        return Ok(LetGone::Gone);
    };
    if !matches!(one.change.state, ItemState::Question | ItemState::Failed) {
        return Ok(LetGone::OnItsWay);
    }
    let ids: Vec<_> = going_with(one, &placed)
        .iter()
        .map(|one| one.change.id)
        .collect();
    let is_told = |other: &i64| {
        *other == id || agreed.is_none_or(|agreed| agreed.iter().any(|one| one.raw() == *other))
    };
    if !ids.iter().all(is_told) {
        return Ok(LetGone::MoreGoes);
    }
    take_out(db, &ids, &all)?;
    Ok(LetGone::Gone)
}
