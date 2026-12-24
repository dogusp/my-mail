//! Messages my-mail wrote itself and puts into a folder: drafts, and the copy of a sent mail.
//!
//! - **Never twice.** An upload whose answer was lost may be there. So a message is looked for before it is uploaded, by the
//!   `Message-ID` my-mail made for it, which has a part nobody can guess, and by its size. Every version of a draft has its own
//!   `Message-ID`: it names these bytes and no others.
//! - **What cannot be told is said** ([`Kept::Unsure`]): several are there, or one of the name with another size, which can be
//!   the server's own copy or a stranger's. Then nothing is uploaded and nothing is removed.
//! - **What was just found or written is never removed.** The old one goes only after a look that shows the new one, and only
//!   when it is another message: a draft saved again as it was is found, and is both.
//! - **An old draft goes only when it is ours.** One that somebody changed elsewhere, or that is not where it was, stays, and
//!   there are two drafts. The new one is safe before the old one is touched.

use my_mail_imap::{
    Connection, Flag, FolderRef, ImapError, MailboxName, MessageRecord, NewMessage, NewPlace, Uid,
    UidSet, UidValidity,
};
use my_mail_model::{InternetId, ServerId, Timestamp};
use tokio::io::AsyncRead;

use super::act::{named, read};
use super::ids::{MessageAt, message_id};
use super::{ImapMailbox, Place, map, validity_of};
use crate::error::{ErrorKind, ProviderError};

/// How many of the newest messages are looked at one by one for an earlier upload: a server's search can be behind.
pub(super) const NEWEST: u32 = 200;

/// A message my-mail wrote.
pub struct OwnMessage<'a> {
    /// The `Message-ID` in it, made by my-mail for exactly these bytes.
    pub internet_id: &'a InternetId,
    /// The message as it travels, with CRLF at the end of its lines.
    pub source: &'a mut (dyn AsyncRead + Send + Unpin),
    /// Its exact size in bytes.
    pub size: u64,
    /// The date it gets in the folder; `None` for now.
    pub date: Option<Timestamp>,
    /// An earlier attempt with these bytes may have arrived: they are looked for more thoroughly.
    pub was_tried: bool,
}

/// A message my-mail put into a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnCopy {
    /// Where it was put.
    pub server_id: ServerId,
    /// Its `Message-ID`.
    pub internet_id: InternetId,
    /// Its size in bytes.
    pub size: u64,
}

/// What became of a message that was to be put into a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// It is there, from now or from an earlier attempt.
    There(ServerId),
    /// The server said that it took it, and it is not to be seen. Nobody knows whether it is there: try it again later with
    /// [`OwnMessage::was_tried`], and remove nothing because of it.
    Unseen,
    /// Nobody can say whether it was there before. Nothing was uploaded.
    Unsure,
}

/// What became of the draft before this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldDraft {
    /// There was none.
    None,
    /// It is the very message that was saved, which was there already. Nothing was removed.
    Same,
    /// It is gone, or marked as deleted where a server can do no more.
    Removed,
    /// It was not there any more.
    Gone,
    /// It is another message by now, or nobody can say which it is. It was left alone.
    NotOurs,
    /// It is still there, because the server would not remove it. It can be tried again ([`ImapMailbox::remove_draft`]).
    Left,
}

/// What became of a draft that was saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptDraft {
    /// The new one.
    pub new: Kept,
    /// The one before. It is left alone unless the new one is [`Kept::There`].
    pub old: OldDraft,
}

/// What was found of a message of our own.
enum Own {
    One(UidValidity, Uid),
    None,
    /// Several, or one of the name that is another.
    Unsure,
}

fn is_named(record: &MessageRecord, internet_id: &InternetId) -> bool {
    let nowhere = ServerId::provisional(0);
    UidValidity::new(1).is_some_and(|validity| {
        map::placed(&nowhere, validity, record, None)
            .internet_id
            .as_ref()
            == Some(internet_id)
    })
}

fn is_own(record: &MessageRecord, internet_id: &InternetId, size: u64) -> bool {
    is_named(record, internet_id) && record.size == Some(size)
}

