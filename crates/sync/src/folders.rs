//! The folder list's round, from the server into the store, and which folders to keep in sync.
//!
//! **Roles.** A folder's role (Inbox, Drafts, …) comes from the ids of the well-known folders,
//! which never change. They are asked for once: the store keeps the role with the folder, and only
//! roles no stored folder has are asked for again, when the engine starts and when the server
//! reports a new folder (a mailbox gets its Archive folder the first time it is needed).
//!
//! **What is left out.** A search folder shows messages that live in other folders; it is not a
//! mail folder and is not stored. Hidden folders and what is in them are stored (the server may
//! show them again) but their messages are not read.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_graph::{
    AccessTokens, DeltaLink, ErrorKind, FolderChange, FolderKind, FolderRecord, GraphClient,
    WellKnownFolder,
};
use my_mail_model::{
    AccountId, DeltaCursor, Folder, FolderRole, Grouping, ListScope, ListView, RemoteFolder,
    ServerId, folder_tree,
};
use my_mail_store as store;
use my_mail_store::{FolderPage, FoldersApplied, Store};

use crate::agenda::{Listed, Stored};
use crate::map;
use crate::page::StepError;

/// The well-known folders' ids, as far as they are known.
#[derive(Debug, Default)]
pub(crate) struct Roles {
    ids: HashMap<ServerId, FolderRole>,
    /// Whether the missing ones were asked for since the engine started.
    asked: bool,
}

impl Roles {
    /// The roles the store keeps.
    pub(crate) fn stored(folders: &[Folder]) -> Self {
        Self {
            ids: folders
                .iter()
                .filter(|folder| folder.role != FolderRole::Regular)
                .map(|folder| (folder.server_id.clone(), folder.role))
                .collect(),
            asked: false,
        }
    }

    pub(crate) fn of(&self, folder: &ServerId) -> FolderRole {
        self.ids.get(folder).copied().unwrap_or(FolderRole::Regular)
    }

    /// Asks the server for the ids still missing.
    async fn ask<T: AccessTokens>(&mut self, graph: &GraphClient<T>) -> Result<(), StepError> {
        let missing: Vec<(WellKnownFolder, FolderRole)> = map::ROLES
            .into_iter()
            .filter(|(_, role)| !self.ids.values().any(|known| known == role))
            .collect();
        if !missing.is_empty() {
            let names: Vec<WellKnownFolder> = missing.iter().map(|(folder, _)| *folder).collect();
            let found = graph.well_known_folders(&names).await?;
            for (folder, role) in missing {
                if let Some(id) = found.get(folder).and_then(map::folder_id) {
                    self.ids.insert(id, role);
                }
            }
        }
        self.asked = true;
        Ok(())
    }
}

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
    graph: &GraphClient<T>,
    store: &Store,
    account: AccountId,
    roles: &mut Roles,
    storing: &AtomicBool,
    leave_out: bool,
) -> Result<RoundRead, StepError> {
    let state = store.folder_sync_state(account).await?;
    let since = match &state.cursor {
        Some(DeltaCursor::Done(link)) => match DeltaLink::from_stored(link.as_str()) {
            Ok(link) => Some(link),
            Err(_) => return restart(store, account).await,
        },
        // Rounds are stored whole, so there is never a page to go on from.
        Some(DeltaCursor::Next(_)) => return restart(store, account).await,
        None => None,
    };
    let round = match graph.folder_round(since.as_ref()).await {
        Ok(round) => round,
        Err(error) if error.kind() == ErrorKind::DeltaExpired => {
            if state.cursor.is_none() {
                return Err(StepError::NoStart);
            }
            return restart(store, account).await;
        }
        Err(error) => return Err(error.into()),
    };
    let cursor = round
        .delta_link
        .as_str()
        .parse()
        .map(DeltaCursor::Done)
        .map_err(|_| StepError::UnusableLink)?;

    let mut known: HashMap<ServerId, RemoteFolder> = store
        .folders(account)
        .await?
        .iter()
        .map(|folder| (folder.server_id.clone(), map::stored_folder(folder)))
        .collect();
    let news = round.changes.iter().any(|change| match change {
        FolderChange::Upsert(record) => {
            map::folder_id(&record.id).is_some_and(|id| !known.contains_key(&id))
        }
        FolderChange::Removed { .. } => false,
    });
    if news || !roles.asked {
        roles.ask(graph).await?;
    }

    let mut left_out = false;
    let mut changes = Vec::with_capacity(round.changes.len());
    for change in round.changes {
        match change {
            FolderChange::Removed { id, .. } => {
                if let Some(id) = map::folder_id(&id) {
                    known.remove(&id);
                    changes.push(store::FolderChange::Remove(id));
                }
            }
            FolderChange::Upsert(record) => match upsert(graph, roles, &mut known, record).await {
                Err(StepError::Item(error)) if leave_out => {
                    tracing::warn!(%error, "a folder cannot be read; it is left for later");
                    left_out = true;
                }
                change => changes.extend(change?),
            },
        }
    }
    let changes = last_word(changes);
    storing.store(true, Ordering::SeqCst);
    let applied = store
        .apply_folder_page(account, FolderPage { changes, cursor })
        .await?;
    if left_out {
        store.restart_folder_sync(account).await?;
    }
    // A folder that is gone frees its role for the one the server makes in its place.
    if !applied.removed.is_empty() {
        let asked = roles.asked;
        *roles = Roles::stored(&store.folders(account).await?);
        roles.asked = asked;
    }
    Ok(RoundRead::Stored(applied))
}

