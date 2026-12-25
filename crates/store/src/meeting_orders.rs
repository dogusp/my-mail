//! Mails about meetings that nobody writes in a window: the user's answer to an invitation, and what an organiser tells the guests
//! (`docs/ARCHITECTURE.md` §9.2, "Mails about meetings").
//!
//! Such a mail is an *order*: a draft of the purpose `meeting` that is in the outbox from the moment it exists and until it is gone. It is
//! never listed in Drafts and never opened. What is to go out is in `drafts.meeting`, in the core's words.
//!
//! `meeting_replies` has what the user answered, by the meeting's `UID` and which occurrence of it: a row with `draft_id` while the mail
//! is on its way, and one without for the last answer that went out. A row on its way goes with its draft, so an answer that was taken
//! back was never given; when the mail was sent, the row becomes the given one in the transaction that ends the draft
//! ([`Store::delete_draft`]). A `UID` is a stranger's word, so only its hash is stored, as in `calendars/by_mail.rs`.
//!
//! `notice_mails` ties the mails to the guests to the question they answer: nobody knew whether the server had told them
//! ([`ItemNotice`](crate::ItemNotice)), and the user had my-mail do it. While one of them is in the outbox the question is not asked; it
//! is asked again when all of them were taken back, and is over when one was sent. The tie outlives the question: the mails of one press
//! can be taken back until the first of them is out, and one that was thrown away can't come back beside another answer.

use my_mail_model::{AccountId, DraftId, EventId, Timestamp};
use rusqlite::params;

use crate::answers::{self, InvitationAnswer};
use crate::calendars::hash_of;
use crate::db::Db;
use crate::parcels::{self, Ending};
use crate::writing::{self, Agreed, NewDraft, OutboxRow, Protection};
use crate::{Store, StoreError};

pub(crate) mod takes;

pub use takes::{MeetingTake, MeetingTaken, NewMeetingTake};

pub(crate) const SCHEMA: &str = "CREATE TABLE meeting_replies (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id    TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        uid           BLOB    NOT NULL CHECK (length(uid) = 32),
        occurrence    TEXT    NOT NULL,
        about         TEXT    NOT NULL,
        answer        INTEGER NOT NULL CHECK (answer IN (0, 1, 2)),
        propose_start INTEGER,
        propose_end   INTEGER,
        stamped_at    INTEGER NOT NULL,
        draft_id      INTEGER UNIQUE REFERENCES drafts(id) ON DELETE CASCADE,
        CHECK ((propose_start IS NULL) = (propose_end IS NULL))
    ) STRICT;
    CREATE INDEX meeting_replies_by_uid ON meeting_replies (account_id, uid);
    CREATE UNIQUE INDEX meeting_replies_given ON meeting_replies (account_id, uid, occurrence) WHERE draft_id IS NULL;
    CREATE TABLE notice_mails (
        notice_id INTEGER NOT NULL,
        draft_id  INTEGER NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
        press     INTEGER NOT NULL,
        state     INTEGER NOT NULL DEFAULT 0 CHECK (state IN (0, 1, 2)),
        PRIMARY KEY (notice_id, draft_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX notice_mails_by_draft ON notice_mails (draft_id);
    CREATE INDEX events_untold ON events (id) WHERE told_unknown = 1;";

/// The question of a tie is open. The numbers of questions are never used again, so a tie to one that is over means nothing else.
const OPEN: i64 = 0;
/// Another mail of the same press was sent.
const PARTLY_OUT: i64 = 1;
/// The question was answered in another way.
const OVERTAKEN: i64 = 2;

/// Whether the notice `n` is being answered by a mail that is in the outbox.
pub(crate) const IS_ANSWERED: &str = "EXISTS (SELECT 1 FROM notice_mails AS m JOIN drafts AS d ON d.id = m.draft_id \
     WHERE m.notice_id = n.id AND d.dropped = 0)";

const TABLE: &str = "meeting_replies";

/// What the user answers with a mail.
#[derive(Clone, PartialEq, Eq)]
pub struct NewMeetingReply {
    /// The name the meeting has in everybody's calendar.
    pub uid: String,
    /// Which occurrence of a series is meant, in the core's words; empty for the whole.
    pub occurrence: String,
    /// What was answered, in the core's words: another time of the same meeting is something else.
    pub about: String,
    /// The answer.
    pub answer: InvitationAnswer,
    /// The other time proposed with it, from and to.
    pub propose: Option<(Timestamp, Timestamp)>,
    /// When it was given, as the mail says it.
    pub stamped_at: Timestamp,
}

impl std::fmt::Debug for NewMeetingReply {
    /// Without anything that names the meeting.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewMeetingReply")
            .field("answer", &self.answer)
            .field("propose", &self.propose)
            .field("stamped_at", &self.stamped_at)
            .finish_non_exhaustive()
    }
}

/// An answer that went out by mail, or is on its way.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingReply {
    /// See [`NewMeetingReply::occurrence`].
    pub occurrence: String,
    /// See [`NewMeetingReply::about`].
    pub about: String,
    /// The answer.
    pub answer: InvitationAnswer,
    /// The other time proposed with it, from and to.
    pub propose: Option<(Timestamp, Timestamp)>,
    /// When it was given.
    pub stamped_at: Timestamp,
    /// The mail, while it is not known to be out.
    pub on_its_way: Option<DraftId>,
}

