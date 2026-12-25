//! What came by mail about a meeting and is on its way into a calendar, with the answer that goes to the organiser after it.
//!
//! The change itself is a row of `item_changes` like any other ([`EventWork::Take`]). `meeting_takes` has beside it which meeting it is,
//! for the card of the mail, and the finished mail with the user's answer. **That mail is put into the outbox in the transaction that ends
//! the change**, when the calendar's server leaves telling the organiser to my-mail: before it nothing is there to be sent, after it both
//! are. It goes too when the calendar refuses the meeting for good, as people matter more than the entry. It goes neither when somebody
//! changed the meeting meanwhile, so that the user answered another one, nor when nobody knows whether the server told the organiser.
//!
//! **Nobody is told twice.** Once the mail is in the outbox because the calendar refused, the change is a silent one: trying it again is
//! about the calendar alone. Where its server can't keep silent it can't be tried again. And where the server tells the organiser
//! (`server_tells`), and a try before the refusal ended without an answer (`is_doubted`), no mail goes by itself: the user is asked.
//!
//! Where the server judges such mails itself (Google), what goes into the calendar is the user's answer alone, [`EventWork::Answer`]: it
//! has the same row and the same mail. **The server tells the organiser then**, and the mail is only for what it can't say: another time
//! that is proposed (then the change tells nobody, [`Telling::Nobody`]), and an answer it refuses for good.
//!
//! A row goes with its change: an answer that was taken back leaves nothing.

use my_mail_model::{
    AccountId, DraftId, EventOutcome, EventWork, ItemChangeId, Telling, Timestamp, Told,
};
use rusqlite::{Row, params};

use super::{NewMeetingOrder, NewMeetingReply};
use crate::answers::{self, InvitationAnswer};
use crate::calendars::changes::{self, ItemCall, ItemState, ItemsAdded, NewItemChange, Placed};
use crate::calendars::hash_of;
use crate::calendars::outcomes::{ItemEnd, ItemOutcome};
use crate::calendars::rows::{self, ChangeRow};
use crate::db::Db;
use crate::{Store, StoreError};

/// Without `meeting` there is no mail: nothing was answered, or it is in the outbox already.
pub(crate) const SCHEMA: &str = "CREATE TABLE meeting_takes (
        change_id     INTEGER PRIMARY KEY REFERENCES item_changes(id) ON DELETE CASCADE,
        account_id    TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        uid           BLOB    NOT NULL CHECK (length(uid) = 32),
        occurrence    TEXT    NOT NULL,
        about         TEXT    NOT NULL,
        answer        INTEGER CHECK (answer IN (0, 1, 2)),
        propose_start INTEGER,
        propose_end   INTEGER,
        stamped_at    INTEGER,
        key           TEXT,
        fields        TEXT,
        meeting       TEXT,
        state         TEXT,
        queued_at     INTEGER,
        server_tells  INTEGER NOT NULL DEFAULT 0 CHECK (server_tells IN (0, 1)),
        is_doubted    INTEGER NOT NULL DEFAULT 0 CHECK (is_doubted IN (0, 1)),
        CHECK ((answer IS NULL) = (stamped_at IS NULL)),
        CHECK ((propose_start IS NULL) = (propose_end IS NULL)),
        CHECK ((meeting IS NULL) = (key IS NULL) AND (meeting IS NULL) = (fields IS NULL)
           AND (meeting IS NULL) = (state IS NULL) AND (meeting IS NULL) = (queued_at IS NULL))
    ) STRICT;
    CREATE INDEX meeting_takes_by_uid ON meeting_takes (account_id, uid);";

const TABLE: &str = "meeting_takes";

/// Which meeting a mail is about, and what the user answers with it.
#[derive(Clone, PartialEq, Eq)]
pub struct NewMeetingTake {
    /// The name the meeting has in everybody's calendar.
    pub uid: String,
    /// Which occurrence of a series is meant, in the core's words; empty for the whole.
    pub occurrence: String,
    /// When the meeting is and how it repeats, in the core's words.
    pub about: String,
    /// The mail with the user's answer, which has a [`reply`](NewMeetingOrder::reply) for the same meeting; `None` where nobody is told.
    pub order: Option<NewMeetingOrder>,
    /// The calendar's server tells the organiser of the answer, or may: where nobody knows whether it did, no mail goes by itself.
    pub server_tells: bool,
}

impl std::fmt::Debug for NewMeetingTake {
    /// Without anything that names the meeting.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewMeetingTake")
            .field("order", &self.order)
            .finish_non_exhaustive()
    }
}

