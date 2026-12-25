//! What Gmail says over IMAP about old mail, and only Gmail: whether a message is new, and what the user did with it.
//!
//! **A message there is one, with a number of its own in every label** (`X-GM-MSGID`, the same id as in its API,
//! <https://developers.google.com/workspace/gmail/imap/imap-extensions>). Google does not say what an `APPEND` of a message that is there
//! already does. Were there one message for both, `APPENDUID` would be a new number of the user's own. So a message is new only when it is
//! in All Mail under a number that was not given out before, and nothing left the bin or spam meanwhile, which All Mail does not have.
//! Where the user hides one of these folders from IMAP, nobody can say, and that is no.

use std::collections::HashSet;
use std::time::Duration;

use my_mail_imap::{
    Condition, Connection, FolderRef, ImapError, MailboxName, MessageRecord, NewPlace, Query, Role,
    Term, Uid, UidSet, UidValidity,
};
use my_mail_model::{CategoryName, Day, ServerId};

use super::putting::records;
use super::{ImapMailbox, validity_of};
use crate::error::ProviderError;
use crate::putting::{OldMessage, answers_from};

/// How often All Mail is asked for a message that was just put in, and how long is waited in between.
const TRIES: u32 = 2;
const WAIT: Duration = Duration::from_secs(1);
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// Gmail's own folders, as far as the user shows them to IMAP. They have other names in every language.
#[derive(Clone)]
pub(super) struct Folders {
    all: Option<MailboxName>,
    /// What All Mail does not have.
    bin: Option<MailboxName>,
    junk: Option<MailboxName>,
    sent: Option<MailboxName>,
}

/// A folder's numbering, the next number it gives, and how many messages it has.
type Standing = (UidValidity, Uid, u32);

/// How the account was before a message was put in.
pub(super) struct Before {
    all: (MailboxName, Standing),
    aside: [(MailboxName, Standing); 2],
}

async fn standing(
    connection: &mut Connection,
    folder: &MailboxName,
) -> Result<Option<Standing>, ImapError> {
    let status = connection.folder_status(folder).await?;
    let numbers = status.uid_validity.zip(status.uid_next);
    Ok(numbers
        .zip(status.messages)
        .map(|((validity, next), count)| (validity, next, count)))
}

impl Before {
    /// Whether the message that was put in is one that was not in the account before. That nobody can say is no.
    pub(super) async fn is_new(
        &self,
        connection: &mut Connection,
        folder: &MailboxName,
        at: NewPlace,
    ) -> bool {
        for tries in 0..TRIES {
            if tries > 0 {
                tokio::time::sleep(WAIT).await;
            }
            match self.is_numbered_since(connection, folder, at).await {
                Ok(true) => return self.nothing_came_back(connection).await,
                Ok(false) => {}
                Err(error) => {
                    tracing::debug!(%error, "whether a message is new is not known");
                    return false;
                }
            }
        }
        tracing::debug!("a message that was put in is not said to be new");
        false
    }

    async fn is_numbered_since(
        &self,
        connection: &mut Connection,
        folder: &MailboxName,
        at: NewPlace,
    ) -> Result<bool, ImapError> {
        let put = FolderRef {
            name: folder,
            validity: at.validity,
        };
        let (put, _) = records(connection, put, &UidSet::from(at.uid)).await?;
        let Some(ours) = put.get(&at.uid).and_then(gmail_id) else {
            return Ok(false);
        };
        let (all, (validity, next, _)) = &self.all;
        let all = FolderRef {
            name: all,
            validity: *validity,
        };
        // By its number: its name can be written in ways no search finds. `2:*` has the last message even when that is an older one.
        let since = Query {
            conditions: vec![Condition::Is(Term::Uids(UidSet::from_on(*next)))],
            newest: None,
        };
        let found = connection.search(all, &since).await?;
        let since: UidSet = found.iter().filter(|uid| uid >= next).collect();
        let (records, _) = records(connection, all, &since).await?;
        Ok(records.values().any(|one| gmail_id(one) == Some(ours)))
    }