async fn find_own(
    connection: &mut Connection,
    place: &Place,
    internet_id: &InternetId,
    size: u64,
    since: Option<Uid>,
) -> Result<Own, ImapError> {
    let (validity, records, others) = named(connection, &place.name, internet_id, since).await?;
    Ok(match records.as_slice() {
        [] if !others => Own::None,
        [one] if !others && is_own(one, internet_id, size) => Own::One(validity, one.uid),
        _ => Own::Unsure,
    })
}

/// Looks where the server says it put a message of our own. The name is enough there: nobody else knows it yet, and some servers
/// add lines of their own.
async fn own_at(
    connection: &mut Connection,
    folder: &MailboxName,
    said: NewPlace,
    internet_id: &InternetId,
) -> Result<Own, ImapError> {
    let NewPlace { validity, uid } = said;
    let at = FolderRef {
        name: folder,
        validity,
    };
    let (records, _) = read(connection, at, &UidSet::from(uid)).await?;
    Ok(match records.first() {
        Some(record) if is_named(record, internet_id) => Own::One(validity, uid),
        _ => Own::None,
    })
}

/// An old draft of ours that can go.
struct Ready {
    place: Place,
    folder: ServerId,
    validity: UidValidity,
    uid: Uid,
}

impl Ready {
    /// Whether it is this very message.
    fn is_at(&self, at: &MessageAt) -> bool {
        self.folder == at.folder && self.validity == at.validity && self.uid == at.uid
    }
}

impl ImapMailbox {
    /// Puts the copy of a sent mail into this folder, read, unless it is there.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::OutcomeUnknown`] when nobody knows whether it arrived: call it again with
    /// [`OwnMessage::was_tried`].
    pub async fn file_sent(
        &self,
        folder: &ServerId,
        message: OwnMessage<'_>,
    ) -> Result<Kept, ProviderError> {
        let place = self.place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        self.put(
            &mut connection,
            folder,
            &place,
            message,
            &[Flag::Seen],
            None,
        )
        .await
        .map(|(kept, _)| kept)
    }

    /// Saves a draft in this folder, and removes the version before it if that is still ours.
    ///
    /// # Errors
    ///
    /// As [`ImapMailbox::file_sent`]. The old one is then still there, unless the outcome is unknown.
    pub async fn save_draft(
        &self,
        folder: &ServerId,
        old: Option<&OwnCopy>,
        message: OwnMessage<'_>,
    ) -> Result<KeptDraft, ProviderError> {
        let place = self.place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let (mut said, ready) = match old {
            None => (OldDraft::None, None),
            Some(old) => self.ready(&mut connection, old).await?,
        };
        let flags = [Flag::Draft, Flag::Seen];
        let internet_id = message.internet_id;
        let together = ready
            .as_ref()
            .filter(|ready| ready.folder == *folder)
            .map(|ready| (ready.validity, ready.uid));
        let (new, replaced) = self
            .put(&mut connection, folder, &place, message, &flags, together)
            .await?;
        if new == Kept::Unsure {
            let old = if said == OldDraft::Gone || said == OldDraft::None {
                said
            } else {
                OldDraft::NotOurs
            };
            return Ok(KeptDraft { new, old });
        }
        let Some(ready) = ready else {
            return Ok(KeptDraft { new, old: said });
        };
        said = match (replaced, &new) {
            (Some(true), _) => OldDraft::Removed,
            (None, Kept::There(id)) => {
                let new_one = MessageAt::read(id).filter(|at| at.folder == *folder);
                match new_one {
                    Some(at) if ready.is_at(&at) => OldDraft::Same,
                    Some(at) => {
                        let said = NewPlace {
                            validity: at.validity,
                            uid: at.uid,
                        };
                        let look = own_at(&mut connection, &place.name, said, internet_id).await;
                        if !matches!(look, Ok(Own::One(..))) {
                            // It went meanwhile, or nobody can say: the old one is all there is.
                            return Ok(KeptDraft {
                                new: Kept::Unseen,
                                old: OldDraft::Left,
                            });
                        }
                        take_away(&mut connection, &ready).await
                    }
                    None => OldDraft::Left,
                }
            }
            // The old one is all there is.
            _ => OldDraft::Left,
        };
        Ok(KeptDraft { new, old: said })
    }

    /// Removes a draft, if it is still ours.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] from before it was tried.
    pub async fn remove_draft(&self, draft: &OwnCopy) -> Result<OldDraft, ProviderError> {
        let mut connection = self.connection().await?;
        let (said, ready) = self.ready(&mut connection, draft).await?;
        Ok(match ready {
            Some(ready) => take_away(&mut connection, &ready).await,
            None => said,
        })
    }