/// What came of a mail that was to go into a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingTaken {
    /// It is stored, or can't be: as for any change.
    Added(ItemsAdded),
    /// Something else from a mail about the same meeting is still on its way, and nobody pressed anything: nothing is stored.
    Waits,
}

/// Something from a mail that is on its way into a calendar, or did not get there.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingTake {
    /// The change.
    pub id: ItemChangeId,
    /// Its step, for Undo.
    pub step: i64,
    /// See [`NewMeetingTake::occurrence`].
    pub occurrence: String,
    /// See [`NewMeetingTake::about`].
    pub about: String,
    /// What the user answered with it; `on_its_way` of it is always `None`.
    pub reply: Option<super::MeetingReply>,
    /// Nobody pressed for it.
    pub is_by_itself: bool,
    /// How it stands.
    pub state: ItemState,
    /// Until then Undo takes it back.
    pub due_at: Option<Timestamp>,
    /// Why it stopped, in the core's words.
    pub problem: Option<String>,
    /// The answer went to the outbox all the same.
    pub is_mail_queued: bool,
    /// [`Store::retry_item_change`] may try it once more, and nobody hears of the answer a second time by that.
    pub can_try_again: bool,
}

impl std::fmt::Debug for MeetingTake {
    /// Without anything that names the meeting.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeetingTake")
            .field("id", &self.id)
            .field("reply", &self.reply)
            .field("is_by_itself", &self.is_by_itself)
            .field("state", &self.state)
            .field("is_mail_queued", &self.is_mail_queued)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Stores that what came by mail goes into a calendar, with the answer that is sent once it is there. An earlier press about the same
    /// meeting makes room, as long as no server was asked for it: its answer is never sent. Until `due_at` it can be taken back with
    /// [`Store::undo_item_step`]. It is on the disk when this returns.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when `take` has no name of a meeting, or `change` is neither an [`EventWork::Take`] nor an
    /// [`EventWork::Answer`] with its mail, and the write errors of [`Store::add_account`].
    pub async fn take_meeting(
        &self,
        change: NewItemChange,
        take: NewMeetingTake,
        due_at: Option<Timestamp>,
    ) -> Result<MeetingTaken, StoreError> {
        self.durable_step(move |db| add(db, &change, &take, due_at))
            .await
    }

    /// What came by mail about the meeting with this `UID` and is on its way into a calendar, or stopped; the newest first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn meeting_takes(
        &self,
        account: AccountId,
        uid: String,
    ) -> Result<Vec<MeetingTake>, StoreError> {
        self.call(move |connection, path| of_uid(Db::new(connection, path), account, &uid))
            .await
    }

    /// Lets everything go that my-mail wanted to take over by itself and that can't be; how many. The user pressed nothing, and the mail is
    /// still there.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn let_takes_go(&self) -> Result<usize, StoreError> {
        self.durable_step(|db| {
            let stopped: Vec<i64> = db.all(
                "SELECT c.id FROM item_changes AS c JOIN meeting_takes AS t ON t.change_id = c.id \
                 WHERE c.state IN ('question', 'failed') ORDER BY c.id",
                [],
                |row| row.get(0),
            )?;
            let mut gone = 0;
            for id in stopped {
                if ChangeRow::of(db, id)?.is_some_and(|change| is_by_itself(&change)) {
                    changes::let_go(db, id)?;
                    gone += 1;
                }
            }
            Ok(gone)
        })
        .await
    }

    /// The organiser does not take the other time the user proposed for a meeting: it is not shown with their answer any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_proposal(
        &self,
        account: AccountId,
        uid: String,
        occurrence: String,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE meeting_replies SET propose_start = NULL, propose_end = NULL \
                 WHERE account_id = ?1 AND uid = ?2 AND occurrence = ?3 AND propose_start IS NOT NULL \
                   AND (draft_id IS NULL OR EXISTS (SELECT 1 FROM outbox AS o \
                     WHERE o.draft_id = meeting_replies.draft_id AND o.state = 'sent'))",
                params![account.to_string(), hash_of(&uid), occurrence],
            )?;
            Ok(())
        })
        .await
    }

    /// Every mail about a meeting that is in the outbox.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn meeting_orders(&self) -> Result<Vec<DraftId>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let ids: Vec<i64> = db.all(
                "SELECT d.id FROM drafts AS d JOIN outbox AS o ON o.draft_id = d.id WHERE d.purpose = 'meeting' AND d.dropped = 0 ORDER BY d.id",
                [],
                |row| row.get(0),
            )?;
            ids.into_iter()
                .map(|id| DraftId::from_raw(id).ok_or_else(|| db.invalid("drafts", "id")))
                .collect()
        })
        .await
    }
}