async fn restart(store: &Store, account: AccountId) -> Result<RoundRead, StepError> {
    tracing::debug!("the folder list's delta expired; reading it from the start");
    store.restart_folder_sync(account).await?;
    Ok(RoundRead::Restarted)
}

/// The store's change for a folder the round reports.
async fn upsert<T: AccessTokens>(
    graph: &GraphClient<T>,
    roles: &Roles,
    known: &mut HashMap<ServerId, RemoteFolder>,
    record: FolderRecord,
) -> Result<Option<store::FolderChange>, StepError> {
    let Some(id) = map::folder_id(&record.id) else {
        return Ok(None);
    };
    let base = known.get(&id);
    let record = if base.is_none() && !record.fields.is_complete() {
        // An update of a folder the store does not have: half a folder is never stored.
        match graph
            .fetch_folder(&record.id)
            .await
            .map_err(StepError::of_item)?
        {
            Some(record) => record,
            None => return Ok(None),
        }
    } else {
        record
    };
    if record.kind == FolderKind::Search {
        return Ok(known
            .remove(&id)
            .map(|folder| store::FolderChange::Remove(folder.server_id)));
    }
    Ok(map::folder(&record, base, roles.of(&id)).map(|folder| {
        known.insert(id, folder.clone());
        store::FolderChange::Upsert(folder)
    }))
}

/// The changes with only the last one of each folder: a round may report a folder more than once,
/// and the store applies a page's removals after its other changes.
fn last_word(changes: Vec<store::FolderChange>) -> Vec<store::FolderChange> {
    let id = |change: &store::FolderChange| match change {
        store::FolderChange::Upsert(folder) => folder.server_id.clone(),
        store::FolderChange::Remove(id) => id.clone(),
    };
    let last: HashMap<ServerId, usize> = changes
        .iter()
        .enumerate()
        .map(|(index, change)| (id(change), index))
        .collect();
    changes
        .into_iter()
        .enumerate()
        .filter(|(index, change)| last.get(&id(change)) == Some(index))
        .map(|(_, change)| change)
        .collect()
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
        let Some(server) = my_mail_graph::FolderId::from_stored(folder.server_id.as_str()) else {
            continue;
        };
        let stored = if known(folder.id) {
            Stored::default()
        } else {
            stored(store, folder.id).await?
        };
        listed.push(Listed {
            id: folder.id,
            server,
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
        let mut view = ListView::new(ListScope::Folder(folder));
        view.grouping = Grouping::Messages;
        store.list_count(view).await?
    } else {
        0
    };
    Ok(Stored {
        whole: state.is_complete(),
        started,
        messages,
    })
}