    /// Where a draft of ours is, or why it stays alone.
    async fn ready(
        &self,
        connection: &mut Connection,
        draft: &OwnCopy,
    ) -> Result<(OldDraft, Option<Ready>), ProviderError> {
        let Some(at) = MessageAt::read(&draft.server_id) else {
            return Ok((OldDraft::Gone, None));
        };
        let place = self.place(&at.folder)?;
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let found = match read(connection, folder, &UidSet::from(at.uid)).await {
            Ok((records, unreadable)) => match records.first() {
                Some(record) if record.flags.deleted => Own::None,
                Some(record) if is_own(record, &draft.internet_id, draft.size) => {
                    Own::One(at.validity, at.uid)
                }
                None if unreadable.is_empty() => Own::None,
                _ => Own::Unsure,
            },
            // The same draft under another number.
            Err(ImapError::Renumbered { .. }) => {
                find_own(connection, &place, &draft.internet_id, draft.size, None).await?
            }
            Err(ImapError::NotFound(_)) => Own::None,
            Err(error) => return Err(error.into()),
        };
        Ok(match found {
            Own::None => (OldDraft::Gone, None),
            Own::Unsure => (OldDraft::NotOurs, None),
            Own::One(validity, uid) => {
                let ready = Ready {
                    place,
                    folder: at.folder,
                    validity,
                    uid,
                };
                (OldDraft::Left, Some(ready))
            }
        })
    }

    /// Puts a message into a folder unless it is there, in place of `old` if one is given. The second answer says whether that
    /// one is gone; `None` when it was not touched.
    async fn put(
        &self,
        connection: &mut Connection,
        folder: &ServerId,
        place: &Place,
        message: OwnMessage<'_>,
        flags: &[Flag],
        old: Option<(UidValidity, Uid)>,
    ) -> Result<(Kept, Option<bool>), ProviderError> {
        let validity = validity_of(connection, &place.name).await?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let (name, size) = (message.internet_id, message.size);
        let since = if message.was_tried {
            let newest = connection.newest_uids(at, NEWEST).await?;
            newest.iter().min()
        } else {
            None
        };
        match find_own(connection, place, name, size, since).await? {
            Own::One(validity, uid) => {
                return Ok((Kept::There(message_id(folder, validity, uid)), None));
            }
            Own::Unsure => return Ok((Kept::Unsure, None)),
            Own::None => {}
        }
        let next = connection.open(&place.name).await?.uid_next;
        let new = NewMessage {
            source: message.source,
            size,
            flags,
            date: message.date,
        };
        let (new_place, replaced) = match old.filter(|(own, _)| *own == validity) {
            Some((_, uid)) => {
                let replaced = connection.replace_message(at, uid, new).await?;
                if let Some(error) = &replaced.error {
                    tracing::debug!(%error, "an old draft is still there");
                }
                (replaced.place, Some(replaced.old_removed))
            }
            None => (connection.append(&place.name, new).await?, None),
        };
        let seen = match new_place {
            Some(said) => own_at(connection, &place.name, said, name).await,
            None => find_own(connection, place, name, size, next).await,
        };
        let kept = match seen {
            Ok(Own::One(validity, uid)) => Kept::There(message_id(folder, validity, uid)),
            Ok(Own::None | Own::Unsure) => Kept::Unseen,
            Err(error) => {
                tracing::debug!(%error, "where a message was put is not known");
                Kept::Unseen
            }
        };
        Ok((kept, replaced))
    }
}

/// Removes a draft that was just seen to be ours. The message that takes its place is safe, so no failure is one of the whole.
async fn take_away(connection: &mut Connection, ready: &Ready) -> OldDraft {
    let folder = FolderRef {
        name: &ready.place.name,
        validity: ready.validity,
    };
    let one = UidSet::from(ready.uid);
    match connection.finish_move(folder, &one).await {
        Ok(acted) if acted.done.contains(ready.uid) => OldDraft::Removed,
        Ok(acted) if acted.gone.contains(ready.uid) => OldDraft::Gone,
        Ok(_) => OldDraft::Left,
        Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => OldDraft::Gone,
        Err(error) => {
            tracing::debug!(%error, "an old draft is still there");
            OldDraft::Left
        }
    }
}
