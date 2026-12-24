//! Microsoft Graph behind the seam: its records as my-mail's types, and what my-mail asks for as its requests.
//!
//! - `sync`: the rounds of the folder list and of each folder, and single messages;
//! - `changes`: what the user changed, on its way to the server;
//! - `reading`: bodies, attachments, whole messages, search;
//! - `map` and `days`: records as my-mail's types; the days of a flag, which Graph keeps as moments.

pub(crate) mod changes;
mod days;
mod map;
pub(crate) mod reading;
pub(crate) mod sync;

use my_mail_graph::{AttachmentId, FolderId, GraphError, MessageId};
use my_mail_model::ServerId;

fn message_id(id: &ServerId) -> Result<MessageId, GraphError> {
    MessageId::from_stored(id.as_str()).ok_or_else(unusable)
}

fn folder_id(id: &ServerId) -> Result<FolderId, GraphError> {
    FolderId::from_stored(id.as_str()).ok_or_else(unusable)
}

fn attachment_id(id: &ServerId) -> Result<AttachmentId, GraphError> {
    AttachmentId::from_stored(id.as_str()).ok_or_else(unusable)
}

/// Both types accept the same ids, so this does not happen; it is an error all the same.
fn unusable() -> GraphError {
    GraphError::InvalidInput("the stored id cannot be one of the server's")
}
