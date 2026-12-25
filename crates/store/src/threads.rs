//! Which conversation a message is of, where the server does not say (IMAP).
//!
//! The list knows `messages.conversation_id` and nothing else. Where a server gives it, it stays as it is. Elsewhere it is made here, from the
//! ids that messages carry: a message is in the conversation of the mail it answers.
//!
//! - **`thread_ids` has every id a message names**, also of mail that never came, with its conversation: two answers to a mail that nobody has here are
//!   one conversation all the same, and the order in which mail comes in does not matter.
//! - **Whoever names an id gets into its conversation, and no more.** A stranger who knows ids could otherwise tie any two conversations together
//!   for good, and what is done to a conversation is done to all of it. So a message whose ids are of several conversations makes one of them only
//!   when everybody there has its subject, but for `Re:` and the like. And a message that others named before it came (a mailbox is read from the
//!   newest to the oldest) is let in only where everybody has its subject, or everybody names it: else it begins its own, and takes its id back unless somebody
//!   there has the same one.
//! - **`message_refs` has the references of a message**, for an answer to it whose text is not here, and to work out its conversation again.
//! - A conversation is called after the number of the message that began it, which is never given twice.

use std::collections::BTreeSet;

use my_mail_model::{FolderId, InternetId, MessageId, References};
use rusqlite::params;

use crate::db::Db;
use crate::{Store, StoreError};

/// The migration of conversations. What is here of mail servers has no references yet: such folders are read anew, and what is here stays meanwhile.
///
/// `messages_by_talk` has the conversations made here alone, so that a mailbox whose server makes them pays nothing for it.
pub(crate) const SCHEMA: &str = "CREATE TABLE thread_ids (
        account_id      TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        internet_id     TEXT NOT NULL CHECK (octet_length(internet_id) BETWEEN 1 AND 998),
        conversation_id TEXT NOT NULL CHECK (length(conversation_id) BETWEEN 1 AND 1024),
        PRIMARY KEY (account_id, internet_id)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX thread_ids_by_conversation ON thread_ids (account_id, conversation_id);
    CREATE TABLE message_refs (
        message_id INTEGER NOT NULL PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        refs       TEXT    NOT NULL CHECK (octet_length(refs) BETWEEN 1 AND 16384)
    ) STRICT;
    CREATE INDEX messages_by_talk ON messages (account_id, conversation_id, subject_key)
        WHERE conversation_id >= 'my-mail:' AND conversation_id < 'my-mail;';
    UPDATE sync_passes SET last = last + 1 WHERE EXISTS (SELECT 1 FROM accounts WHERE access = 'imap');
    UPDATE message_sync SET cursor_kind = NULL, cursor = NULL, pass_open = 1, pass = (SELECT last FROM sync_passes)
        WHERE folder_id IN (SELECT f.id FROM folders AS f JOIN accounts AS a ON a.id = f.account_id
            WHERE a.access = 'imap');";

/// That a conversation of `messages` was made here, in the words of the index `messages_by_talk`.
const MADE_HERE: &str = "conversation_id >= 'my-mail:' AND conversation_id < 'my-mail;'";

/// The same of the table that a statement calls `name`.
fn made_here_of(name: &str) -> String {
    MADE_HERE.replace("conversation_id", &format!("{name}.conversation_id"))
}

/// What a message says of itself and of others, by which it is found again and joined to its conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailNames {
    /// Its `Message-ID`, when it was said.
    pub internet_id: Option<InternetId>,
    /// The messages it answers, the one it is an answer to as the last. A server that says which conversation a message is of need not say them.
    pub references: References,
}

impl MailNames {
    /// Whether nothing was said.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.internet_id.is_none() && self.references.is_empty()
    }
}

impl From<Option<InternetId>> for MailNames {
    fn from(internet_id: Option<InternetId>) -> Self {
        Self {
            internet_id,
            references: References::default(),
        }
    }
}

/// Keeps what message `id` said. What it did not say takes nothing away.
pub(crate) fn note(db: Db<'_>, id: i64, names: &MailNames) -> Result<(), StoreError> {
    if let Some(internet_id) = &names.internet_id {
        db.run(
            "UPDATE messages SET internet_id = ?2 WHERE id = ?1 AND internet_id IS NOT ?2",
            params![id, internet_id.as_str()],
        )?;
    }
    if !names.references.is_empty() {
        db.run(
            "INSERT INTO message_refs (message_id, refs) VALUES (?1, ?2) \
             ON CONFLICT DO UPDATE SET refs = excluded.refs WHERE refs <> excluded.refs",
            params![id, names.references.to_line()],
        )?;
    }
    Ok(())
}

fn references_of(db: Db<'_>, id: i64) -> Result<References, StoreError> {
    let refs: Option<String> = db.first(
        "SELECT refs FROM message_refs WHERE message_id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(refs.map(|refs| References::new(&refs)).unwrap_or_default())
}

/// How many messages are asked whether they name one that came after them. Where more are of other subjects, it begins a conversation of its own.
const MOST_ASKED: u32 = 200;

/// A message that is given its conversation.
struct Joining<'a> {
    db: Db<'a>,
    account: &'a str,
    id: i64,
    /// Its own `Message-ID`.
    own: Option<String>,
    subject: String,
    /// The conversation it was given before.
    before: Option<String>,
}

