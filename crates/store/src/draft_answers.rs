//! The message a draft answers (`draft_answers`; the table is in `ids.rs`). It is a table and no part of what a window writes, because the
//! server can give the message another id while the window is open, and the window would write the old one back.
//!
//! An answer needs the ids the original carries also when the original is gone, so they are kept with it.

use my_mail_model::{AccountId, DraftId, InternetId, MessageId, References, ServerId};
use rusqlite::params;

use crate::db::Db;
use crate::{Store, StoreError};

const TABLE: &str = "draft_answers";

/// The message a draft answers or forwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftAnswer {
    /// The account whose message it is, which can be another than the draft's.
    pub account: AccountId,
    /// Our number of it. It may be gone.
    pub message: MessageId,
    /// The server's id of it, as it is now.
    pub server_id: ServerId,
    /// Its `Message-ID`, for `In-Reply-To`.
    pub internet_id: Option<InternetId>,
    /// Its `References`, for those of the answer.
    pub references: References,
}

fn read(db: Db<'_>, draft: DraftId) -> Result<Option<DraftAnswer>, StoreError> {
    let row = db.first(
        "SELECT account_id, message_id, server_id, internet_id, refs FROM draft_answers WHERE draft_id = ?1",
        [draft.raw()],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        },
    )?;
    let Some((account, message, server_id, internet_id, references)) = row else {
        return Ok(None);
    };
    let invalid = |column| db.invalid(TABLE, column);
    Ok(Some(DraftAnswer {
        account: account.parse().map_err(|_| invalid("account_id"))?,
        message: MessageId::from_raw(message).ok_or_else(|| invalid("message_id"))?,
        server_id: server_id.parse().map_err(|_| invalid("server_id"))?,
        internet_id: internet_id
            .map(|text| InternetId::new(&text).ok_or_else(|| invalid("internet_id")))
            .transpose()?,
        references: References::new(&references),
    }))
}

fn write(db: Db<'_>, draft: DraftId, answer: Option<&DraftAnswer>) -> Result<(), StoreError> {
    let Some(answer) = answer else {
        db.run(
            "DELETE FROM draft_answers WHERE draft_id = ?1",
            [draft.raw()],
        )?;
        return Ok(());
    };
    // A draft that was thrown away meanwhile answers nothing.
    db.run(
        "INSERT OR REPLACE INTO draft_answers (draft_id, account_id, message_id, server_id, internet_id, refs) \
         SELECT id, ?2, ?3, ?4, ?5, ?6 FROM drafts WHERE id = ?1",
        params![
            draft.raw(),
            answer.account.to_string(),
            answer.message.raw(),
            answer.server_id.as_str(),
            answer.internet_id.as_ref().map(InternetId::as_str),
            answer.references.to_line()
        ],
    )?;
    Ok(())
}

impl Store {
    /// The message `draft` answers. `None` for a new mail, and for a draft from before this was kept.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn draft_answer(&self, draft: DraftId) -> Result<Option<DraftAnswer>, StoreError> {
        self.call(move |connection, path| read(Db::new(connection, path), draft))
            .await
    }

    /// Notes which message `draft` answers, on the disk when this returns. For a draft that is gone nothing is noted.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_draft_answer(
        &self,
        draft: DraftId,
        answer: Option<DraftAnswer>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| write(db, draft, answer.as_ref()))
            .await
    }
}
