//! The lists of a mailbox, read beside everything else.
//!
//! Those of a very large mailbox take minutes. So they are read by a task of their own, and a page of what is new waits for them only a
//! moment. The task ends with the mailbox it is of.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_gmail::{GmailClient, GmailError, HistoryId, LabelId};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::labels::Labels;
use super::pages::{Lists, in_order};
use super::{AnyTokens, NAME};
use crate::error::ProviderError;

type Outcome = Result<Lists, ProviderError>;

/// Lists that are being read.
pub(super) struct Listing {
    /// The history's number at the beginning of their round.
    since: HistoryId,
    task: JoinHandle<()>,
    outcome: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    outcome: Mutex<Option<Outcome>>,
    is_there: Notify,
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Listing {
    /// Begins to read the lists for the round that began at `since`. The task knows the client alone, so that nothing it holds keeps it.
    /// `snoozed` is our label for snoozed messages.
    pub(super) fn begin(
        client: GmailClient<AnyTokens>,
        since: HistoryId,
        snoozed: Option<LabelId>,
    ) -> Self {
        let outcome = Arc::<Shared>::default();
        let shared = Arc::clone(&outcome);
        let task = tokio::spawn(async move {
            let lists = read(&client, snoozed.as_ref()).await;
            *shared
                .outcome
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(lists);
            shared.is_there.notify_one();
        });
        Self {
            since,
            task,
            outcome,
        }
    }

    /// Whether they are of the round that began at `since`.
    pub(super) fn is_of(&self, since: HistoryId) -> bool {
        self.since == since
    }

    /// Waits for them, and for no longer than `wait`. Whoever gives up waiting loses nothing.
    pub(super) fn waiting(&self, wait: Duration) -> impl Future<Output = ()> + Send + use<> {
        let shared = Arc::clone(&self.outcome);
        async move {
            // Too late is as good as in time: what is there is looked at.
            let _ = tokio::time::timeout(wait, shared.is_there.notified()).await;
        }
    }

    /// What came of it, once, when it is over.
    pub(super) fn take(&self) -> Option<Outcome> {
        let is_over = self.task.is_finished();
        let outcome = self
            .outcome
            .outcome
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // A task that ended without a word is begun anew with the round.
        outcome.or_else(|| is_over.then_some(Err(ProviderError::StartOver(NAME))))
    }
}

/// `snoozed` is our label for snoozed messages.
async fn read(client: &GmailClient<AnyTokens>, snoozed: Option<&LabelId>) -> Outcome {
    let client = client.in_background();
    let labels = Labels::new(client.labels().await?, snoozed);
    let inventory = match client.inventory(&labels.that_count(), None).await {
        // A label went meanwhile: once more without it.
        Err(GmailError::NotFound(_) | GmailError::Rejected(_)) => {
            let labels = Labels::new(client.labels().await?, snoozed);
            client.inventory(&labels.that_count(), None).await
        }
        inventory => inventory,
    }?;
    if !inventory.is_complete() {
        tracing::info!("the mailbox did not rest while it was listed; it is listed again later");
    }
    Ok(Lists {
        is_complete: inventory.is_complete(),
        messages: in_order(inventory.into_messages()),
    })
}