impl Joining<'_> {
    /// The conversation that messages with this id are of.
    fn conversation_of(&self, internet_id: &str) -> Result<Option<String>, StoreError> {
        self.db.first(
            "SELECT conversation_id FROM thread_ids WHERE account_id = ?1 AND internet_id = ?2",
            [self.account, internet_id],
            |row| row.get(0),
        )
    }

    /// Whether nobody in `conversation` has another subject than this message. An empty one says nothing, so it is nobody's.
    fn all_have_its_subject(&self, conversation: &str) -> Result<bool, StoreError> {
        if self.subject.is_empty() {
            return Ok(!self.is_there(conversation)?);
        }
        // Two spans of the index in place of `<>`, which would read all of a long conversation.
        for sign in ["<", ">"] {
            let sql = format!(
                "SELECT 1 FROM messages WHERE account_id = ?1 AND conversation_id = ?2 AND {MADE_HERE} \
                 AND subject_key {sign} ?3"
            );
            if self
                .db
                .exists(&sql, params![self.account, conversation, self.subject])?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `conversation` has any message.
    fn is_there(&self, conversation: &str) -> Result<bool, StoreError> {
        self.db.exists(
            &format!(
                "SELECT 1 FROM messages WHERE account_id = ?1 AND conversation_id = ?2 AND {MADE_HERE}"
            ),
            params![self.account, conversation],
        )
    }

    /// Whether everybody in `conversation` names this message, or is a copy of it.
    fn all_name_it(&self, conversation: &str, own: &str) -> Result<bool, StoreError> {
        let named = self.db.all(
            &format!(
                "SELECT m.internet_id IS ?3 OR coalesce(instr(r.refs, '<' || ?3 || '>'), 0) > 0 \
                 FROM messages AS m LEFT JOIN message_refs AS r ON r.message_id = m.id \
                 WHERE m.account_id = ?1 AND m.conversation_id = ?2 AND {} LIMIT ?4",
                made_here_of("m")
            ),
            params![self.account, conversation, own, MOST_ASKED + 1],
            |row| row.get::<_, bool>(0),
        )?;
        Ok(named.len() <= MOST_ASKED as usize && named.into_iter().all(|names| names))
    }

    /// Whether this message is let into `conversation`, in which its own id was before it came.
    fn belongs(&self, conversation: &str, own: &str) -> Result<bool, StoreError> {
        Ok(self.before.as_deref() == Some(conversation)
            || self.all_have_its_subject(conversation)?
            || self.all_name_it(conversation, own)?
            // A copy of one that is in it already, in another folder.
            || self.db.exists(
                &format!(
                    "SELECT 1 FROM messages WHERE account_id = ?1 AND conversation_id = ?2 AND {MADE_HERE} \
                     AND subject_key = ?3 AND internet_id = ?4 AND id <> ?5"
                ),
                params![self.account, conversation, self.subject, own, self.id],
            )?)
    }

    /// Whether another message in `conversation` has the id `own` as its own.
    fn is_the_id_of_another(&self, conversation: &str, own: &str) -> Result<bool, StoreError> {
        self.db.exists(
            "SELECT 1 FROM messages WHERE account_id = ?1 AND internet_id = ?2 AND conversation_id = ?3 AND id <> ?4",
            params![self.account, own, conversation, self.id],
        )
    }

    fn size(&self, conversation: &str) -> Result<i64, StoreError> {
        let size = self.db.first(
            &format!(
                "SELECT count(*) FROM messages WHERE account_id = ?1 AND conversation_id = ?2 AND {MADE_HERE}"
            ),
            params![self.account, conversation],
            |row| row.get(0),
        )?;
        Ok(size.unwrap_or_default())
    }

    /// Makes two conversations one, the smaller some of the larger, and answers which it is: a long one is not written again with every mail.
    /// `folders` gets the folders of the messages that are of another now.
    fn unite(
        &self,
        one: String,
        other: String,
        folders: &mut BTreeSet<FolderId>,
    ) -> Result<String, StoreError> {
        let (from, to) = if self.size(&one)? < self.size(&other)? {
            (one, other)
        } else {
            (other, one)
        };
        let moved = self.db.all(
            &format!(
                "UPDATE messages SET conversation_id = ?3 WHERE account_id = ?1 AND conversation_id = ?2 AND {MADE_HERE} \
                 RETURNING folder_id"
            ),
            params![self.account, from, to],
            |row| row.get::<_, i64>(0),
        )?;
        folders.extend(moved.into_iter().filter_map(FolderId::from_raw));
        self.db.run(
            "UPDATE thread_ids SET conversation_id = ?3 WHERE account_id = ?1 AND conversation_id = ?2",
            params![self.account, from, to],
        )?;
        Ok(to)
    }

    /// The id the copy in Sent has of the mail `id` names: somebody in Bcc got it under another one, which their answer names ([`crate::parcels`]).
    fn as_sent(&self, id: &InternetId) -> Result<String, StoreError> {
        let first = self.db.first(
            "SELECT first_id FROM parcel_ids WHERE internet_id = ?1 AND account_id = ?2",
            [id.as_str(), self.account],
            |row| row.get(0),
        )?;
        Ok(first.unwrap_or_else(|| id.as_str().to_owned()))
    }

    /// The conversation of this message, which names `references`; every id it has is of it then, unless it was of another before.
    fn join(
        &self,
        references: &References,
        folders: &mut BTreeSet<FolderId>,
    ) -> Result<String, StoreError> {
        let named: Vec<String> = references
            .iter()
            .map(|id| self.as_sent(id))
            .collect::<Result<_, _>>()?;
        let mut known = Vec::new();
        let mut taken_back = false;
        if let Some(own) = &self.own
            && let Some(conversation) = self.conversation_of(own)?
        {
            if self.belongs(&conversation, own)? {
                known.push(conversation);
            } else {
                // Somebody there has this very id: it stays theirs, and answers that name it go on coming to them.
                taken_back = !self.is_the_id_of_another(&conversation, own)?;
            }
        }
        // The mail it is an answer to before the older ones.
        for named in named.iter().rev() {
            let conversation = self.conversation_of(named)?;
            known.extend(conversation.filter(|one| !known.contains(one)));
        }
        let mut known = known.into_iter();
        let mut conversation = known
            .next()
            .unwrap_or_else(|| format!("my-mail:{}", self.id));
        for other in known {
            if self.all_have_its_subject(&conversation)? && self.all_have_its_subject(&other)? {
                conversation = self.unite(conversation, other, folders)?;
            }
        }
        if taken_back {
            self.db.run(
                "UPDATE thread_ids SET conversation_id = ?3 WHERE account_id = ?1 AND internet_id = ?2",
                params![self.account, self.own, conversation],
            )?;
        }
        let ids = self.own.as_deref().into_iter();
        for one in ids.chain(named.iter().map(String::as_str)) {
            self.db.run(
                "INSERT INTO thread_ids (account_id, internet_id, conversation_id) VALUES (?1, ?2, ?3) \
                 ON CONFLICT DO NOTHING",
                [self.account, one, &conversation],
            )?;
        }
        Ok(conversation)
    }
}

/// Gives message `id`, of which the server did not say it, its conversation. Answers in which folders messages are of another conversation than
/// before, that of `id` not counted. A message that names nobody and has no name itself is a conversation of its own, as it is without this.
pub(crate) fn join(db: Db<'_>, account: &str, id: i64) -> Result<BTreeSet<FolderId>, StoreError> {
    let mut folders = BTreeSet::new();
    let joining = db.first(
        "SELECT internet_id, subject_key, conversation_id FROM messages WHERE id = ?1",
        [id],
        |row| {
            Ok(Joining {
                db,
                account,
                id,
                own: row.get(0)?,
                subject: row.get(1)?,
                before: row.get(2)?,
            })
        },
    )?;
    let Some(joining) = joining else {
        return Ok(folders);
    };
    let references = references_of(db, id)?;
    if joining.own.is_some() || !references.is_empty() {
        let conversation = joining.join(&references, &mut folders)?;
        db.run(
            "UPDATE messages SET conversation_id = ?2 WHERE id = ?1 AND conversation_id IS NOT ?2",
            params![id, conversation],
        )?;
    }
    Ok(folders)
}

/// A full pass of `folder` of `account` ended: the ids of conversations nobody has a message of are forgotten. Else a stranger could fill the disk
/// with them. Not while another folder is still read: a message may only have moved there, and once is enough for a first load of a hundred folders.
pub(crate) fn sweep(db: Db<'_>, account: &str, folder: FolderId) -> Result<(), StoreError> {
    let others_read = db.exists(
        "SELECT 1 FROM message_sync AS s JOIN folders AS f ON f.id = s.folder_id \
         WHERE f.account_id = ?1 AND s.pass_open = 1 AND s.folder_id <> ?2",
        params![account, folder.raw()],
    )?;
    if others_read {
        return Ok(());
    }
    db.run(
        &format!(
            "DELETE FROM thread_ids WHERE account_id = ?1 AND NOT EXISTS (SELECT 1 FROM messages AS m \
             WHERE m.account_id = thread_ids.account_id AND m.conversation_id = thread_ids.conversation_id \
             AND {})",
            made_here_of("m")
        ),
        [account],
    )?;
    Ok(())
}

impl Store {
    /// The messages that `message` answers, the oldest first, for an answer to it. None when it names nobody, or when the server
    /// gave its conversation in their place.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn references(&self, message: MessageId) -> Result<References, StoreError> {
        self.call(move |connection, path| references_of(Db::new(connection, path), message.raw()))
            .await
    }
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod tests;
