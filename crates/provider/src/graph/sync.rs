//! What is new in a mailbox at Microsoft: Graph's delta rounds.
//!
//! **Roles.** A folder's role comes from the ids of the well-known folders, which never change. They are asked for once: the
//! store keeps the role with the folder, and only roles no stored folder has are asked for again, when the engine starts
//! and when the server reports a new folder (a mailbox gets its Archive folder the first time it is needed).
//!
//! **What is left out.** A search folder shows messages that live in other folders; it is not a mail folder.

use std::collections::HashMap;

use my_mail_graph::{
    AccessTokens, DeltaLink, ErrorKind, FolderChange, FolderKind, FolderRecord, GraphClient,
    GraphError, MessageChange, MessageDelta, MessageRecord, MessageWindow, NextLink, PageNext,
    WellKnownFolder,
};
use my_mail_model::{
    DeltaCursor, DeltaLink as Link, Folder, FolderRole, References, RemoteFolder, ServerId,
};
use my_mail_store as store;

use super::{map, message_id};
use crate::error::ProviderError;
use crate::sync::{
    FolderChanges, FolderNews, FolderRound, MessageNews, NewsError, NewsPage, Placed, Roles,
    Whereabouts,
};

/// How errors and the log name the server.
pub(crate) const NAME: &str = "Microsoft Graph";

/// Whether the failure to fetch one message or folder is of that one alone, and says nothing about the account or the
/// connection.
pub(crate) fn is_of_one_item(error: &GraphError) -> bool {
    match error.kind() {
        ErrorKind::ServiceUnavailable | ErrorKind::AccessDenied => true,
        ErrorKind::Other => matches!(
            error,
            GraphError::Rejected(_) | GraphError::Decode(_) | GraphError::UnexpectedResponse { .. }
        ),
        _ => false,
    }
}

fn of_item(error: GraphError) -> NewsError {
    if is_of_one_item(&error) {
        NewsError::Item(error.into())
    } else {
        error.into()
    }
}

/// A link as it is stored.
fn link(text: &str) -> Result<Link, ProviderError> {
    text.parse()
        .map_err(|_| ProviderError::UnusableCursor(NAME))
}

/// Reads the round of the folder list to its end.
pub(crate) async fn folder_round<T: AccessTokens>(
    graph: &GraphClient<T>,
    since: Option<&Link>,
) -> Result<FolderRound, ProviderError> {
    let since = since
        .map(|link| DeltaLink::from_stored(link.as_str()))
        .transpose()?;
    let round = graph.folder_round(since.as_ref()).await?;
    Ok(FolderRound {
        cursor: DeltaCursor::Done(link(round.delta_link.as_str())?),
        news: FolderNews::Graph(round.changes),
    })
}

/// The changes of a round to the folders that are `stored`.
pub(crate) async fn folder_changes<T: AccessTokens>(
    graph: &GraphClient<T>,
    news: Vec<FolderChange>,
    stored: &[Folder],
    roles: &mut Roles,
    leave_out: bool,
) -> Result<FolderChanges, NewsError> {
    let mut known: HashMap<ServerId, RemoteFolder> = stored
        .iter()
        .map(|folder| (folder.server_id.clone(), map::stored_folder(folder)))
        .collect();
    let has_new = news.iter().any(|change| match change {
        FolderChange::Upsert(record) => {
            map::folder_id(&record.id).is_some_and(|id| !known.contains_key(&id))
        }
        FolderChange::Removed { .. } => false,
    });
    if has_new || !roles.asked {
        ask(graph, roles).await?;
    }

    let mut left_out = false;
    let mut changes = Vec::with_capacity(news.len());
    for change in news {
        match change {
            FolderChange::Removed { id, .. } => {
                if let Some(id) = map::folder_id(&id) {
                    known.remove(&id);
                    changes.push(store::FolderChange::Remove(id));
                }
            }
            FolderChange::Upsert(record) => match upsert(graph, roles, &mut known, record).await {
                Err(NewsError::Item(error)) if leave_out => {
                    tracing::warn!(%error, "a folder cannot be read; it is left for later");
                    left_out = true;
                }
                change => changes.extend(change?),
            },
        }
    }
    Ok(FolderChanges {
        changes: last_word(changes),
        left_out,
    })
}

