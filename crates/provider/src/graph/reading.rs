//! Opening messages at Microsoft, and finding them.

use std::io;

use my_mail_graph as graph;
use my_mail_graph::{AccessTokens, BodyContent, GraphClient, GraphError};
use my_mail_model::{Mailbox, ServerId};
use my_mail_search::Kql;
use my_mail_store::{AttachmentKind, AttachmentRecord, BodyKind};
use tokio::io::AsyncWrite;

use super::{attachment_id, folder_id, map, message_id, sync};
use crate::reading::{Body, DownloadError, DownloadProgress, Found, Search};

/// The most attached items whose kind is asked for, a request each.
const MAX_ITEMS: usize = 20;

/// The text of a message; `None` when it is gone.
pub(crate) async fn body<T: AccessTokens>(
    client: &GraphClient<T>,
    message: &ServerId,
) -> Result<Option<Body>, GraphError> {
    let Some(answer) = client.message_body(&message_id(message)?).await? else {
        return Ok(None);
    };
    let (kind, content) = match answer.content {
        BodyContent::Html(html) => (BodyKind::Html, html),
        BodyContent::Text(text) => (BodyKind::Text, text),
    };
    let people = |people: Vec<graph::Mailbox>| -> Vec<Mailbox> { map::mailboxes(&people) };
    Ok(Some(Body {
        kind,
        content,
        reply_to: people(answer.reply_to),
        bcc: people(answer.bcc),
        names: None,
        web_link: answer.web_link.map(String::from),
        meeting: None,
        invitation: None,
        is_whole: true,
        // Its attachments say it: Exchange takes a signed message apart, and an encrypted one is a file.
        is_protected: false,
    }))
}

/// Everything attached to a message, without the content.
pub(crate) async fn attachments<T: AccessTokens>(
    client: &GraphClient<T>,
    message: &ServerId,
) -> Result<Vec<AttachmentRecord>, GraphError> {
    let message = message_id(message)?;
    let mut records = Vec::new();
    let mut items = 0;
    for attachment in client.attachments(&message).await? {
        let Ok(server_id) = attachment.id.as_str().parse::<ServerId>() else {
            tracing::warn!("an attachment's id cannot be used; it is left out");
            continue;
        };
        let mut file_name = attachment.file_name();
        if attachment.kind == graph::AttachmentKind::Item && items < MAX_ITEMS {
            items += 1;
            // Only its name depends on it: a message's when it cannot be had.
            match client.attached_item(&message, &attachment.id).await {
                Ok(Some(item)) => file_name = item.file_name(&attachment),
                Ok(None) => {}
                Err(error) => {
                    tracing::debug!(kind = ?error.kind(), "what is attached is unknown");
                }
            }
        }
        records.push(AttachmentRecord {
            server_id,
            kind: match attachment.kind {
                graph::AttachmentKind::File => AttachmentKind::File,
                graph::AttachmentKind::Item => AttachmentKind::Item,
                graph::AttachmentKind::Link => AttachmentKind::Link,
                graph::AttachmentKind::Other => AttachmentKind::Other,
            },
            name: attachment.name,
            file_name,
            media_type: attachment.media_type,
            size: attachment.size,
            is_inline: attachment.is_inline,
            content_id: attachment.content_id,
        });
    }
    Ok(records)
}

/// Writes an attachment to `to`, or the whole message when none is named.
pub(crate) async fn download<T: AccessTokens, W: AsyncWrite + Unpin + Send>(
    client: &GraphClient<T>,
    message: &ServerId,
    attachment: Option<&ServerId>,
    to: &mut W,
    limit: u64,
    mut progress: impl FnMut(DownloadProgress) + Send,
) -> Result<u64, DownloadError> {
    let told = |now: graph::DownloadProgress| {
        progress(DownloadProgress {
            received: now.received,
            total: now.total,
        });
    };
    let message = message_id(message).map_err(from_graph)?;
    let done = match attachment {
        Some(attachment) => {
            let attachment = attachment_id(attachment).map_err(from_graph)?;
            client
                .download_attachment(&message, &attachment, to, limit, told)
                .await
        }
        None => client.download_message(&message, to, limit, told).await,
    };
    done.map_err(|error| match error {
        graph::DownloadError::Graph(error) => from_graph(error),
        graph::DownloadError::TooLarge { limit } => DownloadError::TooLarge { limit },
        graph::DownloadError::Write(error) => DownloadError::Write(error),
        // The crate may add reasons.
        other => DownloadError::Write(io::Error::other(other)),
    })
}

fn from_graph(error: GraphError) -> DownloadError {
    DownloadError::Provider(error.into())
}

/// Whether Microsoft's search knows anything of the query.
pub(crate) fn can_search(search: Search<'_>) -> bool {
    Kql::new(search.query, search.places, search.calendar)
        .expression()
        .is_some()
}

/// Searches the mailbox, or one of its folders, to its end: Microsoft gives a thousand messages at most.
pub(crate) async fn search<T: AccessTokens>(
    client: &GraphClient<T>,
    search: Search<'_>,
    folder: Option<&ServerId>,
) -> Result<Found, GraphError> {
    let kql = Kql::new(search.query, search.places, search.calendar);
    let Some(parameter) = kql.search_parameter() else {
        // Nothing in it can be asked in Microsoft's language.
        return Ok(Found::default());
    };
    let folder = folder.map(folder_id).transpose()?;
    let found = client.search_messages(&parameter, folder.as_ref()).await?;
    Ok(Found {
        messages: found.messages.iter().filter_map(sync::placed).collect(),
        is_cut: found.cut,
        ..Found::default()
    })
}
