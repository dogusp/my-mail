//! What was read of messages: their bodies, the records of their attachments and the pictures inside
//! them, kept so that a message opens at once and without a connection.
//!
//! The rows are in the database and the contents are files beside it, named by their hash
//! ([`crate::contents`]). What holds, whatever happens in between:
//!
//! - **never another message's body**: a body is found by its message's row, its content by the hash
//!   in that row, and what is read is checked against the hash;
//! - **never an old one taken for current**: the server's news of a message raise its revision
//!   (a trigger, migration 6), and a body is current only with the revision it was asked for at;
//! - **for as long as the user chose** ([`Store::tidy_bodies`]), and no other limit: a size nobody is
//!   told of would contradict the setting;
//! - **nothing is left behind**: rows go with their message, folder or account (cascades), triggers
//!   note the contents nobody uses any more, and [`Store::tidy_bodies`] removes their files, and
//!   files without a row, which a crash can leave.
//!
//! The methods here use Tokio's blocking pool for the files, so unlike the rest of the store they
//! need a Tokio runtime.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use my_mail_model::{
    AccountId, ClaimedAddress, ConversationKey, ConversationPlace, DisplayName, FolderRole,
    Mailbox, MeetingMessage, MessageId, MessageSummary, SafeFileName, ServerId, Timestamp,
};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::contents::{Contents, Hash};
use crate::db::Db;
use crate::messages::meeting_to_column;
use crate::{Store, StoreError, folders, labels, messages, opened_texts, protected};

/// A month on average, in milliseconds.
pub(crate) const MONTH: i64 = 2_629_746_000;

/// Mail older than what is kept, opened again, stays this long after it was used, in milliseconds: a
/// week.
const RECENT_USE: i64 = 7 * 86_400_000;

/// How many contents one request of the clean-up handles, so lists are served in between.
pub(crate) const TIDY_CHUNK: usize = 500;

/// What a body is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// Plain text.
    Text,
    /// HTML as the server gave it: not sanitised.
    Html,
}

/// What an attachment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    /// A file.
    File,
    /// An attached message, meeting or contact.
    Item,
    /// A link to a file in the cloud; it has no content.
    Link,
    /// Something this version does not know.
    Other,
}

/// What is kept of an attachment. `Debug` shows neither its name nor its content id.
#[derive(Clone, PartialEq, Eq)]
pub struct AttachmentRecord {
    /// The server's id.
    pub server_id: ServerId,
    /// What it is.
    pub kind: AttachmentKind,
    /// Its name as the sender wrote it, cleaned to be shown.
    pub name: String,
    /// The name to save it under.
    pub file_name: SafeFileName,
    /// Its media type as the sender claims it; may be empty.
    pub media_type: String,
    /// About how many bytes it has.
    pub size: u64,
    /// Whether it says it is part of the text.
    pub is_inline: bool,
    /// The name the text calls it by.
    pub content_id: Option<String>,
}

impl fmt::Debug for AttachmentRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachmentRecord")
            .field("server_id", &self.server_id)
            .field("kind", &self.kind)
            .field("size", &self.size)
            .field("is_inline", &self.is_inline)
            .finish_non_exhaustive()
    }
}

/// A message's body and what came with it. `Debug` shows sizes only.
#[derive(Clone, PartialEq, Eq)]
pub struct KeptBody {
    /// What it is written in.
    pub kind: BodyKind,
    /// The body.
    pub content: String,
    /// Where answers go, when the sender asked for another address.
    pub reply_to: Vec<Mailbox>,
    /// The Bcc recipients of the user's own mail.
    pub bcc: Vec<Mailbox>,
    /// The message in the provider's web mail.
    pub web_link: Option<String>,
    /// Its attachments, the pictures inside the text among them.
    pub attachments: Vec<AttachmentRecord>,
    /// What an invitation said when it was read, in a form of the caller's own.
    pub meeting: Option<String>,
}

impl fmt::Debug for KeptBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeptBody")
            .field("kind", &self.kind)
            .field("bytes", &self.content.len())
            .field("attachments", &self.attachments)
            .field("meeting", &self.meeting.is_some())
            .finish_non_exhaustive()
    }
}

/// How often the server's news of a message may have changed its body. Read it before asking for the
/// body, and keep the body with it.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BodyRevision(i64);

/// Everything the database knows about a message to be read, but its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageToRead {
    /// The message as the list shows it.
    pub message: MessageSummary,
    /// Its To recipients.
    pub to: Vec<Mailbox>,
    /// Its Cc recipients.
    pub cc: Vec<Mailbox>,
    /// The revision its body has now.
    pub revision: BodyRevision,
    /// The role of the folder it is in.
    pub role: FolderRole,
    /// The account's own addresses in comparison form ([`ClaimedAddress::key`]).
    pub own: Vec<String>,
    /// Whether the user chose to always load the pictures of its From address.
    pub pictures_allowed: bool,
}