/// Asks the server for the well-known folders whose ids are still missing.
async fn ask<T: AccessTokens>(graph: &GraphClient<T>, roles: &mut Roles) -> Result<(), GraphError> {
    let missing: Vec<(WellKnownFolder, FolderRole)> = map::ROLES
        .into_iter()
        .filter(|(_, role)| !roles.ids.values().any(|known| known == role))
        .collect();
    if !missing.is_empty() {
        let names: Vec<WellKnownFolder> = missing.iter().map(|(folder, _)| *folder).collect();
        let found = graph.well_known_folders(&names).await?;
        for (folder, role) in missing {
            if let Some(id) = found.get(folder).and_then(map::folder_id) {
                roles.ids.insert(id, role);
            }
        }
    }
    roles.asked = true;
    Ok(())
}

/// The store's change for a folder the round reports.
async fn upsert<T: AccessTokens>(
    graph: &GraphClient<T>,
    roles: &Roles,
    known: &mut HashMap<ServerId, RemoteFolder>,
    record: FolderRecord,
) -> Result<Option<store::FolderChange>, NewsError> {
    let Some(id) = map::folder_id(&record.id) else {
        return Ok(None);
    };
    let base = known.get(&id);
    let record = if base.is_none() && !record.fields.is_complete() {
        // An update of a folder the store does not have: half a folder is never stored.
        match graph.fetch_folder(&record.id).await.map_err(of_item)? {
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
        store::FolderChange::Upsert(folder) | store::FolderChange::UpsertAt(folder, _) => {
            folder.server_id.clone()
        }
        store::FolderChange::Remove(id) | store::FolderChange::BecameLabel(id, _) => id.clone(),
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

/// Reads one page of what is new in a folder.
pub(crate) async fn message_page<T: AccessTokens>(
    graph: &GraphClient<T>,
    folder: &ServerId,
    cursor: Option<&DeltaCursor>,
) -> Result<NewsPage, ProviderError> {
    let page = match cursor {
        None => {
            graph
                .message_delta(MessageDelta::Start {
                    folder: &super::folder_id(folder)?,
                    window: MessageWindow::All,
                })
                .await?
        }
        Some(DeltaCursor::Next(link)) => {
            let link = NextLink::from_stored(link.as_str())?;
            graph.message_delta(MessageDelta::Next(&link)).await?
        }
        Some(DeltaCursor::Done(link)) => {
            let link = DeltaLink::from_stored(link.as_str())?;
            graph.message_delta(MessageDelta::Resume(&link)).await?
        }
    };
    let cursor = match &page.next {
        PageNext::More(next) => DeltaCursor::Next(link(next.as_str())?),
        PageNext::Done(done) => DeltaCursor::Done(link(done.as_str())?),
    };
    Ok(NewsPage {
        is_live: false,
        news: page.changes.iter().filter_map(news).collect(),
        cursor,
    })
}

fn news(change: &MessageChange) -> Option<MessageNews> {
    Some(match change {
        MessageChange::Removed { id, .. } => MessageNews::Removed(map::message_id(id)?),
        MessageChange::Upsert(record) if map::is_whole(record) => {
            MessageNews::Whole(Box::new(placed(record)?))
        }
        MessageChange::Upsert(record) => MessageNews::Part {
            id: map::message_id(&record.id)?,
            patch: Box::new(map::patch(record)),
            place: map::place(record).map(Whereabouts::Folder),
        },
    })
}

pub(crate) fn placed(record: &MessageRecord) -> Option<Placed> {
    Some(Placed {
        message: map::message(record)?,
        place: map::place(record).map(Whereabouts::Folder),
        internet_id: None,
        references: References::default(),
    })
}

/// One message; `None` when it is gone.
pub(crate) async fn message<T: AccessTokens>(
    graph: &GraphClient<T>,
    id: &ServerId,
) -> Result<Option<Placed>, NewsError> {
    let record = graph
        .fetch_message(&message_id(id)?)
        .await
        .map_err(of_item)?;
    Ok(record.as_ref().and_then(placed))
}
