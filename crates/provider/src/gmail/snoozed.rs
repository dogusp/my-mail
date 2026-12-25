//! The label of snoozed messages, the one label my-mail makes for itself.
//!
//! Gmail's API has no label for what is snoozed in Gmail itself. So snoozing here puts a label of ours on the message and takes it out of the
//! Inbox, both in one request, and waking does the reverse; the message is in All Mail all the time.
//!
//! - **It is made with the first snooze**, and called [`SNOOZED`].
//! - **It is ours only by its id**, which the store notes with the folder. A label of that name that is there already may be the user's own, with their
//!   mail in it: nothing is put on it or taken off it, it stays a category, and ours gets the next free name.
//! - **When the answer is lost**, the label of that name that was not there before is ours. That is known while my-mail runs; when it is killed in that moment,
//!   an empty label stays behind that my-mail takes for the user's.

use std::collections::BTreeSet;
use std::sync::Arc;

use my_mail_gmail::{GmailError, Label, LabelEdit, LabelId};
use my_mail_model::{FailureReason, Folder, FolderName, RemoteFolder, SNOOZED};
use my_mail_store::{FolderResult, FolderTask, FolderWork, RemoteCategory};

use super::labels::{Labels, snoozed_folder, target};
use super::{GmailMailbox, NAME};
use crate::changes::FolderSent;
use crate::error::ProviderError;

/// How many names are tried. Another my-mail at the same mailbox, on another computer, takes one each.
const NAMES: u32 = 20;

/// The names for the label, the best first. The second kind says whose it is, as it stands beside another of the first.
pub(crate) fn names() -> impl Iterator<Item = String> {
    let others = (2..=NAMES).map(|number| format!("{SNOOZED} (my-mail {number})"));
    [SNOOZED.to_owned(), format!("{SNOOZED} (my-mail)")]
        .into_iter()
        .chain(others)
}

fn is_called(label: &Label, name: &str) -> bool {
    label.name.to_lowercase() == name.to_lowercase()
}

impl GmailMailbox {
    /// Takes over which label the store has noted as ours: the one folder there that is none of Gmail's own.
    pub(crate) fn learn_folders(&self, stored: &[Folder]) {
        let noted = stored
            .iter()
            .filter(|folder| !folder.server_id.is_provisional())
            .filter(|folder| target(&folder.server_id).is_none())
            .find_map(|folder| LabelId::new(folder.server_id.as_str()));
        let mut known = self.known();
        if known.snoozed != noted {
            known.snoozed = noted;
            // Among the categories, or not any more.
            known.labels = None;
        }
    }

    /// What the store needs of the mailbox before an account that had an app password is reached this way. `snoozed` is the whole name of the label
    /// that snoozed messages wait in by the old way in ([`AtGmail::snoozed`](crate::imap::AtGmail::snoozed)): my-mail made it there, so it is ours
    /// here too, and from here on it is a folder and no category.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn own_client(&self, snoozed: Option<&str>) -> Result<AsOwnClient, ProviderError> {
        let labels = self.client.labels().await?;
        let ours = snoozed.and_then(|name| {
            let exact = labels.iter().find(|label| label.name == name);
            exact.or_else(|| labels.iter().find(|label| is_called(label, name)))
        });
        {
            let mut known = self.known();
            known.snoozed = ours
                .filter(|label| !label.is_system)
                .map(|label| label.id.clone());
            known.labels = None;
        }
        let (_, listed) = self.folder_round().await?;
        Ok(AsOwnClient {
            places: listed.into_folders(),
            labels: self.categories().await?,
        })
    }

    /// The labels that moving a message needs. Without one of ours they are Gmail's own, and nobody has to be asked.
    pub(super) async fn labels_to_move(&self) -> Result<Arc<Labels>, ProviderError> {
        let is_noted = self.known().snoozed.is_some();
        if is_noted {
            self.labels().await
        } else {
            Ok(Arc::default())
        }
    }

    /// Sends one change of a folder. They are Gmail's own, all but the one for snoozed messages.
    pub(crate) async fn change_folder(
        &self,
        work: &FolderWork,
    ) -> Result<FolderSent, ProviderError> {
        match &work.task {
            FolderTask::Create { parent: None, name } if *name == FolderName::new(SNOOZED) => {
                self.make_snoozed().await
            }
            _ => Ok(FolderSent::Result(FolderResult::Refused(
                FailureReason::NotAllowed,
                None,
            ))),
        }
    }

    async fn make_snoozed(&self) -> Result<FolderSent, ProviderError> {
        let labels = self.client.labels().await?;
        let before = self.known().before_snoozed.take();
        if let Some(ours) = before.and_then(|before| new_one(&labels, &before)) {
            return self.is_ours(&ours);
        }
        let there: BTreeSet<LabelId> = labels.iter().map(|label| label.id.clone()).collect();
        let mut refused = None;
        for name in names() {
            if labels.iter().any(|label| is_called(label, &name)) {
                continue;
            }
            match self
                .client
                .create_label(&LabelEdit::new().name(&name))
                .await
            {
                Ok(label) => return self.is_ours(&label.id),
                // Made elsewhere this moment, or a name that Gmail keeps for itself.
                Err(error @ (GmailError::AlreadyExists(_) | GmailError::Rejected(_))) => {
                    refused = Some(error.to_string());
                }
                Err(error) => {
                    if may_be_done(&error) {
                        self.known().before_snoozed = Some(there);
                    }
                    return Err(error.into());
                }
            }
        }
        Ok(FolderSent::Result(FolderResult::Refused(
            FailureReason::NameTaken,
            refused,
        )))
    }

    /// From here on it is ours; the store notes it with the answer.
    fn is_ours(&self, label: &LabelId) -> Result<FolderSent, ProviderError> {
        let folder = snoozed_folder(label).ok_or(ProviderError::Unsupported(NAME))?;
        let mut known = self.known();
        known.snoozed = Some(label.clone());
        known.labels = None;
        Ok(FolderSent::Result(FolderResult::Made(folder)))
    }
}

/// The folders and the categories of a mailbox, as the store takes them with one's own client.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AsOwnClient {
    /// Gmail's own folders, and that of snoozed messages when there is one.
    pub places: Vec<RemoteFolder>,
    /// The user's labels, without ours.
    pub labels: Vec<RemoteCategory>,
}

/// Whether a request that failed so can have been carried out all the same.
const fn may_be_done(error: &GmailError) -> bool {
    matches!(
        error,
        GmailError::OutcomeUnknown(_)
            | GmailError::ServiceUnavailable { .. }
            | GmailError::Decode(_)
            | GmailError::UnexpectedResponse { .. }
    )
}

/// The label that a request whose answer was lost has made: one with a name of ours that was not there `before`.
fn new_one(labels: &[Label], before: &BTreeSet<LabelId>) -> Option<LabelId> {
    let mut new = labels.iter().filter(|label| !before.contains(&label.id));
    let is_ours = |label: &&Label| names().any(|name| label.name == name);
    new.find(is_ours).map(|label| label.id.clone())
}
