//! Bringing a file here that only another message has: one of an original that is forwarded, or of a draft that moved to
//! another account. The mailboxes it may come from can be at any provider.

use std::collections::BTreeMap;

use my_mail_model::{AccountId, DraftId};
use my_mail_provider::{self as provider, Client};
use my_mail_store::{DraftFile, Store};

use super::server_draft::Trouble;
use super::view::FileFault;
use crate::mail::Mailbox;
use my_mail_graph::MAX_ATTACHMENT_BYTES;

/// Where the files of drafts come from.
pub(super) struct Sources<M> {
    pub(super) store: Store,
    pub(super) clients: BTreeMap<AccountId, Client<M>>,
}

impl<M: Mailbox> Sources<M> {
    /// The file of the draft `draft` with its content here.
    pub(super) async fn fetch(
        &self,
        draft: DraftId,
        file: DraftFile,
    ) -> Result<DraftFile, Trouble> {
        if file.origin.is_none() {
            return Err(Trouble::File(FileFault::CutOff));
        }
        let ids = file.origin.as_ref().and_then(|origin| {
            Some((
                self.clients.get(&origin.account)?,
                &origin.message,
                &origin.attachment,
            ))
        });
        let Some((source, message, attachment)) = ids else {
            return Err(Trouble::File(FileFault::Gone));
        };
        let store = self.store.clone();
        let stopped = || Trouble::File(FileFault::Unreadable);
        let (copy, to) = tokio::task::spawn_blocking(move || store.begin_draft_copy())
            .await
            .map_err(|_| stopped())??;
        let mut to = tokio::fs::File::from_std(to);
        source
            .download(
                message,
                Some(attachment),
                &mut to,
                MAX_ATTACHMENT_BYTES,
                |_| {},
            )
            .await
            .map_err(|error| match error {
                provider::DownloadError::Provider(error)
                    if error.kind() == provider::ErrorKind::NotFound =>
                {
                    Trouble::File(FileFault::Gone)
                }
                provider::DownloadError::Provider(error) => error.into(),
                provider::DownloadError::TooLarge { .. } => Trouble::File(FileFault::TooLarge),
                provider::DownloadError::Write(_) => Trouble::File(FileFault::DiskFull),
            })?;
        let (store, to) = (self.store.clone(), to.into_std().await);
        let copy = tokio::task::spawn_blocking(move || store.seal_draft_file(copy, &to))
            .await
            .map_err(|_| stopped())??;
        self.store.fill_draft_file(file.id, copy).await?;
        let row = self.store.draft(draft).await?;
        row.into_iter()
            .flat_map(|row| row.files)
            .find(|now| now.id == file.id && now.stored.is_some())
            .ok_or_else(stopped)
    }

    /// Brings `file` of a draft here, or takes it out for good when the user removed it: the draft goes out from here, and no server has it.
    pub(super) async fn settle(&self, draft: DraftId, file: DraftFile) -> Result<(), Trouble> {
        if file.dropped {
            return Ok(self.store.delete_draft_file(file.id).await?);
        }
        self.fetch(draft, file).await.map(|_| ())
    }
}