fn is_by_itself(change: &ChangeRow) -> bool {
    matches!(&change.call, ItemCall::Event(call) if call.work.is_by_itself())
}

fn add(
    db: Db<'_>,
    change: &NewItemChange,
    take: &NewMeetingTake,
    due_at: Option<Timestamp>,
) -> Result<MeetingTaken, StoreError> {
    let uid = hash_of(&take.uid).ok_or_else(|| db.invalid(TABLE, "uid"))?;
    let ItemCall::Event(call) = &change.call else {
        return Err(db.invalid(TABLE, "change_id"));
    };
    let is_one = match call.work {
        EventWork::Take { .. } => true,
        EventWork::Answer { .. } => take.order.is_some(),
        _ => false,
    };
    if !is_one {
        return Err(db.invalid(TABLE, "change_id"));
    }
    let before: Vec<i64> = db.all(
        "SELECT change_id FROM meeting_takes WHERE account_id = ?1 AND uid = ?2 AND occurrence = ?3 ORDER BY change_id",
        params![change.account.to_string(), uid, take.occurrence],
        |row| row.get(0),
    )?;
    if call.work.is_by_itself() && !before.is_empty() {
        return Ok(MeetingTaken::Waits);
    }
    let added = changes::add(db, std::slice::from_ref(change), due_at)?;
    let ItemsAdded::Step(id) = added else {
        return Ok(MeetingTaken::Added(added));
    };
    let order = take.order.as_ref();
    let reply = order.and_then(|order| order.reply.as_ref());
    db.run(
        "INSERT INTO meeting_takes (change_id, account_id, uid, occurrence, about, answer, propose_start, propose_end, stamped_at, \
         key, fields, meeting, state, queued_at, server_tells) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            id,
            change.account.to_string(),
            uid,
            take.occurrence,
            take.about,
            reply.map(|reply| answers::column(reply.answer)),
            reply.and_then(|reply| Some(reply.propose?.0.unix_millis())),
            reply.and_then(|reply| Some(reply.propose?.1.unix_millis())),
            reply.map(|reply| reply.stamped_at.unix_millis()),
            order.map(|order| &order.key),
            order.map(|order| &order.fields),
            order.map(|order| &order.order),
            order.map(|order| &order.state),
            order.map(|order| order.queued_at.unix_millis()),
            order.is_some() && take.server_tells,
        ],
    )?;
    make_room(db, &before)?;
    Ok(MeetingTaken::Added(added))
}

/// The user answered a meeting by mail alone: an answer that was to go into the calendar before, and that no server was asked for, or that
/// stopped, is overtaken by it. In the transaction that queues the mail; `uid` is the meeting's name.
pub(super) fn overtaken(
    db: Db<'_>,
    account: AccountId,
    reply: &NewMeetingReply,
) -> Result<(), StoreError> {
    let before: Vec<i64> = db.all(
        "SELECT change_id FROM meeting_takes WHERE account_id = ?1 AND uid = ?2 AND occurrence = ?3 AND answer IS NOT NULL \
         ORDER BY change_id",
        params![account.to_string(), hash_of(&reply.uid), reply.occurrence],
        |row| row.get(0),
    )?;
    if before.is_empty() {
        return Ok(());
    }
    make_room(db, &before)
}

/// Takes earlier presses out that no server was asked for. One that something else of the user's hangs on stays, and goes first.
fn make_room(db: Db<'_>, before: &[i64]) -> Result<(), StoreError> {
    let all = ChangeRow::all(db)?;
    let mut going = Vec::new();
    {
        let placed = Placed::all(db, &all)?;
        for one in placed.iter().filter(|one| before.contains(&one.change.id)) {
            let is_stopped = matches!(one.change.state, ItemState::Question | ItemState::Failed);
            let is_unasked = !one.change.may_be_done && one.change.state != ItemState::Asked;
            if (is_stopped || is_unasked) && changes::going_with(one, &placed).len() == 1 {
                going.push(one.change.id);
            }
        }
    }
    if going.is_empty() {
        return Ok(());
    }
    changes::take_out(db, &going, &all)
}

