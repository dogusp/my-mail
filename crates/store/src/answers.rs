//! Answers to invitations on their way to the organiser: they wait out their Undo here, and for a
//! connection, and survive a restart (`docs/DESIGN.md` §3.1, "Invitation card").

use my_mail_model::{AccountId, MessageId, ServerId, Timestamp};
use rusqlite::{Row, params};

use crate::accounts::durably;
use crate::db::Db;
use crate::{Store, StoreError};

/// What the user answers to an invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InvitationAnswer {
    /// Accept.
    Accepted,
    /// Maybe.
    Tentative,
    /// Decline.
    Declined,
}

/// An answer on its way. One meeting of an account has at most one: a newer takes its place.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingAnswer {
    /// The account that answers.
    pub account: AccountId,
    /// The server's id of the meeting in the account's calendar.
    pub event: ServerId,
    /// The message with the invitation. It may be gone by the time the answer is sent.
    pub message: MessageId,
    /// The answer.
    pub answer: InvitationAnswer,
    /// The answer there was before, which Undo goes back to.
    pub before: Option<InvitationAnswer>,
    /// The other time proposed with it, from and to.
    pub propose: Option<(Timestamp, Timestamp)>,
    /// A few words to the organiser; may be empty.
    pub comment: String,
    /// Not sent before this moment.
    pub due_at: Timestamp,
    /// When it was sent, while it is not known whether it arrived. It is never just sent again.
    pub asked_at: Option<Timestamp>,
}

impl std::fmt::Debug for PendingAnswer {
    /// Without the comment.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingAnswer")
            .field("account", &self.account)
            .field("message", &self.message)
            .field("answer", &self.answer)
            .field("propose", &self.propose)
            .field("due_at", &self.due_at)
            .field("asked_at", &self.asked_at)
            .finish_non_exhaustive()
    }
}

pub(crate) fn column(answer: InvitationAnswer) -> i64 {
    match answer {
        InvitationAnswer::Accepted => 0,
        InvitationAnswer::Tentative => 1,
        InvitationAnswer::Declined => 2,
    }
}

pub(crate) fn from_column(value: i64) -> Option<InvitationAnswer> {
    match value {
        0 => Some(InvitationAnswer::Accepted),
        1 => Some(InvitationAnswer::Tentative),
        2 => Some(InvitationAnswer::Declined),
        _ => None,
    }
}

/// A row, or `None` when it holds what my-mail never writes.
fn read(row: &Row<'_>) -> rusqlite::Result<Option<PendingAnswer>> {
    let time = |column: usize| -> rusqlite::Result<Option<Timestamp>> {
        Ok(row
            .get::<_, Option<i64>>(column)?
            .map(Timestamp::from_unix_millis))
    };
    let (Ok(account), Ok(event), Some(message), Some(answer)) = (
        row.get::<_, String>(0)?.parse(),
        row.get::<_, String>(1)?.parse(),
        MessageId::from_raw(row.get(2)?),
        from_column(row.get(3)?),
    ) else {
        return Ok(None);
    };
    Ok(Some(PendingAnswer {
        account,
        event,
        message,
        answer,
        before: row.get::<_, Option<i64>>(4)?.and_then(from_column),
        propose: time(5)?.zip(time(6)?),
        comment: row.get(7)?,
        due_at: Timestamp::from_unix_millis(row.get(8)?),
        asked_at: time(9)?,
    }))
}

impl Store {
    /// Every answer on its way, the first due first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn pending_answers(&self) -> Result<Vec<PendingAnswer>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT account_id, event_id, message_id, answer, before, propose_start, \
                 propose_end, comment, due_at, asked_at FROM meeting_answers \
                 ORDER BY due_at, account_id, event_id",
                [],
                read,
            )?
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| db.invalid("meeting_answers", "event_id"))
        })
        .await
    }

    /// Keeps an answer until it is sent, in place of one to the same meeting.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn put_answer(&self, answer: PendingAnswer) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            durably(connection, path, |connection| {
                let db = Db::new(connection, path);
                let account = answer.account.to_string();
                if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&account])? {
                    return Err(StoreError::NotFound { id: answer.account });
                }
                db.run(
                    "INSERT OR REPLACE INTO meeting_answers (account_id, event_id, message_id, \
                     answer, before, propose_start, propose_end, comment, due_at, asked_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        account,
                        answer.event.as_str(),
                        answer.message.raw(),
                        column(answer.answer),
                        answer.before.map(column),
                        answer.propose.map(|(start, _)| start.unix_millis()),
                        answer.propose.map(|(_, end)| end.unix_millis()),
                        answer.comment,
                        answer.due_at.unix_millis(),
                        answer.asked_at.map(Timestamp::unix_millis)
                    ],
                )?;
                Ok(())
            })
        })
        .await
    }

    /// Forgets the answer to a meeting: it was given, taken back, or cannot be given.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn drop_answer(&self, account: AccountId, event: ServerId) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).run(
                "DELETE FROM meeting_answers WHERE account_id = ?1 AND event_id = ?2",
                [account.to_string().as_str(), event.as_str()],
            )?;
            Ok(())
        })
        .await
    }
}