/// A message of a conversation, before it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationPart {
    /// The message.
    pub id: MessageId,
    /// When it came.
    pub received_at: Timestamp,
    /// Whether it is read.
    pub read: bool,
    /// Whether a current body of it is kept here.
    pub kept: bool,
    /// Who it is from.
    pub from: Option<Mailbox>,
}

/// Somebody whose pictures always load. `Debug` shows neither name nor address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureSender {
    /// The name in the message it was allowed from; may be empty.
    pub name: DisplayName,
    /// The address, in comparison form.
    pub address: ClaimedAddress,
    /// When it was allowed.
    pub allowed_at: Timestamp,
}

/// What [`Store::block_everywhere`] took away.
#[derive(Clone, PartialEq, Eq)]
pub struct BlockedSender(Vec<(String, String, String, i64)>);

impl fmt::Debug for BlockedSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlockedSender({} accounts)", self.0.len())
    }
}

/// What became of a body or a picture that was to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeping {
    /// It is kept.
    Kept,
    /// Its message, or the body it belongs to, is gone.
    Gone,
}

/// Someone, as a column holds them.
#[derive(Serialize, Deserialize)]
struct Person(String, String);

fn write_people(people: &[Mailbox]) -> String {
    let people: Vec<Person> = people
        .iter()
        .map(|person| {
            Person(
                person.name.as_str().to_owned(),
                person.address.as_str().to_owned(),
            )
        })
        .collect();
    // Lists of strings can always be written.
    serde_json::to_string(&people).unwrap_or_else(|_| "[]".to_owned())
}

fn read_people(db: Db<'_>, text: &str, column: &'static str) -> Result<Vec<Mailbox>, StoreError> {
    let people: Vec<Person> =
        serde_json::from_str(text).map_err(|_| db.invalid("message_bodies", column))?;
    Ok(people
        .into_iter()
        .map(|Person(name, address)| Mailbox {
            name: DisplayName::new(&name),
            address: ClaimedAddress::new(&address),
        })
        .collect())
}

fn kind_column(kind: AttachmentKind) -> i64 {
    match kind {
        AttachmentKind::File => 0,
        AttachmentKind::Item => 1,
        AttachmentKind::Link => 2,
        AttachmentKind::Other => 3,
    }
}

fn kind_from(column: i64) -> AttachmentKind {
    match column {
        0 => AttachmentKind::File,
        1 => AttachmentKind::Item,
        2 => AttachmentKind::Link,
        _ => AttachmentKind::Other,
    }
}

fn size_column(size: u64) -> i64 {
    i64::try_from(size).unwrap_or(i64::MAX)
}

/// Runs work on files away from the runtime's threads.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, StoreError> + Send + 'static,
) -> Result<T, StoreError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| StoreError::Interrupted)?
}

impl Store {
    /// What is known of the message `id` for reading it; `None` when there is none, or a draft that only this
    /// computer has, which is written on and not read.
    ///
    /// # Errors
    ///
    /// As [`Store::message`].
    pub async fn message_to_read(
        &self,
        id: MessageId,
    ) -> Result<Option<MessageToRead>, StoreError> {
        self.call(move |connection, path| to_read(connection, path, id))
            .await
    }

