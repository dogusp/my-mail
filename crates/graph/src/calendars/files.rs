//! The files of an event.
//!
//! <https://learn.microsoft.com/graph/api/event-list-attachments>, `event-post-attachments`,
//! `attachment-get`, `attachment-delete`, `attachment-createuploadsession` (read 2026-12-23), with
//! `Calendars.ReadWrite`. They are what a message's are ([`Attachment`]), and are attached the same way:
//! [`AttachmentUpload::for_event`](crate::AttachmentUpload::for_event) with [`GraphClient::attach`].

use tokio::io::AsyncWrite;

use super::list::CalendarPlace;
use crate::attachments::{
    ATTACHMENT_SELECT, Attachment, AttachmentId, DownloadError, DownloadProgress, MAX_ATTACHMENTS,
    parse_attachment,
};
use crate::calendar::EventId;
use crate::client::{Call, GraphClient, IMMUTABLE_IDS};
use crate::error::GraphError;
use crate::tokens::AccessTokens;

impl<T: AccessTokens> GraphClient<T> {
    /// What is attached to an event, without the content.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the event is gone.
    pub async fn event_attachments(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
    ) -> Result<Vec<Attachment>, GraphError> {
        let mut url = self.event_url(calendar, event, &["attachments"]);
        url.query_pairs_mut()
            .append_pair("$select", ATTACHMENT_SELECT);
        self.whole_list(url, &[IMMUTABLE_IDS], MAX_ATTACHMENTS, parse_attachment)
            .await
    }

    /// Writes an attachment of an event to `to`, as [`GraphClient::download_attachment`] does one of a
    /// message.
    ///
    /// # Errors
    ///
    /// [`DownloadError`]; "not found" when the event or the attachment is gone.
    pub async fn download_event_attachment<W>(
        &self,
        calendar: &CalendarPlace,
        event: &EventId,
        attachment: &AttachmentId,
        to: &mut W,
        limit: u64,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError>
    where
        W: AsyncWrite + Unpin + Send,
    {
        let path = ["attachments", attachment.as_str(), "$value"];
        let url = self.event_url(calendar, event, &path);
        self.download(url, to, limit, progress).await
    }

    /// Takes a file off an event of the user's own mailbox. One that is gone already is no error. The invited
    /// learn of it with the next change of the event.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn remove_event_attachment(
        &self,
        event: &EventId,
        attachment: &AttachmentId,
    ) -> Result<(), GraphError> {
        let path = ["attachments", attachment.as_str()];
        let url = self.event_url(&CalendarPlace::Main, event, &path);
        self.gone(&Call::delete(url).prefer(IMMUTABLE_IDS)).await
    }
}