/// The mail that waits for the change `id`; `None` when there is none, or it is in the outbox.
pub(crate) fn order_of(db: Db<'_>, id: i64) -> Result<Option<NewMeetingOrder>, StoreError> {
    let row = db.first(
        "SELECT account_id, key, fields, meeting, state, queued_at, occurrence, about, answer, propose_start, propose_end, stamped_at \
         FROM meeting_takes WHERE change_id = ?1 AND meeting IS NOT NULL",
        [id],
        |row| {
            Ok((
                (row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?),
                Timestamp::from_unix_millis(row.get(5)?),
                Said::read(row, 6)?,
            ))
        },
    )?;
    let Some(((account, key, fields, order, state), queued_at, said)) = row else {
        return Ok(None);
    };
    let reply = said.reply(db)?.map(|reply| NewMeetingReply {
        // Only its hash is known here, and `queue` is told so.
        uid: String::new(),
        occurrence: reply.occurrence,
        about: reply.about,
        answer: reply.answer,
        propose: reply.propose,
        stamped_at: reply.stamped_at,
    });
    Ok(Some(NewMeetingOrder {
        account: account
            .parse()
            .map_err(|_| db.invalid(TABLE, "account_id"))?,
        key,
        fields,
        order,
        reply,
        state,
        queued_at,
    }))
}

/// `call` came to an end: its mail is put into the outbox when the organiser is still to be told by one. In the transaction that
/// ends the change; `waiting` was read before that, as it goes with the change.
pub(crate) fn follow(
    db: Db<'_>,
    waiting: Option<Waiting>,
    call: &ItemCall,
    outcome: &ItemOutcome,
    end: ItemEnd,
) -> Result<(), StoreError> {
    let Some(waiting) = waiting.filter(|_| end == ItemEnd::Over) else {
        return Ok(());
    };
    let ItemOutcome::Event(EventOutcome::Done(saved)) = outcome else {
        return Ok(());
    };
    let is_left_to_us = match &saved.told {
        // Only the mail says all of the answer, so the server was asked to be silent. Whoever is told by nobody by the user's own choice
        // is another case (`Telling::Chosen`).
        Told::Nobody if is_by_the_server(call) => {
            matches!(call, ItemCall::Event(call) if call.telling == Telling::Nobody)
        }
        // As for any other answer in a calendar, whoever the server didn't reach is written to by the calendar's own mails.
        _ if is_by_the_server(call) => false,
        Told::ByMail => true,
        Told::ByServer { not_reached } => !not_reached.is_empty(),
        // Nobody knows whether they heard of it: a second answer could be one too many.
        Told::Nobody | Told::Unknown => false,
    };
    if is_left_to_us {
        waiting.queue(db)?;
    }
    Ok(())
}

/// Whether the server judged the mail itself, and has only the user's answer to it.
const fn is_by_the_server(call: &ItemCall) -> bool {
    matches!(
        call,
        ItemCall::Event(my_mail_model::EventCall {
            work: EventWork::Answer { .. },
            ..
        })
    )
}

/// The calendar refuses the change `id` for good. The organiser hears the answer all the same, once: by the mail, and from then on the
/// change itself tells nobody. `false` when an earlier try may have told them, and nobody can say: then nothing goes, and the user has to be
/// asked.
pub(crate) fn refused(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    let Some(waiting) = Waiting::of(db, id)? else {
        return Ok(true);
    };
    if db.exists(
        "SELECT 1 FROM meeting_takes WHERE change_id = ?1 AND server_tells = 1 AND is_doubted = 1",
        [id],
    )? {
        return Ok(false);
    }
    waiting.queue(db)?;
    db.run(
        "UPDATE meeting_takes SET key = NULL, fields = NULL, meeting = NULL, state = NULL, queued_at = NULL WHERE change_id = ?1",
        [id],
    )?;
    silence(db, id)?;
    Ok(true)
}

/// The change `id` is about the calendar alone from now on. Words for the organiser would tell them, so they go with that: the mail has them.
fn silence(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let Some(change) = ChangeRow::of(db, id)? else {
        return Ok(());
    };
    let ItemCall::Event(mut call) = change.call else {
        return Err(db.invalid(TABLE, "change_id"));
    };
    call.telling = Telling::Nobody;
    if let EventWork::Answer { reply, .. } = &mut call.work {
        reply.note.clear();
    }
    let text = ItemCall::Event(call)
        .to_text()
        .ok_or_else(|| db.invalid("item_changes", "call"))?;
    db.run(
        "UPDATE item_changes SET call = ?2 WHERE id = ?1",
        params![id, text],
    )?;
    Ok(())
}

/// Nobody can say what became of the change `id`, which a server was asked for.
pub(crate) fn doubt(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE meeting_takes SET is_doubted = 1 WHERE change_id = ?1",
        [id],
    )?;
    Ok(())
}