impl std::fmt::Debug for MeetingReply {
    /// Without anything that names the meeting.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeetingReply")
            .field("answer", &self.answer)
            .field("propose", &self.propose)
            .field("stamped_at", &self.stamped_at)
            .field("on_its_way", &self.on_its_way)
            .finish_non_exhaustive()
    }
}

/// A mail about a meeting that is to go out.
#[derive(Clone, PartialEq, Eq)]
pub struct NewMeetingOrder {
    /// The account it goes from.
    pub account: AccountId,
    /// See [`NewDraft::key`].
    pub key: String,
    /// See [`NewDraft::fields`].
    pub fields: String,
    /// The mail, in the core's words.
    pub order: String,
    /// The answer it gives; `None` for a mail of the organiser.
    pub reply: Option<NewMeetingReply>,
    /// Where it is in the outbox from the start, in the core's words.
    pub state: String,
    /// When the user asked for it.
    pub queued_at: Timestamp,
}

impl std::fmt::Debug for NewMeetingOrder {
    /// Without what it says and to whom.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewMeetingOrder")
            .field("account", &self.account)
            .field("reply", &self.reply)
            .field("queued_at", &self.queued_at)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Puts a mail about a meeting into the outbox, and takes `instead_of` out of it for good, both or neither. With an answer an earlier one
    /// to the same meeting goes that was still to be written into the calendar ([`Store::take_meeting`]), or stopped on the way there: it
    /// would be sent later than this one, and hide how this one does. It is on the disk when this returns.
    ///
    /// # Errors
    ///
    /// [`StoreError::MayBeOut`] when `instead_of` was sent or may have been: then nothing changed. [`StoreError::NotFound`] when there is
    /// no such account, and the write errors of [`Store::add_account`].
    pub async fn queue_meeting(
        &self,
        order: NewMeetingOrder,
        instead_of: Option<DraftId>,
    ) -> Result<DraftId, StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let (id, gone) = writing::lasting(connection, path, |db| {
                let gone = instead_of.map_or_else(|| Ok(Vec::new()), |old| take_out(db, old))?;
                if let Some(reply) = &order.reply {
                    takes::overtaken(db, order.account, reply)?;
                }
                Ok((queue(db, &order)?, gone))
            })?;
            files.remove(&gone);
            Ok(id)
        })
        .await
    }

    /// Puts the mails that tell guests what nobody knows whether they were told into the outbox, all or none: `notices` are the questions
    /// they answer. Without any mail there is nobody left to tell, and the questions are over at once.
    ///
    /// Nothing is put there, and nothing is changed, when one of the questions is over or being answered already: whoever asks twice gets
    /// one mail.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn queue_for_notices(
        &self,
        orders: Vec<NewMeetingOrder>,
        notices: Vec<i64>,
    ) -> Result<Vec<DraftId>, StoreError> {
        self.durable_step(move |db| {
            for notice in &notices {
                if !db.exists(
                    &format!(
                        "SELECT 1 FROM item_notices AS n WHERE n.id = ?1 AND NOT {IS_ANSWERED}"
                    ),
                    [notice],
                )? {
                    return Ok(Vec::new());
                }
            }
            if orders.is_empty() {
                settle(db, None, &notices)?;
            }
            let mut queued: Vec<DraftId> = Vec::with_capacity(orders.len());
            for order in &orders {
                let id = queue(db, order)?;
                // The press is called by its first mail.
                let press = queued.first().copied().unwrap_or(id);
                for notice in &notices {
                    db.run(
                        "INSERT INTO notice_mails (notice_id, draft_id, press) VALUES (?1, ?2, ?3)",
                        params![notice, id.raw(), press.raw()],
                    )?;
                }
                queued.push(id);
            }
            Ok(queued)
        })
        .await
    }

    /// Nobody has to be told of `event`, or of what `notices` say, any more: the user left it as it is.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn leave_notices(
        &self,
        event: Option<EventId>,
        notices: Vec<i64>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| settle(db, event, &notices))
            .await
    }

    /// The mails that answer the same question to the user as the mail `id`: they are taken back together
    /// ([`Store::take_meeting_back`]). `None` when one of them is out: then none is.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn meetings_beside(&self, id: DraftId) -> Result<Option<Vec<DraftId>>, StoreError> {
        self.call(move |connection, path| beside(Db::new(connection, path), id))
            .await
    }

    /// Takes a mail about a meeting out of the outbox for good: it was never sent, and the answer in it never given. Those that answer
    /// the same question to the user go with it, all or none, and it is asked again. One that is gone already, or is no such mail, is
    /// left as it is.
    ///
    /// The mails that were taken out are returned.
    ///
    /// # Errors
    ///
    /// [`StoreError::MayBeOut`] when one was sent or may have been, and the write errors of [`Store::add_account`].
    pub async fn take_meeting_back(&self, id: DraftId) -> Result<Vec<DraftId>, StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let (taken, gone) = writing::lasting(connection, path, |db| {
                let beside = beside(db, id)?;
                let mut taken = beside.ok_or(StoreError::MayBeOut { draft: id })?;
                taken.push(id);
                let mut gone = Vec::new();
                for one in &taken {
                    gone.extend(take_out(db, *one)?);
                }
                Ok((taken, gone))
            })?;
            files.remove(&gone);
            Ok(taken)
        })
        .await
    }

    /// What the user answered by mail to the meeting with this `UID`: for each occurrence the last answer that went out and those on
    /// their way, the newest first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn meeting_replies(
        &self,
        account: AccountId,
        uid: String,
    ) -> Result<Vec<MeetingReply>, StoreError> {
        self.call(move |connection, path| of_uid(Db::new(connection, path), account, &uid))
            .await
    }
}

