//! The folder list's round, from the server into the store, and which folders to keep in sync.
//!
//! Hidden folders and what is in them are stored (the server may show them again) but their messages are not read.

use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_graph::AccessTokens;
use my_mail_model::{AccountId, DeltaCursor, Grouping, ListScope, ListView, folder_tree};
use my_mail_provider::{Client, ErrorKind, Roles};
use my_mail_store::{FolderPage, FoldersApplied, Store};

use crate::agenda::{Listed, Stored};
use crate::page::StepError;

/// What the folder round did.
#[derive(Debug)]
pub(crate) enum RoundRead {
    Stored(FoldersApplied),
    /// The server asked to start over, and the store is ready to.
    Restarted,
}

/// Reads the folder list's round to its end and stores it in one transaction. `storing` is set
/// once it is being written. A folder that has to be fetched and that the server fails to give is
/// a [`StepError::Item`]; with `leave_out` it is left out instead, and the next round reads the
/// whole list again, which describes every folder.
pub(crate) async fn read<T: AccessTokens>(
    mailbox: &Client<T>,
    store: &Store,
    account: AccountId,
    roles: &mut Roles,
    storing: &AtomicBool,
    leave_out: bool,
) -> Result<RoundRead, StepError> {
    let state = store.folder_sync_state(account).await?;
    let since = match &state.cursor {
        Some(DeltaCursor::Done(link)) => Some(link),
        // Rounds are stored whole, so there is never a page to go on from.
        Some(DeltaCursor::Next(_)) => return restart(store, account).await,
        None => None,
    };
    let round = match mailbox.folder_round(since).await {
        Ok(round) => round,
        Err(error) if error.kind() == ErrorKind::CursorExpired => {
            if state.cursor.is_none() {
                return Err(StepError::NoStart(mailbox.server_name()));
            }
            return restart(store, account).await;
        }
        Err(error) => return Err(error.into()),
    };
    let cursor = round.cursor.clone();
    // Read after the round, which can take a while: the user may have changed a folder meanwhile.
    let stored = store.folders(account).await?;
    let found = mailbox
        .folder_changes(round, &stored, roles, leave_out)
        .await?;
    storing.store(true, Ordering::SeqCst);
    let applied = store
        .apply_folder_page(
            account,
            FolderPage {
                changes: found.changes,
                cursor,
            },
        )
        .await?;
    if found.left_out {
        store.restart_folder_sync(account).await?;
    }
    // A folder that is gone frees its role for the one the server makes in its place.
    if !applied.removed.is_empty() {
        roles.renew(&store.folders(account).await?);
    }
    Ok(RoundRead::Stored(applied))
}

async fn restart(store: &Store, account: AccountId) -> Result<RoundRead, StepError> {
    tracing::debug!("the folder list's delta expired; reading it from the start");
    store.restart_folder_sync(account).await?;
    Ok(RoundRead::Restarted)
}

/// The folders whose messages are kept in sync, in the folder pane's order. How much of a folder
/// is stored is read only for those `known` says no to.
pub(crate) async fn list(
    store: &Store,
    account: AccountId,
    known: impl Fn(my_mail_model::FolderId) -> bool,
) -> Result<Vec<Listed>, StepError> {
    let folders = store.folders(account).await?;
    let mut listed = Vec::with_capacity(folders.len());
    for row in folder_tree(&folders) {
        let folder = &folders[row.index];
        // One the user just made: the server does not have it yet.
        if folder.server_id.is_provisional() {
            continue;
        }
        let stored = if known(folder.id) {
            Stored::default()
        } else {
            stored(store, folder.id).await?
        };
        listed.push(Listed {
            id: folder.id,
            server: folder.server_id.clone(),
            role: folder.role,
            unread: folder.unread,
            total: folder.total,
            stored,
        });
    }
    Ok(listed)
}

/// How much of a folder is stored.
async fn stored(store: &Store, folder: my_mail_model::FolderId) -> Result<Stored, StepError> {
    let state = store.message_sync_state(folder).await?;
    let started = state.cursor.is_some();
    let messages = if started && !state.is_complete() {
        held(store, folder).await?
    } else {
        0
    };
    Ok(Stored {
        whole: state.is_complete(),
        started,
        messages,
    })
}

/// How many messages the folder shows.
pub(crate) async fn held(store: &Store, folder: my_mail_model::FolderId) -> Result<u32, StepError> {
    let mut view = ListView::new(ListScope::Folder(folder));
    view.grouping = Grouping::Messages;
    Ok(store.list_count(view).await?)
}
