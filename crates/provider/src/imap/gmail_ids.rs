//! What the folders and messages of a Gmail account are called by the Gmail API, for an account that had an app password and gets the user's
//! own Google client ([`Store::use_own_client`](my_mail_store::Store::use_own_client)). Gmail tells it over IMAP (`X-GM-EXT-1`), so nothing is
//! compared and nothing is read anew.
//!
//! - **A folder is what the server says it is** (`SPECIAL-USE`), never what it is called: a folder of the user's named "Sent" is a label.
//! - **A message has one number in every folder**, and the API writes the same number in hexadecimal digits.
//! - **What the server gives no word on is said to be [`unsettled`](AtGmail::unsettled)**, never to be gone: a folder that was removed or renamed
//!   elsewhere, and a message of an older numbering. The next round of the sync settles it.

use std::collections::{BTreeMap, HashMap};

use my_mail_imap::{
    FolderRef, GmailIds, ImapError, MailboxName, Role, ServerFolder, Uid, UidSet, UidValidity,
};
use my_mail_model::{CategoryName, Place, ServerId};
use my_mail_store::{FolderAtGmail, IdsAtGmail, OwnClientNeeds};

use super::folders::is_in;
use super::ids::MessageAt;
use super::{ImapMailbox, ids};
use crate::error::ProviderError;

/// What Gmail said of the folders and messages it was asked for.
#[derive(Debug, Default)]
pub struct AtGmail {
    /// What each folder is.
    pub folders: HashMap<ServerId, FolderAtGmail>,
    /// What each message is called; `None` for one that is gone.
    pub messages: HashMap<ServerId, Option<IdsAtGmail>>,
    /// The messages nobody can tell anything of now. The store has them where they are not any more; once the mailbox is up to date and one is among
    /// them still, it is one that only something else remembers, as a draft that answers it.
    pub unsettled: Vec<ServerId>,
    /// The whole name of the label snoozed messages wait in, when there is one.
    pub snoozed: Option<String>,
}

impl ImapMailbox {
    /// Asks Gmail what the folders and messages of `needs` are called by its API. Folders of which it says nothing are left out.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) at a server that is not Gmail.
    pub async fn at_gmail(&self, needs: &OwnClientNeeds) -> Result<AtGmail, ProviderError> {
        let mut found = AtGmail::default();
        let mut connection = self.connection().await?;
        let listed = connection.folders().await?;
        drop(connection);
        // Every mailbox has an inbox. A list without one is not the whole of it.
        if !listed.iter().any(|folder| folder.name.is_inbox()) {
            return Err(ImapError::Incomplete.into());
        }
        let listed_as = |token: &ServerId| {
            let place = ids::read_path(&self.paths.path(token)?)?;
            listed.iter().find(|folder| folder.name == place.name)
        };
        if let Some(token) = &needs.snoozed
            && let Some(folder) = listed_as(token)
            && folder.selectable
        {
            found.snoozed = Some(folder.name.to_text());
        }
        let own = own_level(&listed);
        for token in &needs.folders {
            let Some(folder) = listed_as(token) else {
                continue;
            };
            let at = if needs.snoozed.as_ref() == Some(token) && folder.selectable {
                FolderAtGmail::Place(Place::Snoozed)
            } else {
                what_is(folder, own.as_ref())
            };
            found.folders.insert(token.clone(), at);
        }
        self.messages_at_gmail(&needs.messages, &mut found).await?;
        Ok(found)
    }

    async fn messages_at_gmail(
        &self,
        messages: &[ServerId],
        found: &mut AtGmail,
    ) -> Result<(), ProviderError> {
        // Each folder is opened once for all of its messages.
        let mut by_folder: BTreeMap<(ServerId, UidValidity), Vec<Uid>> = BTreeMap::new();
        for id in messages {
            match MessageAt::read(id) {
                Some(at) => by_folder
                    .entry((at.folder, at.validity))
                    .or_default()
                    .push(at.uid),
                // No message of this server ever had it.
                None => {
                    found.messages.insert(id.clone(), None);
                }
            }
        }
        for ((folder, validity), uids) in by_folder {
            let uids: UidSet = uids.into_iter().collect();
            self.of_one_folder(&folder, validity, uids, found).await?;
        }
        Ok(())
    }

    async fn of_one_folder(
        &self,
        folder: &ServerId,
        validity: UidValidity,
        uids: UidSet,
        found: &mut AtGmail,
    ) -> Result<(), ProviderError> {
        let id = |uid| ids::message_id(folder, validity, uid);
        let place = self.paths.path(folder);
        let place = place.and_then(|path| ids::read_path(&path));
        let Some(place) = place.filter(|place| place.holds_messages) else {
            found.unsettled.extend(uids.iter().map(id));
            return Ok(());
        };
        let mut connection = self.connection_for(&place.name).await?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let mut left = uids;
        while !left.is_empty() {
            let batch = match connection.gmail_ids(at, &left).await {
                Ok(batch) => batch,
                // Removed or numbered anew since the last round.
                Err(ImapError::NotFound(_) | ImapError::Renumbered { .. }) => {
                    found.unsettled.extend(left.iter().map(id));
                    return Ok(());
                }
                Err(error) => return Err(error.into()),
            };
            for ids in &batch.found {
                found.messages.insert(id(ids.uid), of_api(ids));
            }
            for uid in batch.gone.iter() {
                found.messages.insert(id(uid), None);
            }
            found.unsettled.extend(batch.unreadable.iter().map(id));
            if batch.left.len() >= left.len() || batch.busy.is_some() {
                return Err(match batch.busy {
                    Some(reply) => ImapError::Unavailable(reply),
                    None => ImapError::Incomplete,
                }
                .into());
            }
            left = batch.left;
        }
        Ok(())
    }
}

/// The ids as the API writes them.
fn of_api(ids: &GmailIds) -> Option<IdsAtGmail> {
    Some(IdsAtGmail {
        message: format!("{:x}", ids.message).parse().ok()?,
        conversation: ids
            .thread
            .and_then(|thread| format!("{thread:x}").parse().ok()),
    })
}

/// The level Gmail keeps its own folders in: `[Gmail]`, or `[Google Mail]` in some countries.
pub(super) fn own_level(folders: &[ServerFolder]) -> Option<MailboxName> {
    let mut own = folders
        .iter()
        .filter(|folder| folder.role.is_some_and(|role| role != Role::Inbox));
    own.find_map(|folder| folder.name.split_leaf(folder.delimiter).0)
}

pub(super) fn what_is(folder: &ServerFolder, own: Option<&MailboxName>) -> FolderAtGmail {
    if !folder.selectable {
        return FolderAtGmail::Nothing;
    }
    match folder.role {
        Some(Role::Inbox) => return FolderAtGmail::Place(Place::Inbox),
        Some(Role::Drafts) => return FolderAtGmail::Place(Place::Drafts),
        Some(Role::Sent) => return FolderAtGmail::Place(Place::Sent),
        Some(Role::Trash) => return FolderAtGmail::Place(Place::Bin),
        Some(Role::Junk) => return FolderAtGmail::Place(Place::Spam),
        Some(Role::All) => return FolderAtGmail::AllMail,
        // The star and Gmail's own judgement are marks.
        Some(Role::Flagged | Role::Important) => return FolderAtGmail::Nothing,
        _ => {}
    }
    if own.is_some_and(|own| is_in(&folder.name, own, folder.delimiter)) {
        // One the server says nothing of, as "Chats".
        return FolderAtGmail::Nothing;
    }
    CategoryName::new(&folder.name.to_text()).map_or(FolderAtGmail::Nothing, FolderAtGmail::Label)
}