/// The write of [`Store::queue_meeting`], for a transaction that does more.
pub(crate) fn queue(db: Db<'_>, order: &NewMeetingOrder) -> Result<DraftId, StoreError> {
    queue_named(db, order, None)
}

/// As [`queue`]; `uid` is the hash of the meeting's name where the name itself is not known any more.
fn queue_named(
    db: Db<'_>,
    order: &NewMeetingOrder,
    uid: Option<&[u8]>,
) -> Result<DraftId, StoreError> {
    let draft = NewDraft {
        account: order.account,
        key: order.key.clone(),
        fields: order.fields.clone(),
        body: String::new(),
        server: None,
    };
    let id = writing::insert_draft(db, &draft)?;
    db.run(
        "UPDATE drafts SET purpose = 'meeting', meeting = ?2 WHERE id = ?1",
        params![id.raw(), order.order],
    )?;
    let agreed = Agreed {
        version: 1,
        account: order.account,
        files: Vec::new(),
        protection: Protection::None,
    };
    let row = OutboxRow {
        state: order.state.clone(),
        attempts: 0,
        counted: 0,
        unanswered: false,
        uploads_pending: false,
        queued_at: order.queued_at,
        agreed,
    };
    writing::write_outbox(db, id, &row)?;
    if let Some(reply) = &order.reply {
        let uid = uid
            .map(<[u8]>::to_vec)
            .or_else(|| hash_of(&reply.uid))
            .ok_or_else(|| db.invalid(TABLE, "uid"))?;
        db.run(
            "INSERT INTO meeting_replies (account_id, uid, occurrence, about, answer, propose_start, propose_end, \
             stamped_at, draft_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                order.account.to_string(),
                uid,
                reply.occurrence,
                reply.about,
                answers::column(reply.answer),
                reply.propose.map(|(start, _)| start.unix_millis()),
                reply.propose.map(|(_, end)| end.unix_millis()),
                reply.stamped_at.unix_millis(),
                id.raw()
            ],
        )?;
    }
    Ok(id)
}

