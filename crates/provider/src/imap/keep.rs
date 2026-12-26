//! Messages my-mail wrote itself and puts into a folder: drafts, and the copy of a sent mail.
//!
//! - **Never twice.** An upload whose answer was lost may be there. So a message is looked for before it is uploaded, by the
//!   `Message-ID` my-mail made for it, which has a part nobody can guess, and by its size. Every version of a draft has its own
//!   `Message-ID`: it names these bytes and no others.
//! - **What cannot be told is said** ([`Kept::Unsure`]): several are there, or one of the name with another size, which can be
//!   the server's own copy or a stranger's. Then nothing is uploaded and nothing is removed.
//! - **What was just found or written is never removed.** The old one goes only after a look that shows the new one, and only
//!   when it is another message: a draft saved again as it was is found, and is both.
//! - **A copy is known by what the server shows**, not by what it was given ([`OwnCopy::size`]): some add lines of their own.
//! - **Another number is no other message** when the folder was numbered anew in between ([`MessageAt`]): then nothing is removed.
//! - **At Gmail, where labels are followed**, a message is put into the folder of its label and named by the one that holds it
//!   ([`super::labelled`]). An old draft goes by the bin, as Gmail only takes the label off where a message is expunged in a folder of one.
//! - **An old draft goes only when it is ours.** One that somebody changed elsewhere, or that is not where it was, stays, and
//!   there are two drafts. The new one is safe before the old one is touched.

use my_mail_imap::{
    Connection, Flag, FolderRef, ImapError, MailboxName, MessageRecord, NewMessage, NewPlace,
    OldMessage, Uid, UidSet, UidValidity,
};
use my_mail_model::{InternetId, ServerId, Timestamp};
use tokio::io::AsyncRead;

use super::act::{named, read};
use super::ids::{Mark, MessageAt, message_id};
use super::labelled::Labelled;
use super::{ImapMailbox, Place, map, validity_of};
use crate::error::{ErrorKind, ProviderError};

/// How many of the newest messages are looked at one by one for an earlier upload: a server's search can be behind.
const NEWEST: u32 = 200;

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
    /// Its size in bytes, as the server says it. It can be another than that of what was uploaded.
    pub size: u64,
}

/// What became of a message that was to be put into a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// It is there, from now or from an earlier attempt. This is what is stored, to know it again.
    There(OwnCopy),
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
    /// It is the very version that was saved, which was there already. Nothing was removed, and nothing is to be.
    Same,
    /// It is gone, or marked as deleted where a server can do no more.
    Removed,
    /// It was not there any more.
    Gone,
    /// The server numbered the folder anew and does not show it. Its search can be behind, so that is not [`OldDraft::Gone`] for a while:
    /// ask again later. Nothing was removed.
    Unseen,
    /// It is another message by now, or nobody can say which it is. It was left alone.
    NotOurs,
    /// It is still there, because the server would not remove it. It can be tried again with [`ImapMailbox::remove_old`],
    /// and not with [`ImapMailbox::remove_draft`], which asks for nothing that stays.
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

/// What a look for a message of our own showed ([`ImapMailbox::find_own`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnLook {
    /// It is there, once.
    There(OwnCopy),
    /// It was not found. That proves nothing for a while: what arrived a moment ago can be hidden.
    Nothing,
    /// Several are there, or one of the name with another size, or the server could not describe one. Nothing follows from it.
    Unsure,
}

/// Whether a copy of ours is where it was ([`ImapMailbox::is_there`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StillThere {
    /// It is, unchanged. The copy to store from now on: its number is another when the server numbered the folder anew.
    There(OwnCopy),
    /// It is not: sent, changed, moved or deleted elsewhere. Which of them, nobody can say.
    Gone,
    /// The server says something that does not fit, or numbered the folder anew and does not show it.
    CannotTell,
}

/// What was found of a message of our own.
enum Own {
    /// With its size, as the server says it.
    One(UidValidity, Uid, u64),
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
    since: Option<Mark>,
) -> Result<Own, ImapError> {
    let (validity, records, others) = named(connection, &place.name, internet_id, since).await?;
    Ok(match records.as_slice() {
        [] if !others => Own::None,
        [one] if !others && is_own(one, internet_id, size) => Own::One(validity, one.uid, size),
        _ => Own::Unsure,
    })
}

