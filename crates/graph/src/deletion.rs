//! Deleting for good: one message, or one empty folder.
//!
//! A message goes with `permanentDelete` (<https://learn.microsoft.com/graph/api/message-permanentdelete>,
//! read 2026-12-22): it ends in Purges, where no mail program finds it.
//!
//! A folder goes with a plain `DELETE` (<https://learn.microsoft.com/graph/api/mailfolder-delete>), although
//! it has a `permanentDelete` too. Both take the folder away for good, but not what is in it. The folder was
//! empty a moment ago; mail that came in since was never asked about. After `permanentDelete` it is gone
//! ("remove its items from the user's mailbox"). When a folder in Deleted Items is deleted, says Exchange
//! (<https://learn.microsoft.com/exchange/security-and-compliance/recoverable-items-folder/recoverable-items-folder>),
//! "the folder will be hard deleted […] while its contents will move under Recoverable Items\Deletions where
//! they can be recovered for up to 14 days by default" (Outlook: Recover items deleted from this folder).
//!
//! Graph has no form of either that says "only if it is still there". So neither goes alone. It is the last
//! request of a batch whose requests run one after the other (`dependsOn`,
//! <https://learn.microsoft.com/graph/json-batching>): first every step of the way the caller has just
//! seen is walked down once more, from the Deleted Items at the top to the thing itself, each through the
//! folder it should be in (`/mailFolders/{parent}/childFolders/{child}`,
//! `/mailFolders/{folder}/messages/{id}`); when one of them fails, "any request that depends on that
//! request fails with status code 424", so nothing is deleted.
//!
//! **Assumptions, to be confirmed by the live run** (`tests/live_write.rs`). One: a `DELETE` by Graph does with a
//! folder in Deleted Items what Exchange says of a user's; if it only left it there, nothing would be lost
//! and the folder would come back at the next look. The other: such an address answers
//! `404` once the thing is in another folder. Microsoft documents the addresses and `dependsOn`, but not
//! that. If it is wrong, and the address finds the thing by its id wherever it is, the batch protects
//! nothing, and what is left is the look the caller made just before. That is why the caller has to look
//! first all the same, and why it says until when that look is good (`latest`).
//!
//! It is sent once ([`Repeat::Checked`]): turned away or late, it is not done, and the caller looks
//! again before it asks again.

use tokio::time::Instant;

use crate::batch::Part;
use crate::client::{GraphClient, Repeat};
use crate::error::{ErrorKind, GraphError};
use crate::folders::FolderId;
use crate::messages::MessageId;
use crate::tokens::AccessTokens;

/// `Prefer` for every request of the batch: nobody reads the answers.
const QUIET: &str = "IdType=\"ImmutableId\", return=minimal";
/// How many steps of a way are walked down again: with the thing itself and its deletion, a full batch.
/// Of a longer way, the steps nearest to the thing.
const MAX_STEPS: usize = crate::batch::MAX_PARTS - 2;

/// What became of something that was to be deleted for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erased {
    /// It is gone.
    Done,
    /// Nothing was deleted: it, or a folder above it, is not where it was seen, or not there at all.
    NotThere,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Deletes a message for good, if it is still where it was just seen: `way` is its folder, the folder
    /// that lies in, and so on up to the last one that matters. Ask for all of that right before; nothing
    /// is sent after `latest`.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; [`GraphError::CheckAgain`] when it was too late. It is sent once, and when the
    /// answer is lost it may have been done: look again, whatever the error.
    pub async fn delete_message_forever(
        &self,
        message: &MessageId,
        way: &[FolderId],
        latest: Instant,
    ) -> Result<Erased, GraphError> {
        self.erase("messages", message.as_str(), way, latest).await
    }

    /// Deletes an empty folder for good, if it is still where it was just seen: `way` is the folder it lies
    /// in, the one above that, and so on. That it is empty cannot be asked in the same batch, so look at
    /// that last, right before; mail that comes in even so goes with it, to where Outlook can recover it
    /// for a while.
    ///
    /// # Errors
    ///
    /// Like [`Self::delete_message_forever`].
    pub async fn delete_folder_forever(
        &self,
        folder: &FolderId,
        way: &[FolderId],
        latest: Instant,
    ) -> Result<Erased, GraphError> {
        self.erase("childFolders", folder.as_str(), way, latest)
            .await
    }

    async fn erase(
        &self,
        kind: &str,
        id: &str,
        way: &[FolderId],
        latest: Instant,
    ) -> Result<Erased, GraphError> {
        let Some(nearest) = way.first() else {
            return Err(GraphError::InvalidInput(
                "what is deleted for good has to be in a folder",
            ));
        };
        let part = |method, segments: &[&str], query: &str| Part {
            lane: id,
            method,
            url: format!(
                "{}{query}",
                self.inner
                    .config
                    .endpoint
                    .relative(&self.me(segments.iter().copied()))
            ),
            prefer: QUIET,
            body: None,
            repeat: Repeat::Checked,
        };
        let look = |parent: &FolderId, kind: &str, id: &str| {
            part(
                "GET",
                &["mailFolders", parent.as_str(), kind, id],
                "?$select=id",
            )
        };
        let steps = &way[..way.len().min(MAX_STEPS + 1)];
        let mut parts: Vec<Part<'_>> = steps
            .windows(2)
            .rev()
            .map(|step| look(&step[1], "childFolders", step[0].as_str()))
            .collect();
        parts.push(look(nearest, kind, id));
        let address = ["mailFolders", nearest.as_str(), kind, id, "permanentDelete"];
        parts.push(match kind {
            "messages" => part("POST", &address, ""),
            _ => part("DELETE", &address[..4], ""),
        });
        match self.in_turn(&parts, latest).await {
            Ok(()) => Ok(Erased::Done),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Erased::NotThere),
            Err(error) => Err(error),
        }
    }
}