    /// The messages to show for the conversation `key`: those of its folder, and what the account
    /// has of it elsewhere (the user's own answers in Sent Items above all), but for drafts, junk
    /// and what was deleted, which only count when `key` names their own folder. The newest first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn conversation_to_read(
        &self,
        key: ConversationKey,
    ) -> Result<Vec<ConversationPart>, StoreError> {
        self.call(move |connection, path| conversation(Db::new(connection, path), &key))
            .await
    }

    /// The body kept for the message `id`, and whether it is still current; `None` when none is
    /// kept or its file is broken (then it is forgotten). It counts as used now.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`], the errors of reading a file ([`StoreError::Io`],
    /// [`StoreError::ReadOnly`]), and those of [`Store::accounts`].
    pub async fn body(&self, id: MessageId) -> Result<Option<(KeptBody, bool)>, StoreError> {
        let row = self
            .call(move |connection, path| body_row(Db::new(connection, path), id, Timestamp::now()))
            .await?;
        let Some((mut body, current, hash)) = row else {
            return Ok(None);
        };
        if let Some(Ok(content)) = self.read_content(hash).await?.map(String::from_utf8) {
            body.content = content;
            Ok(Some((body, current)))
        } else {
            self.forget_body(id, hash).await?;
            Ok(None)
        }
    }

    /// Which of `ids` have no current body here, in the order given. Messages that do not exist are
    /// left out, and so are drafts only this computer has: no server has a body of theirs.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn without_body(&self, ids: Vec<MessageId>) -> Result<Vec<MessageId>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let mut found = Vec::new();
            for id in ids {
                if db.exists(
                    "SELECT 1 FROM messages m WHERE m.id = ?1 \
                     AND m.server_id NOT LIKE 'my-mail:draft:%' AND NOT EXISTS (SELECT 1 FROM \
                     message_bodies b WHERE b.message_id = m.id AND b.revision = m.body_revision)",
                    [id.raw()],
                )? {
                    found.push(id);
                }
            }
            Ok(found)
        })
        .await
    }

    /// Keeps the body of the message `id`, asked for at `revision`, in place of the one before.
    /// Pictures kept for attachments it still has stay.
    ///
    /// # Errors
    ///
    /// [`StoreError::DiskFull`], [`StoreError::ReadOnly`] and [`StoreError::Io`] when the file cannot
    /// be written, and the write errors of [`Store::add_account`].
    pub async fn keep_body(
        &self,
        id: MessageId,
        revision: BodyRevision,
        body: Arc<KeptBody>,
    ) -> Result<Keeping, StoreError> {
        self.keep_with_source(id, revision, body, None).await
    }

    /// As [`keep_body`](Self::keep_body), with the message as it came if something in it is signed or encrypted.
    pub(crate) async fn keep_with_source(
        &self,
        id: MessageId,
        revision: BodyRevision,
        body: Arc<KeptBody>,
        source: Option<Arc<Vec<u8>>>,
    ) -> Result<Keeping, StoreError> {
        let contents = Arc::clone(self.contents());
        let written = Arc::clone(&body);
        let (hash, incoming, source) = blocking(move || {
            let content = written.content.as_bytes();
            let incoming = contents.write(content)?;
            let source = source
                .map(|source| Ok::<_, StoreError>((Hash::of(&source), contents.write(&source)?)));
            Ok((Hash::of(content), incoming, source.transpose()?))
        })
        .await?;
        let contents = Arc::clone(self.contents());
        let mut placed = vec![hash];
        placed.extend(source.as_ref().map(|(hash, _)| *hash));
        self.call(move |connection, path| {
            changing(connection, path, &contents, &placed, |db| {
                if !db.exists("SELECT 1 FROM messages WHERE id = ?1", [id.raw()])? {
                    return Ok(Keeping::Gone);
                }
                add_content(db, hash, incoming.size)?;
                contents.place(incoming, hash)?;
                // What was inside of it goes with the body before, and is the same when this is the same message.
                let sums = (hash.0, source.as_ref().map(|(hash, _)| hash.0));
                let inside = opened_texts::of_the_same(db, id, sums)?;
                // The source of the body before goes with it, too.
                write_body(db, id, revision, &body, hash, Timestamp::now())?;
                if let Some((hash, incoming)) = source {
                    add_content(db, hash, incoming.size)?;
                    contents.place(incoming, hash)?;
                    protected::write_source(db, id, hash)?;
                }
                if let Some(inside) = inside {
                    opened_texts::write(db, id, &inside)?;
                }
                Ok(Keeping::Kept)
            })
        })
        .await
    }

    /// Notes what the message `id` has to do with a meeting, which its text said and no list of the server's (Gmail). It holds for as long as
    /// the message is here: a page that knows nothing of it takes nothing away. Answers whether that is news, so that the lists are to
    /// show it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn mark_meeting(
        &self,
        id: MessageId,
        meeting: MeetingMessage,
    ) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            let changed = Db::new(connection, path).run(
                "UPDATE messages SET meeting = ?2 WHERE id = ?1 AND meeting IS NOT ?2",
                params![id.raw(), meeting_to_column(meeting)],
            )?;
            Ok(changed > 0)
        })
        .await
    }

    /// Replaces what is kept of the invitation of the message `id`. Nothing happens when no body is
    /// kept for it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_meeting(&self, id: MessageId, meeting: String) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).run(
                "UPDATE message_bodies SET meeting = ?2 WHERE message_id = ?1",
                params![id.raw(), meeting],
            )?;
            Ok(())
        })
        .await
    }

    /// The content kept for an attachment of the message `id`: a file, or a picture inside its text.
    ///
    /// # Errors
    ///
    /// As [`Store::body`].
    pub async fn part(
        &self,
        id: MessageId,
        attachment: ServerId,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        let hash = self
            .call(move |connection, path| {
                let hash = Db::new(connection, path).first(
                    "SELECT content FROM message_attachments WHERE message_id = ?1 AND \
                     server_id = ?2 AND content IS NOT NULL",
                    params![id.raw(), attachment.as_str()],
                    |row| row.get::<_, [u8; 32]>(0),
                )?;
                Ok(hash.map(Hash))
            })
            .await?;
        match hash {
            Some(hash) => self.read_content(hash).await,
            None => Ok(None),
        }
    }

    /// Keeps the content of an attachment of the message `id`, whose body is kept.
    ///
    /// # Errors
    ///
    /// As [`Store::keep_body`].
    pub async fn keep_part(
        &self,
        id: MessageId,
        attachment: ServerId,
        content: Arc<Vec<u8>>,
    ) -> Result<Keeping, StoreError> {
        let contents = Arc::clone(self.contents());
        let (hash, incoming) =
            blocking(move || Ok((Hash::of(&content), contents.write(&content)?))).await?;
        let contents = Arc::clone(self.contents());
        self.call(move |connection, path| {
            changing(connection, path, &contents, &[hash], |db| {
                let of = params![id.raw(), attachment.as_str()];
                let before: Option<Option<[u8; 32]>> = db.first(
                    "SELECT content FROM message_attachments WHERE message_id = ?1 AND \
                     server_id = ?2",
                    of,
                    |row| row.get(0),
                )?;
                let Some(before) = before else {
                    return Ok(Keeping::Gone);
                };
                add_content(db, hash, incoming.size)?;
                contents.place(incoming, hash)?;
                db.run(
                    "UPDATE message_attachments SET content = ?3 WHERE message_id = ?1 AND \
                     server_id = ?2",
                    params![id.raw(), attachment.as_str(), hash.0],
                )?;
                if let Some(before) = before {
                    loosen(db, Hash(before))?;
                }
                Ok(Keeping::Kept)
            })
        })
        .await
    }

    /// Lets the pictures of messages from `sender` always load in `account`.
    ///
    /// What counts is the whole address, never a domain or the name, and only in the account it was
    /// allowed in; the name is kept for the list of them. An empty address cannot be allowed.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn allow_pictures(
        &self,
        account: AccountId,
        sender: Mailbox,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            require_account(db, account)?;
            if !sender.address.is_empty() {
                // Kept as it is written, as the list of them shows it.
                db.run(
                    "INSERT INTO picture_senders (account_id, address_key, name, allowed_at) \
                     SELECT ?1, lower(?2), ?3, ?4 WHERE NOT EXISTS (SELECT 1 FROM picture_senders \
                       WHERE account_id = ?1 AND address_key(address_key) = address_key(?2))",
                    params![
                        account.to_string(),
                        sender.address.as_str(),
                        sender.name.as_str(),
                        Timestamp::now().unix_millis()
                    ],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// Blocks the pictures of messages from `address` in `account` again.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn block_pictures(
        &self,
        account: AccountId,
        address: ClaimedAddress,
    ) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).run(
                "DELETE FROM picture_senders WHERE account_id = ?1 AND address_key(address_key) = ?2",
                [account.to_string(), address.key()],
            )?;
            Ok(())
        })
        .await
    }

    /// Whose pictures always load, in any account, the newest first: each address once, with the
    /// name and the day of the account that allowed it last.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn picture_senders(&self) -> Result<Vec<PictureSender>, StoreError> {
        self.call(|connection, path| {
            // SQLite takes the other columns from the row that has the maximum.
            Db::new(connection, path).all(
                "SELECT address_key, name, max(allowed_at) FROM picture_senders \
                 GROUP BY address_key(address_key) ORDER BY max(allowed_at) DESC, address_key",
                [],
                |row| {
                    Ok(PictureSender {
                        address: ClaimedAddress::new(&row.get::<_, String>(0)?),
                        name: DisplayName::new(&row.get::<_, String>(1)?),
                        allowed_at: Timestamp::from_unix_millis(row.get(2)?),
                    })
                },
            )
        })
        .await
    }

    /// Blocks the pictures of `address` in every account; what [`Store::allow_again`] needs to undo
    /// it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn block_everywhere(
        &self,
        address: ClaimedAddress,
    ) -> Result<BlockedSender, StoreError> {
        self.call(move |connection, path| {
            let rows = Db::new(connection, path).all(
                "DELETE FROM picture_senders WHERE address_key(address_key) = ?1 \
                 RETURNING account_id, address_key, name, allowed_at",
                [address.key()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            Ok(BlockedSender(rows))
        })
        .await
    }

    /// Undoes [`Store::block_everywhere`]: the same accounts, name and day. An account that is gone
    /// meanwhile is left out.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn allow_again(&self, blocked: BlockedSender) -> Result<(), StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            for (account, key, name, allowed_at) in blocked.0 {
                db.run(
                    "INSERT OR IGNORE INTO picture_senders (account_id, address_key, name, \
                     allowed_at) SELECT id, ?2, ?3, ?4 FROM accounts WHERE id = ?1",
                    params![account, key, name, allowed_at],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// Removes what need not be kept any more: bodies of mail older than `months` (`None` keeps
    /// all), contents of messages that are gone, and files no row names. For the start, every now
    /// and then, and when the time was changed. An older message that was opened stays for a week,
    /// unless `at_once`: then the user just said that it should go.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`], and [`StoreError::Io`] when the directory of the
    /// files cannot be read.
    pub async fn tidy_bodies(&self, months: Option<u32>, at_once: bool) -> Result<(), StoreError> {
        let contents = Arc::clone(self.contents());
        let now = Timestamp::now().unix_millis();
        if let Some(months) = months {
            let before = now.saturating_sub(i64::from(months).saturating_mul(MONTH));
            let unused_since = if at_once {
                i64::MAX
            } else {
                now.saturating_sub(RECENT_USE)
            };
            while self
                .call({
                    let contents = Arc::clone(&contents);
                    move |connection, path| {
                        drop_old(connection, path, &contents, before, unused_since)
                    }
                })
                .await?
                == TIDY_CHUNK
            {}
        }
        self.drop_loose_contents().await?;
        let listing = Arc::clone(&contents);
        let files = blocking(move || listing.list()).await?;
        for chunk in files.chunks(TIDY_CHUNK) {
            let (chunk, contents) = (chunk.to_vec(), Arc::clone(&contents));
            self.call(move |connection, path| {
                let db = Db::new(connection, path);
                for hash in chunk {
                    if !db.exists("SELECT 1 FROM contents WHERE hash = ?1", [hash.0])? {
                        contents.remove(hash)?;
                    }
                }
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    /// Removes the contents nobody uses any more, with their files.
    pub(crate) async fn drop_loose_contents(&self) -> Result<(), StoreError> {
        loop {
            let contents = Arc::clone(self.contents());
            let done = self
                .call(move |connection, path| {
                    let transaction = begin(connection, path)?;
                    let dropped = sweep(Db::new(&transaction, path))?;
                    transaction
                        .commit()
                        .map_err(|error| StoreError::from_sqlite(path, error))?;
                    remove_files(&contents, &dropped.hashes);
                    Ok(dropped.seen < TIDY_CHUNK)
                })
                .await?;
            if done {
                return Ok(());
            }
        }
    }

    pub(crate) async fn read_content(&self, hash: Hash) -> Result<Option<Vec<u8>>, StoreError> {
        let contents = Arc::clone(self.contents());
        blocking(move || contents.read(hash)).await
    }

    /// Forgets the body of `id` whose file `hash` is broken or gone, unless another took its place.
    async fn forget_body(&self, id: MessageId, hash: Hash) -> Result<(), StoreError> {
        let contents = Arc::clone(self.contents());
        self.call(move |connection, path| {
            changing(connection, path, &contents, &[], |db| {
                db.run(
                    "DELETE FROM message_bodies WHERE message_id = ?1 AND content = ?2",
                    params![id.raw(), hash.0],
                )?;
                Ok(Keeping::Kept)
            })?;
            Ok(())
        })
        .await
    }
}

fn require_account(db: Db<'_>, id: AccountId) -> Result<(), StoreError> {
    if db.exists("SELECT 1 FROM accounts WHERE id = ?1", [id.to_string()])? {
        Ok(())
    } else {
        Err(StoreError::NotFound { id })
    }
}

pub(crate) fn begin<'c>(
    connection: &'c mut Connection,
    path: &Path,
) -> Result<Transaction<'c>, StoreError> {
    connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| StoreError::from_sqlite(path, error))
}

/// Runs `change` in a transaction and drops the contents nobody uses after it.
///
/// `placed` are the contents whose files `change` puts in their places: when nothing is changed after all, a
/// file without a row goes too.
fn changing(
    connection: &mut Connection,
    path: &Path,
    contents: &Contents,
    placed: &[Hash],
    change: impl FnOnce(Db<'_>) -> Result<Keeping, StoreError>,
) -> Result<Keeping, StoreError> {
    let outcome = change_and_sweep(connection, path, contents, change);
    if !matches!(outcome, Ok(Keeping::Kept)) {
        let db = Db::new(connection, path);
        for placed in placed {
            let is_named = db.exists("SELECT 1 FROM contents WHERE hash = ?1", [placed.0]);
            if matches!(is_named, Ok(false)) {
                remove_files(contents, &[*placed]);
            }
        }
    }
    outcome
}

fn change_and_sweep(
    connection: &mut Connection,
    path: &Path,
    contents: &Contents,
    change: impl FnOnce(Db<'_>) -> Result<Keeping, StoreError>,
) -> Result<Keeping, StoreError> {
    let transaction = begin(connection, path)?;
    let db = Db::new(&transaction, path);
    let outcome = change(db)?;
    if outcome != Keeping::Kept {
        return Ok(outcome);
    }
    let removed = sweep_all(db)?;
    transaction
        .commit()
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    remove_files(contents, &removed);
    Ok(outcome)
}

/// What a sweep did.
struct Dropped {
    /// How many it looked at.
    seen: usize,
    /// The contents without a row now, whose files go after the commit.
    hashes: Vec<Hash>,
}

/// Takes at most [`TIDY_CHUNK`] contents noted as loose and drops the rows of those that nobody
/// uses.
fn sweep(db: Db<'_>) -> Result<Dropped, StoreError> {
    let loose: Vec<[u8; 32]> = db.all(
        "SELECT hash FROM loose_contents LIMIT ?1",
        [i64::try_from(TIDY_CHUNK).unwrap_or(i64::MAX)],
        |row| row.get(0),
    )?;
    let mut dropped = Dropped {
        seen: loose.len(),
        hashes: Vec::new(),
    };
    for hash in loose {
        db.run("DELETE FROM loose_contents WHERE hash = ?1", [hash])?;
        let unused = db.run(
            "DELETE FROM contents WHERE hash = ?1 \
             AND NOT EXISTS (SELECT 1 FROM message_bodies WHERE content = ?1) \
             AND NOT EXISTS (SELECT 1 FROM message_sources WHERE content = ?1) \
             AND NOT EXISTS (SELECT 1 FROM message_attachments WHERE content = ?1) \
             AND NOT EXISTS (SELECT 1 FROM event_texts WHERE kept_file = ?1) \
             AND NOT EXISTS (SELECT 1 FROM contact_texts WHERE kept_file = ?1) \
             AND NOT EXISTS (SELECT 1 FROM import_made WHERE kept_file = ?1) \
             AND NOT EXISTS (SELECT 1 FROM change_kept WHERE file = ?1) \
             AND NOT EXISTS (SELECT 1 FROM change_own WHERE file = ?1)",
            [hash],
        )?;
        if unused > 0 {
            dropped.hashes.push(Hash(hash));
        }
    }
    Ok(dropped)
}

pub(crate) fn sweep_all(db: Db<'_>) -> Result<Vec<Hash>, StoreError> {
    let mut hashes = Vec::new();
    loop {
        let dropped = sweep(db)?;
        hashes.extend(dropped.hashes);
        if dropped.seen < TIDY_CHUNK {
            return Ok(hashes);
        }
    }
}

/// Removes the files of contents whose rows are gone. One that cannot be removed is found by the
/// next [`Store::tidy_bodies`].
pub(crate) fn remove_files(contents: &Contents, hashes: &[Hash]) {
    for hash in hashes {
        if let Err(error) = contents.remove(*hash) {
            tracing::warn!(%error, "the file of a body could not be removed");
        }
    }
}

pub(crate) fn total(db: Db<'_>) -> Result<u64, StoreError> {
    let bytes = db.first("SELECT coalesce(sum(size), 0) FROM contents", [], |row| {
        row.get::<_, i64>(0)
    })?;
    Ok(bytes.map_or(0, |bytes| u64::try_from(bytes).unwrap_or(0)))
}

pub(crate) fn add_content(db: Db<'_>, hash: Hash, size: u64) -> Result<(), StoreError> {
    db.run(
        "INSERT OR IGNORE INTO contents (hash, size) VALUES (?1, ?2)",
        params![hash.0, size_column(size)],
    )?;
    Ok(())
}

pub(crate) fn loosen(db: Db<'_>, hash: Hash) -> Result<(), StoreError> {
    db.run(
        "INSERT OR IGNORE INTO loose_contents (hash) VALUES (?1)",
        [hash.0],
    )?;
    Ok(())
}

/// Drops at most [`TIDY_CHUNK`] bodies of mail that came before `before` and that were not used since
/// `unused_since`; how many.
fn drop_old(
    connection: &mut Connection,
    path: &Path,
    contents: &Contents,
    before: i64,
    unused_since: i64,
) -> Result<usize, StoreError> {
    let transaction = begin(connection, path)?;
    let db = Db::new(&transaction, path);
    let dropped = db.run(
        "DELETE FROM message_bodies WHERE message_id IN (
             SELECT b.message_id FROM message_bodies b
             JOIN messages m ON m.id = b.message_id
             WHERE b.used_at < ?1 AND coalesce(m.arrived_at, m.received_at) < ?2
             LIMIT ?3)",
        params![
            unused_since,
            before,
            i64::try_from(TIDY_CHUNK).unwrap_or(i64::MAX)
        ],
    )?;
    let hashes = sweep_all(db)?;
    transaction
        .commit()
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    remove_files(contents, &hashes);
    Ok(dropped)
}

fn to_read(
    connection: &Connection,
    path: &Path,
    id: MessageId,
) -> Result<Option<MessageToRead>, StoreError> {
    let message = messages::summary(connection, path, id)?;
    let Some(message) = message.filter(|message| message.draft_here().is_none()) else {
        return Ok(None);
    };
    let Some(folder) = folders::get(connection, path, message.folder)? else {
        return Ok(None);
    };
    let db = Db::new(connection, path);
    let people = |kind: i64| {
        db.all(
            "SELECT name, address FROM recipients WHERE message_id = ?1 AND kind = ?2 \
             ORDER BY position",
            [id.raw(), kind],
            |row| {
                Ok(Mailbox {
                    name: DisplayName::new(&row.get::<_, String>(0)?),
                    address: ClaimedAddress::new(&row.get::<_, String>(1)?),
                })
            },
        )
    };
    let account = message.account.to_string();
    let from = message.from.as_ref().map(|from| from.address.key());
    let pictures_allowed = match from.filter(|key| !key.is_empty()) {
        Some(key) => db.exists(
            "SELECT 1 FROM picture_senders WHERE account_id = ?1 AND address_key(address_key) = ?2",
            [&account, &key],
        )?,
        None => false,
    };
    Ok(Some(MessageToRead {
        to: people(0)?,
        cc: people(1)?,
        revision: BodyRevision(
            db.first(
                "SELECT body_revision FROM messages WHERE id = ?1",
                [id.raw()],
                |row| row.get(0),
            )?
            .unwrap_or_default(),
        ),
        role: folder.role,
        own: db.all(
            "SELECT DISTINCT address_key(address_key) FROM account_addresses WHERE account_id = ?1",
            [&account],
            |row| row.get(0),
        )?,
        pictures_allowed,
        message,
    }))
}

fn conversation(db: Db<'_>, key: &ConversationKey) -> Result<Vec<ConversationPart>, StoreError> {
    let (own, account) = match key.place {
        ConversationPlace::Folder(folder) => (folder.raw(), None),
        ConversationPlace::Label(label) => match labels::get(db, label)? {
            // No folder has this number.
            Some(label) => (0, Some(label.account.to_string())),
            None => return Ok(Vec::new()),
        },
    };
    // The folders first, then a seek per folder in `messages_by_conversation`.
    let mut found: Vec<(i64, i64, bool, bool, Option<Mailbox>)> = Vec::new();
    let folders: Vec<i64> = db.all(
        "SELECT f.id FROM folders f \
         WHERE f.account_id = coalesce(?2, (SELECT account_id FROM folders WHERE id = ?1)) \
         AND (f.id = ?1 OR f.role NOT IN ('drafts', 'deleted_items', 'junk_email'))",
        params![own, account],
        |row| row.get(0),
    )?;
    for folder in folders {
        found.extend(db.all(
            "SELECT m.received_at, m.id, m.is_read, m.from_name, m.from_address, EXISTS (SELECT 1 \
             FROM message_bodies b WHERE b.message_id = m.id AND b.revision = m.body_revision) \
             FROM messages m WHERE m.folder_id = ?1 AND m.conversation_id = ?2 \
             AND m.server_id NOT LIKE 'my-mail:draft:%'",
            params![folder, key.conversation.as_str()],
            |row| {
                let address: Option<String> = row.get(4)?;
                let name: Option<String> = row.get(3)?;
                let from = address.map(|address| Mailbox {
                    name: DisplayName::new(&name.unwrap_or_default()),
                    address: ClaimedAddress::new(&address),
                });
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(5)?, from))
            },
        )?);
    }
    found.sort_unstable_by_key(|part| std::cmp::Reverse((part.0, part.1)));
    Ok(found
        .into_iter()
        .filter_map(|(received_at, id, read, kept, from)| {
            Some(ConversationPart {
                id: MessageId::from_raw(id)?,
                received_at: Timestamp::from_unix_millis(received_at),
                read,
                kept,
                from,
            })
        })
        .collect())
}

/// Two rows are one message, and `from` is about to go: what was read of it is `to`'s, unless that has its own. Only what is current is of use.
pub(crate) fn hand_over(db: Db<'_>, from: i64, to: i64) -> Result<(), StoreError> {
    let has_own = db.exists(
        "SELECT 1 FROM message_bodies AS b JOIN messages AS m ON m.id = b.message_id \
         WHERE m.id = ?1 AND b.revision = m.body_revision",
        [to],
    )?;
    if has_own {
        return Ok(());
    }
    // An older one goes first, so that its contents are noted as of no use.
    db.run("DELETE FROM message_bodies WHERE message_id = ?1", [to])?;
    let taken = db.run(
        "INSERT INTO message_bodies (message_id, revision, kind, content, reply_to, bcc, web_link, meeting, used_at) \
         SELECT t.id, t.body_revision, b.kind, b.content, b.reply_to, b.bcc, b.web_link, b.meeting, b.used_at \
         FROM message_bodies AS b JOIN messages AS m ON m.id = b.message_id AND b.revision = m.body_revision \
         JOIN messages AS t ON t.id = ?2 WHERE b.message_id = ?1",
        [from, to],
    )?;
    if taken > 0 {
        db.run(
            "INSERT INTO message_attachments (message_id, position, server_id, kind, name, file_name, media_type, size, \
             is_inline, content_id, content) \
             SELECT ?2, position, server_id, kind, name, file_name, media_type, size, is_inline, content_id, content \
             FROM message_attachments WHERE message_id = ?1",
            [from, to],
        )?;
        db.run(
            "INSERT INTO opened_texts (message_id, key_name, text) SELECT ?2, key_name, text FROM opened_texts WHERE message_id = ?1",
            [from, to],
        )?;
    }
    Ok(())
}

/// The body of `id` without its content, whether it is current, and the content's hash.
fn body_row(
    db: Db<'_>,
    id: MessageId,
    now: Timestamp,
) -> Result<Option<(KeptBody, bool, Hash)>, StoreError> {
    let row = db.first(
        "SELECT b.kind, b.content, b.reply_to, b.bcc, b.web_link, b.meeting, \
         b.revision = m.body_revision \
         FROM message_bodies b JOIN messages m ON m.id = b.message_id WHERE b.message_id = ?1",
        [id.raw()],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, [u8; 32]>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, bool>(6)?,
            ))
        },
    )?;
    let Some((kind, hash, reply_to, bcc, web_link, meeting, current)) = row else {
        return Ok(None);
    };
    let rows = db.all(
        "SELECT server_id, kind, name, file_name, media_type, size, is_inline, content_id \
         FROM message_attachments WHERE message_id = ?1 ORDER BY position",
        [id.raw()],
        |row| {
            let record = AttachmentRecord {
                // Read below, where it can be refused.
                server_id: match row.get::<_, String>(0)?.parse() {
                    Ok(id) => id,
                    Err(_) => return Ok(None),
                },
                kind: kind_from(row.get(1)?),
                name: row.get(2)?,
                file_name: SafeFileName::new(&row.get::<_, String>(3)?),
                media_type: row.get(4)?,
                size: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
                is_inline: row.get(6)?,
                content_id: row.get(7)?,
            };
            Ok(Some(record))
        },
    )?;
    let attachments = rows
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| db.invalid("message_attachments", "server_id"))?;
    db.run(
        "UPDATE message_bodies SET used_at = max(used_at, ?2) WHERE message_id = ?1",
        params![id.raw(), now.unix_millis()],
    )?;
    let body = KeptBody {
        kind: if kind == 0 {
            BodyKind::Text
        } else {
            BodyKind::Html
        },
        content: String::new(),
        reply_to: read_people(db, &reply_to, "reply_to")?,
        bcc: read_people(db, &bcc, "bcc")?,
        web_link,
        attachments,
        meeting,
    };
    Ok(Some((body, current, Hash(hash))))
}

