//! Fetching what is to be kept on this computer (`crate::storage`), with the reader that shows
//! messages: a text and its pictures as they would be shown, and the files with it.

use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{AccountId, MessageId, ServerId};
use my_mail_provider::{Client, DownloadError, ErrorKind};
use my_mail_store::{Store, StoreError, ToFetch};

use super::calendars::Calendars;
use super::files::most_bytes;
use super::load::{End, Job, Locks, Reader};
use super::view::{Problem, ProblemReason};
use crate::mail::Mailbox;

/// How fetching something ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ahead {
    /// It is here now, or its message is gone.
    Done,
    /// It cannot be had or not be kept; the next one may be.
    Skip,
    /// It cannot be had now.
    Later,
    /// Nothing of this account can be had until it signs in again.
    Stop,
}

impl Ahead {
    fn of(problem: &Problem) -> Self {
        match problem.reason {
            ProblemReason::SignInAgain => Self::Stop,
            // True of every message of the account.
            ProblemReason::KeyringLocked
            | ProblemReason::MailboxUnavailable
            | ProblemReason::PermissionMissing
            | ProblemReason::ApiDisabled
            | ProblemReason::NotSecure => Self::Later,
            _ if problem.passes() => Self::Later,
            _ => Self::Skip,
        }
    }
}

/// Fetches and keeps one thing.
pub(crate) async fn fetch<M: Mailbox>(
    store: &Store,
    client: &Client<M>,
    mailbox: &M,
    account: AccountId,
    (locks, calendars): (&Locks, Option<&Calendars<M>>),
    what: &ToFetch,
) -> Ahead {
    let made = match what {
        ToFetch::Body(id) => {
            let shared = (locks, calendars);
            text(store, client, mailbox, account, shared, *id).await
        }
        ToFetch::Files(id, files) => all_files(store, client, locks, *id, files).await,
    };
    made.unwrap_or_else(|error| {
        if !matches!(error, StoreError::Closed) {
            tracing::warn!(%error, "what is kept of a message could not be read or written");
        }
        Ahead::Skip
    })
}

async fn text<M: Mailbox>(
    store: &Store,
    client: &Client<M>,
    mailbox: &M,
    account: AccountId,
    (locks, calendars): (&Locks, Option<&Calendars<M>>),
    id: MessageId,
) -> Result<Ahead, StoreError> {
    let Some(message) = store.message_to_read(id).await? else {
        return Ok(Ahead::Done);
    };
    if message.message.account != account {
        return Ok(Ahead::Done);
    }
    let reader = Reader {
        store: store.clone(),
        client: client.clone(),
        mailbox: mailbox.clone(),
        locks: locks.clone(),
        protection: None,
        lists: None,
        hub: None,
        calendars: calendars.cloned(),
        number: 0,
        // Nobody is waiting for the page.
        pictures_patience: Duration::ZERO,
    };
    let job = Job::ahead(message);
    Ok(match reader.read(job).await {
        End::Gone => Ahead::Done,
        // Without its list of files, or with a full disk, it was read and not kept.
        End::Done if store.without_body(vec![id]).await?.is_empty() => Ahead::Done,
        End::Done => Ahead::Skip,
        End::Failed(problem) => Ahead::of(&problem),
    })
}

async fn all_files<M: Mailbox>(
    store: &Store,
    client: &Client<M>,
    locks: &Locks,
    id: MessageId,
    files: &[ServerId],
) -> Result<Ahead, StoreError> {
    let (Some((body, _)), Some(message)) = (store.body(id).await?, store.message(id).await?) else {
        return Ok(Ahead::Done);
    };
    for file in files {
        let Some(record) = body.attachments.iter().find(|own| own.server_id == *file) else {
            continue;
        };
        // One that the text shows is perhaps on its way for whoever reads it.
        let lock = locks.part(id, file);
        let _one_at_a_time = lock.lock().await;
        if store.part(id, file.clone()).await?.is_some() {
            continue;
        }
        let mut bytes = Vec::new();
        let limit = most_bytes(record.size);
        let got = client
            .download(&message.server_id, Some(file), &mut bytes, limit, |_| {})
            .await;
        match got {
            Ok(_) => {}
            Err(DownloadError::Provider(error)) if error.kind() == ErrorKind::NotFound => {
                return Ok(Ahead::Skip);
            }
            Err(DownloadError::Provider(error)) => {
                return Ok(Ahead::of(&Problem::from_provider(&error)));
            }
            Err(error) => {
                tracing::debug!(%error, "a file could not be fetched ahead");
                return Ok(Ahead::Skip);
            }
        }
        store.keep_part(id, file.clone(), Arc::new(bytes)).await?;
    }
    Ok(Ahead::Done)
}