/// The other mails that answer the same question to the user; `None` when one of them is out.
fn beside(db: Db<'_>, id: DraftId) -> Result<Option<Vec<DraftId>>, StoreError> {
    if db.exists(
        "SELECT 1 FROM notice_mails WHERE draft_id = ?1 AND state = ?2",
        params![id.raw(), PARTLY_OUT],
    )? {
        return Ok(None);
    }
    let ids: Vec<i64> = db.all(
        "SELECT DISTINCT b.draft_id FROM notice_mails AS a JOIN notice_mails AS b ON b.notice_id = a.notice_id \
           AND b.press = a.press \
         WHERE a.draft_id = ?1 AND b.draft_id <> ?1 ORDER BY b.draft_id",
        [id.raw()],
        |row| row.get(0),
    )?;
    let ids: Result<Vec<_>, _> = ids
        .into_iter()
        .map(|id| DraftId::from_raw(id).ok_or_else(|| db.invalid("notice_mails", "draft_id")))
        .collect();
    ids.map(Some)
}

/// Whether the mail `id`, which was thrown away, may not come back into the outbox: its question was asked again meanwhile, and answered by
/// another mail or left as it is. People would hear of the same thing twice.
pub(crate) fn is_overtaken(db: Db<'_>, id: DraftId) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM notice_mails AS m WHERE m.draft_id = ?1 AND (m.state = ?2 \
           OR (m.state = ?3 AND NOT EXISTS (SELECT 1 FROM item_notices AS n WHERE n.id = m.notice_id)) \
           OR EXISTS (SELECT 1 FROM notice_mails AS o JOIN drafts AS d ON d.id = o.draft_id \
             WHERE o.notice_id = m.notice_id AND o.press <> m.press AND d.dropped = 0))",
        params![id.raw(), OVERTAKEN, OPEN],
    )
}

/// These questions are over, and with them that of their events and of `event`.
fn settle(db: Db<'_>, event: Option<EventId>, notices: &[i64]) -> Result<(), StoreError> {
    if let Some(event) = event {
        db.run(
            "UPDATE events SET told_unknown = 0 WHERE id = ?1",
            [event.raw()],
        )?;
    }
    for notice in notices {
        db.run(
            "UPDATE events SET told_unknown = 0 WHERE id = (SELECT event_id FROM item_notices WHERE id = ?1)",
            [notice],
        )?;
        // What still waits in the outbox goes on; what was thrown away stays so.
        db.run(
            "UPDATE notice_mails SET state = ?2 WHERE notice_id = ?1 AND state = ?3 \
               AND draft_id IN (SELECT id FROM drafts WHERE dropped = 1)",
            params![notice, OVERTAKEN, OPEN],
        )?;
        db.run("DELETE FROM item_notices WHERE id = ?1", [notice])?;
    }
    Ok(())
}