    /// Whether the bin and spam have what they had. A number that was given out since says that something came in, and then a count that
    /// is the same proves nothing.
    async fn nothing_came_back(&self, connection: &mut Connection) -> bool {
        for (folder, before) in &self.aside {
            match standing(connection, folder).await {
                Ok(now) if now.as_ref() == Some(before) => {}
                Ok(_) => return false,
                Err(error) => {
                    tracing::debug!(%error, "whether a message was in the bin is not known");
                    return false;
                }
            }
        }
        true
    }
}

fn gmail_id(record: &MessageRecord) -> Option<u64> {
    record.gmail.as_ref()?.message_id
}

/// Whether the message has another label by now than those it was given, is in the inbox, or was answered: `answered` are the conversations
/// the user sent something in. `None` when nobody can say.
pub(super) fn is_elsewhere(
    record: &MessageRecord,
    folder: &MailboxName,
    given: &OldMessage<'_>,
    answered: Option<&HashSet<u64>>,
) -> Option<bool> {
    let gmail = record.gmail.as_ref()?;
    let folder = folder.to_text();
    let mut known = vec![folder.as_str()];
    known.extend(given.labels.iter().map(CategoryName::as_str));
    if gmail.is_elsewhere(&known)? {
        return Some(true);
    }
    Some(answered?.contains(&gmail.thread_id?))
}

impl ImapMailbox {
    /// Gmail's own folders. They are asked for once, as one is only named differently when the user changes the language.
    async fn gmail_folders(&self, connection: &mut Connection) -> Result<Folders, ImapError> {
        if let Some(folders) = self.known().at_gmail.clone() {
            return Ok(folders);
        }
        let listed = connection.folders().await?;
        let of = |role: Role| {
            let mut own = listed.iter().filter(|folder| folder.selectable);
            let found = own.find(|folder| folder.role == Some(role));
            found.map(|folder| folder.name.clone())
        };
        let folders = Folders {
            all: of(Role::All),
            bin: of(Role::Trash),
            junk: of(Role::Junk),
            sent: of(Role::Sent),
        };
        self.known().at_gmail = Some(folders.clone());
        Ok(folders)
    }

    /// How the account is before a message is put in; `None` when nobody will be able to say that it is new.
    pub(super) async fn gmail_before(
        &self,
        connection: &mut Connection,
    ) -> Result<Option<Before>, ImapError> {
        let folders = self.gmail_folders(connection).await?;
        let (Some(all), Some(bin), Some(junk)) = (folders.all, folders.bin, folders.junk) else {
            return Ok(None);
        };
        let mut before = Vec::with_capacity(3);
        for folder in [all, bin, junk] {
            match standing(connection, &folder).await {
                Ok(Some(now)) => before.push((folder, now)),
                Ok(None) => return Ok(None),
                Err(ImapError::NotFound(_)) => {
                    // It has another name by now, or is hidden.
                    self.known().at_gmail = None;
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        let [all, bin, junk] = <[_; 3]>::try_from(before).map_err(|_| ImapError::Incomplete)?;
        Ok(Some(Before {
            all,
            aside: [bin, junk],
        }))
    }

    /// The conversations the user sent something in since these messages came in; `None` when Sent is hidden from IMAP.
    pub(super) async fn gmail_answered(
        &self,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<Option<HashSet<u64>>, ProviderError> {
        let mut connection = self.connection().await?;
        let Some(sent) = self.gmail_folders(&mut connection).await?.sent else {
            return Ok(None);
        };
        let from = answers_from(messages)
            .and_then(|from| Day::from_epoch_days(from.unix_millis().div_euclid(DAY_MILLIS)));
        let query = Query {
            conditions: from
                .map(|day| Condition::Is(Term::Since(day)))
                .into_iter()
                .collect(),
            newest: None,
        };
        let validity = match validity_of(&mut connection, &sent).await {
            Err(ImapError::NotFound(_)) => {
                self.known().at_gmail = None;
                return Ok(None);
            }
            validity => validity?,
        };
        let sent = FolderRef {
            name: &sent,
            validity,
        };
        let uids = connection.search(sent, &query).await?;
        let (records, unreadable) = records(&mut connection, sent, &uids).await?;
        let threads = records
            .values()
            .map(|one| one.gmail.as_ref().and_then(|gmail| gmail.thread_id));
        let threads: Option<HashSet<u64>> = threads.collect();
        Ok(threads.filter(|_| unreadable.is_empty()))
    }
}