/// The same right after a draft was uploaded, among what came since: its name was in the folder a moment ago in no message, and
/// nobody else knows it. So the name is enough, and the size is the server's.
async fn find_new(
    connection: &mut Connection,
    place: &Place,
    internet_id: &InternetId,
    size: u64,
    since: Mark,
) -> Result<Own, ImapError> {
    let (validity, records, others) =
        named(connection, &place.name, internet_id, Some(since)).await?;
    Ok(match records.as_slice() {
        [one] if !others && is_named(one, internet_id) => {
            Own::One(validity, one.uid, one.size.unwrap_or(size))
        }
        [] if !others => Own::None,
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
    size: u64,
) -> Result<Own, ImapError> {
    let NewPlace { validity, uid } = said;
    let at = FolderRef {
        name: folder,
        validity,
    };
    let (records, _) = read(connection, at, &UidSet::from(uid)).await?;
    Ok(match records.first() {
        Some(record) if is_named(record, internet_id) => {
            Own::One(validity, uid, record.size.unwrap_or(size))
        }
        _ => Own::None,
    })
}

/// An old draft of ours that can go.
struct Ready {
    place: Place,
    at: MessageAt,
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

    /// The same copy, named by the folder that holds it. One that is not to be seen there yet is found by the next try.
    async fn kept_held(
        &self,
        connection: &mut Connection,
        kept: Kept,
    ) -> Result<Kept, ProviderError> {
        let Kept::There(copy) = kept else {
            return Ok(kept);
        };
        // It is there, whatever went wrong with asking for its name.
        let held = match self.held(connection, copy.server_id).await {
            Ok(held) => held,
            Err(error) => {
                tracing::debug!(%error, "what a message of ours is called is not known");
                None
            }
        };
        Ok(held.map_or(Kept::Unseen, |server_id| {
            Kept::There(OwnCopy { server_id, ..copy })
        }))
    }

    /// Whether this is where a draft lies that was saved in `folder`.
    fn holds_drafts_of(labelled: Option<&Labelled>, folder: &ServerId, at: &MessageAt) -> bool {
        match labelled {
            Some(labelled) => labelled
                .holder(&at.folder)
                .is_some_and(|holder| holder.place.is_none()),
            None => at.folder == *folder,
        }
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
        let labelled = self.labelled(&mut connection).await?;
        let labelled = labelled.as_deref();
        let (mut said, ready) = match old {
            None => (OldDraft::None, None),
            Some(old) => self.ready(&mut connection, old).await?,
        };
        let flags = [Flag::Draft, Flag::Seen];
        let internet_id = message.internet_id;
        if let (Some(old), Some(ready)) = (old, &ready)
            && old.internet_id == *internet_id
            && Self::holds_drafts_of(labelled, folder, &ready.at)
        {
            // This version was just seen there: it is the old one and the new one, whatever number it has by now.
            let at = &ready.at;
            let copy = own_copy(&at.folder, at.validity, at.uid, internet_id, old.size);
            return Ok(KeptDraft {
                new: Kept::There(copy),
                old: OldDraft::Same,
            });
        }
        let together = ready
            .as_ref()
            .filter(|ready| ready.at.folder == *folder)
            .map(|ready| (ready.at.validity, ready.at.uid));
        let (new, replaced) = self
            .put(&mut connection, folder, &place, message, &flags, together)
            .await?;
        if new == Kept::Unsure {
            let old = match said {
                OldDraft::Gone | OldDraft::None | OldDraft::Unseen => said,
                _ => OldDraft::NotOurs,
            };
            return Ok(KeptDraft { new, old });
        }
        let Some(ready) = ready else {
            return Ok(KeptDraft { new, old: said });
        };
        said = match (replaced, &new) {
            (Some(OldMessage::Removed), _) => OldDraft::Removed,
            (Some(OldMessage::Gone), _) => OldDraft::Gone,
            // Not in one step: the size was another than was given, or the server would not. Here the new one is known by its name.
            (None | Some(OldMessage::Left), Kept::There(copy)) => {
                let new_one = MessageAt::read(&copy.server_id);
                match new_one.map(|at| (at.is(&ready.at), at)) {
                    Some((Some(true), _)) => OldDraft::Same,
                    Some((Some(false), at)) => {
                        let said = NewPlace {
                            validity: at.validity,
                            uid: at.uid,
                        };
                        let name = self.place(&at.folder)?.name;
                        let look =
                            own_at(&mut connection, &name, said, internet_id, copy.size).await;
                        if !matches!(look, Ok(Own::One(..))) {
                            // It went meanwhile, or nobody can say: the old one is all there is.
                            return Ok(KeptDraft {
                                new: Kept::Unseen,
                                old: OldDraft::Left,
                            });
                        }
                        self.take_away(&mut connection, labelled, &ready).await
                    }
                    // The folder was numbered anew in between: nobody can say by the numbers that they are two.
                    Some((None, _)) | None => OldDraft::Left,
                }
            }
            // The old one is all there is.
            _ => OldDraft::Left,
        };
        Ok(KeptDraft { new, old: said })
    }

    /// Removes the version before `new`, which is still there ([`OldDraft::Left`]), or one that turned out to be there twice.
    ///
    /// Both are seen first, in one numbering of their folder and under two numbers. Otherwise nothing is removed, as it may be the
    /// only one: [`OldDraft::Same`] when they are one message, [`OldDraft::Left`] when nobody can say or `new` is not to be seen, and
    /// [`OldDraft::Unseen`] when the old one isn't.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] from before it was tried.
    pub async fn remove_old(
        &self,
        old: &OwnCopy,
        new: &OwnCopy,
    ) -> Result<OldDraft, ProviderError> {
        let mut connection = self.connection().await?;
        let (said, ready) = self.ready(&mut connection, old).await?;
        let Some(ready) = ready else {
            return Ok(said);
        };
        let (_, stays) = self.ready(&mut connection, new).await?;
        let labelled = self.labelled(&mut connection).await?;
        Ok(match stays.and_then(|stays| stays.at.is(&ready.at)) {
            Some(true) => OldDraft::Same,
            Some(false) => {
                self.take_away(&mut connection, labelled.as_deref(), &ready)
                    .await
            }
            None => OldDraft::Left,
        })
    }

    /// Removes a draft that nobody wants any more, as it was thrown away or sent, if it is still ours. **Nothing has to stay**: the only
    /// copy goes too. For a version another one took the place of there is [`ImapMailbox::remove_old`].
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] from before it was tried.
    pub async fn remove_draft(&self, draft: &OwnCopy) -> Result<OldDraft, ProviderError> {
        let mut connection = self.connection().await?;
        let (said, ready) = self.ready(&mut connection, draft).await?;
        let Some(ready) = ready else {
            return Ok(said);
        };
        let labelled = self.labelled(&mut connection).await?;
        Ok(self
            .take_away(&mut connection, labelled.as_deref(), &ready)
            .await)
    }

    /// Looks for a message of our own whose upload got no answer, or was not to be seen, and uploads nothing. `size` is that of what was
    /// uploaded: at a server that changes it, one whose answer was lost stays [`OwnLook::Unsure`].
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; then nothing is known.
    pub async fn find_own(
        &self,
        folder: &ServerId,
        internet_id: &InternetId,
        size: u64,
    ) -> Result<OwnLook, ProviderError> {
        let place = self.place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let since = newest(&mut connection, &place).await?;
        let found = find_own(&mut connection, &place, internet_id, size, since).await?;
        Ok(match found {
            Own::One(validity, uid, size) => {
                let copy = own_copy(folder, validity, uid, internet_id, size);
                match self.held(&mut connection, copy.server_id).await? {
                    Some(server_id) => OwnLook::There(OwnCopy { server_id, ..copy }),
                    // It is there, and nobody can say yet what it is called.
                    None => OwnLook::Unsure,
                }
            }
            Own::None => OwnLook::Nothing,
            Own::Unsure => OwnLook::Unsure,
        })
    }

    /// Whether a draft is still the one we put there: one short question, which changes nothing.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; then nothing is known.
    pub async fn is_there(&self, copy: &OwnCopy) -> Result<StillThere, ProviderError> {
        if MessageAt::read(&copy.server_id).is_none() {
            return Ok(StillThere::CannotTell);
        }
        let mut connection = self.connection().await?;
        let (said, ready) = self.ready(&mut connection, copy).await?;
        Ok(match (ready, said) {
            (Some(ready), _) => StillThere::There(OwnCopy {
                server_id: ready.at.id(),
                ..copy.clone()
            }),
            (None, OldDraft::Gone) => StillThere::Gone,
            _ => StillThere::CannotTell,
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
                    Own::One(at.validity, at.uid, draft.size)
                }
                None if unreadable.is_empty() => Own::None,
                _ => Own::Unsure,
            },
            // The same draft under another number.
            Err(ImapError::Renumbered { .. }) => {
                let since = newest(connection, &place).await?;
                let (name, size) = (&draft.internet_id, draft.size);
                match find_own(connection, &place, name, size, since).await? {
                    // Not found by its name is not gone: the search can be behind.
                    Own::None => return Ok((OldDraft::Unseen, None)),
                    found => found,
                }
            }
            Err(ImapError::NotFound(_)) => Own::None,
            Err(error) => return Err(error.into()),
        };
        Ok(match found {
            Own::None => (OldDraft::Gone, None),
            Own::Unsure => (OldDraft::NotOurs, None),
            Own::One(validity, uid, _) => {
                let at = MessageAt {
                    folder: at.folder,
                    validity,
                    uid,
                };
                // One from before the labels were followed is named by the folder of a label.
                let held = self.held(connection, at.id()).await?;
                let Some(at) = held.as_ref().and_then(MessageAt::read) else {
                    return Ok((OldDraft::Unseen, None));
                };
                let place = self.place(&at.folder)?;
                let ready = Ready { place, at };
                (OldDraft::Left, Some(ready))
            }
        })
    }

    /// Removes a draft that was just seen to be ours. The message that takes its place is safe, so no failure is one of the whole.
    async fn take_away(
        &self,
        connection: &mut Connection,
        labelled: Option<&Labelled>,
        ready: &Ready,
    ) -> OldDraft {
        match labelled {
            Some(labelled) => {
                self.bin_draft(connection, labelled, &ready.place.name, &ready.at)
                    .await
            }
            None => take_away(connection, ready).await,
        }
    }

    /// Puts a message into a folder unless it is there, in place of `old` if one is given. The second answer says what became
    /// of that one; `None` when it was not touched.
    async fn put(
        &self,
        connection: &mut Connection,
        folder: &ServerId,
        place: &Place,
        message: OwnMessage<'_>,
        flags: &[Flag],
        old: Option<(UidValidity, Uid)>,
    ) -> Result<(Kept, Option<OldMessage>), ProviderError> {
        let put = self.put_into(connection, folder, place, message, flags, old);
        let (kept, replaced) = put.await?;
        Ok((self.kept_held(connection, kept).await?, replaced))
    }

    async fn put_into(
        &self,
        connection: &mut Connection,
        folder: &ServerId,
        place: &Place,
        message: OwnMessage<'_>,
        flags: &[Flag],
        old: Option<(UidValidity, Uid)>,
    ) -> Result<(Kept, Option<OldMessage>), ProviderError> {
        let validity = validity_of(connection, &place.name).await?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let (name, size) = (message.internet_id, message.size);
        let since = if message.was_tried {
            newest(connection, place).await?
        } else {
            None
        };
        match find_own(connection, place, name, size, since).await? {
            Own::One(validity, uid, size) => {
                let copy = own_copy(folder, validity, uid, name, size);
                return Ok((Kept::There(copy), None));
            }
            Own::Unsure => return Ok((Kept::Unsure, None)),
            Own::None => {}
        }
        let open = connection.open(&place.name).await?;
        let next = open.uid_next.map(|next| Mark::new(open.validity, next));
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
                (replaced.place, Some(replaced.old))
            }
            None => (connection.append(&place.name, new).await?, None),
        };
        let seen = match new_place {
            Some(said) => own_at(connection, &place.name, said, name, size).await,
            // In Sent the server's own copy can come at the same moment, with the same name.
            None => match next.filter(|_| flags.contains(&Flag::Draft)) {
                Some(since) => find_new(connection, place, name, size, since).await,
                None => find_own(connection, place, name, size, next).await,
            },
        };
        let kept = match seen {
            Ok(Own::One(validity, uid, size)) => {
                Kept::There(own_copy(folder, validity, uid, name, size))
            }
            Ok(Own::None | Own::Unsure) => Kept::Unseen,
            Err(error) => {
                tracing::debug!(%error, "where a message was put is not known");
                Kept::Unseen
            }
        };
        Ok((kept, replaced))
    }
}