/// Deletes the order `id`; the files nobody needs any more.
fn take_out(db: Db<'_>, id: DraftId) -> Result<Vec<String>, StoreError> {
    if !db.exists(
        "SELECT 1 FROM drafts WHERE id = ?1 AND purpose = 'meeting'",
        [id.raw()],
    )? {
        return Ok(Vec::new());
    }
    let mut gone = parcels::end(db, id, Ending::Draft)?;
    gone.extend(writing::delete_with_files(db, id)?);
    Ok(gone)
}

/// The mail `id` was sent, and its draft goes next: the answer in it, if there is one, is the last one given, unless a later one was sent
/// before it. The question it answers is over.
pub(crate) fn was_given(db: Db<'_>, id: DraftId) -> Result<(), StoreError> {
    let notices: Vec<i64> = db.all(
        "SELECT notice_id FROM notice_mails WHERE draft_id = ?1",
        [id.raw()],
        |row| row.get(0),
    )?;
    db.run(
        "UPDATE notice_mails SET state = ?2 WHERE state <> ?3 AND EXISTS (SELECT 1 FROM notice_mails AS m \
           WHERE m.draft_id = ?1 AND m.notice_id = notice_mails.notice_id AND m.press = notice_mails.press)",
        params![id.raw(), PARTLY_OUT, OVERTAKEN],
    )?;
    settle(db, None, &notices)?;
    db.run(
        "DELETE FROM meeting_replies WHERE id IN (SELECT g.id FROM meeting_replies AS o JOIN meeting_replies AS g \
           ON g.account_id = o.account_id AND g.uid = o.uid AND g.occurrence = o.occurrence AND g.draft_id IS NULL \
         WHERE o.draft_id = ?1 AND g.stamped_at <= o.stamped_at)",
        [id.raw()],
    )?;
    db.run(
        "UPDATE meeting_replies SET draft_id = NULL WHERE draft_id = ?1 AND NOT EXISTS (SELECT 1 FROM meeting_replies AS g \
           WHERE g.account_id = meeting_replies.account_id AND g.uid = meeting_replies.uid \
             AND g.occurrence = meeting_replies.occurrence AND g.draft_id IS NULL)",
        [id.raw()],
    )?;
    Ok(())
}

fn of_uid(db: Db<'_>, account: AccountId, uid: &str) -> Result<Vec<MeetingReply>, StoreError> {
    // A mail that was sent stays in the outbox while its copy for Sent is under way, and one that was thrown away says nothing.
    let rows = db.all(
        "SELECT r.occurrence, r.about, r.answer, r.propose_start, r.propose_end, r.stamped_at, \
           CASE WHEN o.state = 'sent' THEN NULL ELSE r.draft_id END \
         FROM meeting_replies AS r LEFT JOIN outbox AS o ON o.draft_id = r.draft_id \
         LEFT JOIN drafts AS d ON d.id = r.draft_id \
         WHERE r.account_id = ?1 AND r.uid = ?2 AND coalesce(d.dropped, 0) = 0 ORDER BY r.stamped_at DESC, r.id DESC",
        params![account.to_string(), hash_of(uid)],
        |row| {
            let time = |column| -> rusqlite::Result<Option<Timestamp>> {
                let millis: Option<i64> = row.get(column)?;
                Ok(millis.map(Timestamp::from_unix_millis))
            };
            Ok((
                (row.get(0)?, row.get(1)?, row.get::<_, i64>(2)?),
                time(3)?.zip(time(4)?),
                Timestamp::from_unix_millis(row.get(5)?),
                row.get::<_, Option<i64>>(6)?,
            ))
        },
    )?;
    rows.into_iter()
        .map(
            |((occurrence, about, answer), propose, stamped_at, draft)| {
                Ok(MeetingReply {
                    occurrence,
                    about,
                    answer: answers::from_column(answer)
                        .ok_or_else(|| db.invalid(TABLE, "answer"))?,
                    propose,
                    stamped_at,
                    on_its_way: draft
                        .map(|id| {
                            DraftId::from_raw(id).ok_or_else(|| db.invalid(TABLE, "draft_id"))
                        })
                        .transpose()?,
                })
            },
        )
        .collect()
}

#[cfg(test)]
mod tests;
