//! The server's own word that something changed (`IDLE`, `NOTIFY`). It is a sign to look, never the news itself: what
//! changed is read by the ordinary round, so nothing depends on a line that can be missed.

use my_mail_imap::{FolderRef, WatchEnd};
use my_mail_model::ServerId;

use super::{ImapMailbox, validity_of};
use crate::error::ProviderError;
use crate::sync::Heard;

impl ImapMailbox {
    /// Waits until something changes in `folder`, or anywhere where the server tells that; `None` when `stop` was ready first.
    /// Look at the folder once before the first call and after an error: what changed while nobody waited is not told.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) when the server says nothing by itself, and any other
    /// [`ProviderError`].
    pub async fn watch(
        &self,
        folder: &ServerId,
        stop: impl Future<Output = ()> + Send,
    ) -> Result<Option<Heard>, ProviderError> {
        // Where labels are followed, whatever changes changes in All Mail.
        let labelled = self.labelled_now().await?;
        let all = labelled.as_ref().and_then(|all| all.holder_of(None));
        let watched = all.map_or(folder, |all| &all.token);
        let place = self.place(watched)?;
        let known = self
            .known()
            .folders
            .get(watched)
            .map(|known| known.validity);
        let validity = match known {
            Some(validity) => validity,
            None => validity_of(&mut *self.connection_for(&place.name).await?, &place.name).await?,
        };
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let WatchEnd::News(hints) = self.client.watch(at, stop).await? else {
            return Ok(None);
        };
        let mut folders = Vec::new();
        if hints.arrived || hints.removed || hints.flags || hints.everything {
            folders.push(folder.clone());
        }
        let mut list = hints.folders_changed || hints.everything;
        for name in hints.folders.keys().filter(|name| **name != place.name) {
            match self.token_of(name) {
                Some(token) if !folders.contains(&token) => folders.push(token),
                Some(_) => {}
                None => list = true,
            }
        }
        // Their counts are in the list.
        list |= folders.iter().any(|token| token != folder);
        Ok(Some(Heard { folders, list }))
    }
}