fn own_copy(
    folder: &ServerId,
    validity: UidValidity,
    uid: Uid,
    internet_id: &InternetId,
    size: u64,
) -> OwnCopy {
    OwnCopy {
        server_id: message_id(folder, validity, uid),
        internet_id: internet_id.clone(),
        size,
    }
}

/// From where on every message of a folder is looked at one by one: the server's search can be behind.
async fn newest(connection: &mut Connection, place: &Place) -> Result<Option<Mark>, ImapError> {
    let validity = validity_of(connection, &place.name).await?;
    newest_in(connection, &place.name, validity).await
}

/// The same in a numbering that is known.
pub(super) async fn newest_in(
    connection: &mut Connection,
    folder: &MailboxName,
    validity: UidValidity,
) -> Result<Option<Mark>, ImapError> {
    let at = FolderRef {
        name: folder,
        validity,
    };
    let newest = connection.newest_uids(at, NEWEST).await?;
    Ok(newest
        .iter()
        .min()
        .map(|first| Mark::looked_from(validity, first)))
}

/// The same in the folder it lies in, at a server with folders.
async fn take_away(connection: &mut Connection, ready: &Ready) -> OldDraft {
    let folder = FolderRef {
        name: &ready.place.name,
        validity: ready.at.validity,
    };
    let one = UidSet::from(ready.at.uid);
    match connection.finish_move(folder, &one).await {
        Ok(acted) if acted.done.contains(ready.at.uid) => OldDraft::Removed,
        Ok(acted) if acted.gone.contains(ready.at.uid) => OldDraft::Gone,
        Ok(_) => OldDraft::Left,
        Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => OldDraft::Gone,
        Err(error) => {
            tracing::debug!(%error, "an old draft is still there");
            OldDraft::Left
        }
    }
}