/// The same for all of `account` that were on their way when my-mail ended.
pub(crate) fn doubt_all(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    db.run(
        "UPDATE meeting_takes SET is_doubted = 1 WHERE change_id IN \
           (SELECT id FROM item_changes WHERE account_id = ?1 AND state = 'asked')",
        [account.to_string()],
    )?;
    Ok(())
}

/// Whether the mail went out in place of what the calendar refused, and the change can't be tried again: the event is its server's, which
/// tells the organiser of every answer. Google can be asked to be silent.
pub(crate) fn is_final(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let is_take = matches!(
        &change.call,
        ItemCall::Event(call) if matches!(call.work, EventWork::Take { .. })
    );
    Ok(is_take
        && db.exists(
            "SELECT 1 FROM meeting_takes WHERE change_id = ?1 AND server_tells = 1 AND answer IS NOT NULL AND meeting IS NULL",
            [change.id],
        )?)
}

/// A mail that waits for its change, with the hash of the meeting's name.
pub(crate) struct Waiting {
    order: NewMeetingOrder,
    uid: Vec<u8>,
}

impl Waiting {
    pub(crate) fn of(db: Db<'_>, id: i64) -> Result<Option<Self>, StoreError> {
        let Some(order) = order_of(db, id)? else {
            return Ok(None);
        };
        let uid = db.first(
            "SELECT uid FROM meeting_takes WHERE change_id = ?1",
            [id],
            |row| row.get(0),
        )?;
        Ok(uid.map(|uid| Self { order, uid }))
    }

    fn queue(&self, db: Db<'_>) -> Result<DraftId, StoreError> {
        super::queue_named(db, &self.order, Some(self.uid.as_slice()))
    }
}

/// The columns that say which meeting and what was answered, from `occurrence` on.
struct Said {
    occurrence: String,
    about: String,
    answer: Option<i64>,
    propose: Option<(Timestamp, Timestamp)>,
    stamped_at: Option<Timestamp>,
}

impl Said {
    fn read(row: &Row<'_>, first: usize) -> rusqlite::Result<Self> {
        let time = |column| -> rusqlite::Result<Option<Timestamp>> {
            let millis: Option<i64> = row.get(first + column)?;
            Ok(millis.map(Timestamp::from_unix_millis))
        };
        Ok(Self {
            occurrence: row.get(first)?,
            about: row.get(first + 1)?,
            answer: row.get(first + 2)?,
            propose: time(3)?.zip(time(4)?),
            stamped_at: time(5)?,
        })
    }

    fn reply(&self, db: Db<'_>) -> Result<Option<super::MeetingReply>, StoreError> {
        let Some((answer, stamped_at)) = self.answer.zip(self.stamped_at) else {
            return Ok(None);
        };
        let answer: InvitationAnswer =
            answers::from_column(answer).ok_or_else(|| db.invalid(TABLE, "answer"))?;
        Ok(Some(super::MeetingReply {
            occurrence: self.occurrence.clone(),
            about: self.about.clone(),
            answer,
            propose: self.propose,
            stamped_at,
            on_its_way: None,
        }))
    }
}

fn of_uid(db: Db<'_>, account: AccountId, uid: &str) -> Result<Vec<MeetingTake>, StoreError> {
    let rows = db.all(
        "SELECT change_id, meeting IS NULL, occurrence, about, answer, propose_start, propose_end, stamped_at FROM meeting_takes \
         WHERE account_id = ?1 AND uid = ?2 ORDER BY change_id DESC",
        params![account.to_string(), hash_of(uid)],
        |row| Ok((row.get(0)?, row.get(1)?, Said::read(row, 2)?)),
    )?;
    let mut takes = Vec::with_capacity(rows.len());
    for (id, has_no_mail, said) in rows {
        let change: ChangeRow =
            ChangeRow::of(db, id)?.ok_or_else(|| db.invalid(TABLE, "change_id"))?;
        let reply = said.reply(db)?;
        takes.push(MeetingTake {
            id: rows::change_id(db, id)?,
            step: change.step,
            is_by_itself: is_by_itself(&change),
            is_mail_queued: has_no_mail && reply.is_some(),
            can_try_again: change.state == ItemState::Failed && !is_final(db, &change)?,
            reply,
            occurrence: said.occurrence,
            about: said.about,
            state: change.state,
            due_at: change.due_at,
            problem: change.problem,
        });
    }
    Ok(takes)
}