fn write_body(
    db: Db<'_>,
    id: MessageId,
    revision: BodyRevision,
    body: &KeptBody,
    hash: Hash,
    now: Timestamp,
) -> Result<(), StoreError> {
    let parts: Vec<(String, [u8; 32])> = db.all(
        "SELECT server_id, content FROM message_attachments WHERE message_id = ?1 AND \
         content IS NOT NULL",
        [id.raw()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    db.run(
        "DELETE FROM message_bodies WHERE message_id = ?1",
        [id.raw()],
    )?;
    db.run(
        "INSERT INTO message_bodies (message_id, revision, kind, content, reply_to, bcc, web_link, \
         meeting, used_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id.raw(),
            revision.0,
            i64::from(body.kind == BodyKind::Html),
            hash.0,
            write_people(&body.reply_to),
            write_people(&body.bcc),
            body.web_link,
            body.meeting,
            now.unix_millis()
        ],
    )?;
    for (position, attachment) in body.attachments.iter().enumerate() {
        let content = parts
            .iter()
            .find(|(known, _)| known == attachment.server_id.as_str())
            .map(|(_, content)| content);
        db.run(
            "INSERT INTO message_attachments (message_id, position, server_id, kind, name, \
             file_name, media_type, size, is_inline, content_id, content) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id.raw(),
                i64::try_from(position).unwrap_or(i64::MAX),
                attachment.server_id.as_str(),
                kind_column(attachment.kind),
                attachment.name,
                attachment.file_name.as_str(),
                attachment.media_type,
                size_column(attachment.size),
                attachment.is_inline,
                attachment.content_id,
                content
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "bodies_tests.rs"]
mod tests;
