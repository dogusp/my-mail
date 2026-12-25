//! A Gmail mailbox behind the seam, through the Gmail API.
//!
//! - `labels`: Gmail's labels as my-mail's folders, categories and marks;
//! - `colours`: the colours of labels as my-mail's 25;
//! - `pages`: what is new in the mailbox, by its history, and by lists when that is gone;
//! - `listing`: the lists of a mailbox, read beside everything else;
//! - `meanwhile`: what happens while a mailbox is read for the first time;
//! - `cursor`: where a round stands, as text;
//! - `map`: messages as my-mail's types;
//! - `snoozed`: the label of snoozed messages, the one label my-mail makes for itself;
//! - `act`: the user's changes of messages and labels, and what became of them;
//! - `reading` and `skeleton`: a message's text and files;
//! - `putting`: old mail from an import;
//! - `search`: finding messages at Gmail;
//! - `tokens`: whatever gives the access tokens.
//!
//! **A mailbox of Gmail's has no folders.** A message has labels: some say where it is (Inbox, Sent, Drafts, Spam, Trash), two
//! say that it is unread and has a star, and the user's own are my-mail's categories. The six folders my-mail shows follow from the
//! first kind ([`Places::folder`](my_mail_model::Places::folder)); in none of them, a message is in All Mail alone.
//!
//! **What cannot be done here** is refused, and [`Capabilities::GMAIL`] says so beforehand: deleting for good, which needs a wider
//! permission, folders of one's own, Focused and Other, and the days of a flag.
//!
//! **What is kept in memory only saves work.** A round goes on from its cursor in the store; what the memory had for it is read
//! again when it is lost.

mod act;
mod colours;
mod cursor;
mod labels;
mod listing;
mod map;
mod meanwhile;
mod pages;
mod putting;
mod reading;
mod replies;
mod rules;
mod search;
mod skeleton;
mod snoozed;
mod tokens;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use my_mail_gmail::{ErrorKind, GmailClient, GmailError, LabelId, MessageId};
use my_mail_model::{Capabilities, EmailAddress, ServerId};

use crate::error::ProviderError;
use crate::sync::{NewsError, Placed};

pub(crate) use act::change_sender;
pub use labels::ListedLabels;
pub(crate) use labels::folder_changes;
pub use snoozed::AsOwnClient;
pub(crate) use snoozed::names as snoozed_names;
pub use tokens::AnyTokens;

use labels::Labels;
use listing::Listing;
use meanwhile::Meanwhile;
use pages::Reading;

pub(crate) use rules::obstacles;
pub use rules::{FilterDraft, FilterLock, FilterObstacle, FilterOutcome, FilterRule};
pub(crate) use search::SearchRest;

/// How errors and the log name the server.
pub(crate) const NAME: &str = "Gmail";

/// The mailbox of one account at Gmail. Cheap to clone: every clone has the same connections, limits and memory.
#[derive(Clone)]
pub struct GmailMailbox {
    client: GmailClient<AnyTokens>,
    known: Arc<Mutex<Known>>,
    /// How long a page waits for the lists before it says what else is new.
    wait: Duration,
}

/// Well within the half minute after which new mail is looked for.
const WAIT: Duration = Duration::from_secs(5);

/// What was learned since my-mail started.
#[derive(Default)]
struct Known {
    labels: Option<Arc<Labels>>,
    /// Our label for snoozed messages, as the store has noted it.
    snoozed: Option<LabelId>,
    /// The labels there were before one for snoozed messages was asked for, when no answer to that came.
    before_snoozed: Option<BTreeSet<LabelId>>,
    /// The round under way.
    reading: Option<Reading>,
    /// Its lists, while they are read.
    listing: Option<Listing>,
    meanwhile: Meanwhile,
}

impl fmt::Debug for GmailMailbox {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GmailMailbox")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl GmailMailbox {
    /// The mailbox behind `client`.
    #[must_use]
    pub fn new(client: GmailClient<AnyTokens>) -> Self {
        Self {
            client,
            known: Arc::default(),
            wait: WAIT,
        }
    }

    /// The client, for what only Gmail has.
    #[must_use]
    pub const fn client(&self) -> &GmailClient<AnyTokens> {
        &self.client
    }

    /// The same mailbox for work nobody waits for: it leaves a part of what Gmail allows to the user.
    #[must_use]
    pub(crate) fn in_background(&self) -> Self {
        Self {
            client: self.client.in_background(),
            known: Arc::clone(&self.known),
            wait: self.wait,
        }
    }

    /// What the mailbox can do.
    #[must_use]
    pub const fn capabilities(&self) -> Capabilities {
        Capabilities::GMAIL
    }

    /// Never held while something is waited for.
    fn known(&self) -> MutexGuard<'_, Known> {
        // Every change leaves it whole, also if a thread panicked.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The labels as they are now.
    async fn labels_now(&self) -> Result<Arc<Labels>, ProviderError> {
        let found = self.client.labels().await?;
        let mut known = self.known();
        let labels = Arc::new(Labels::new(found, known.snoozed.as_ref()));
        known.labels = Some(Arc::clone(&labels));
        Ok(labels)
    }

    /// The labels as they were last seen, or as they are when nobody looked yet.
    async fn labels(&self) -> Result<Arc<Labels>, ProviderError> {
        let known = self.known().labels.clone();
        match known {
            Some(labels) => Ok(labels),
            None => self.labels_now().await,
        }
    }

    /// The labels, among which are all those of `messages` that Gmail has: one may have been made since they were last seen.
    async fn labels_of<'a>(
        &self,
        messages: impl Iterator<Item = &'a my_mail_gmail::Message>,
    ) -> Result<Arc<Labels>, ProviderError> {
        let labels = self.labels().await?;
        let mut all = messages.flat_map(|message| &message.labels);
        if all.all(|label| labels.knows(label)) {
            return Ok(labels);
        }
        self.labels_now().await
    }

    /// One message as it is now; `None` when it is gone.
    ///
    /// # Errors
    ///
    /// Any [`NewsError`].
    pub async fn message(&self, id: &ServerId) -> Result<Option<Placed>, NewsError> {
        let Some(id) = message_id(id) else {
            // No message of Gmail's ever had it.
            return Ok(None);
        };
        let found = self
            .client
            .in_background()
            .message_summaries(&[id])
            .await
            .map_err(of_item)?
            .pop()
            .flatten();
        let Some(message) = found else {
            return Ok(None);
        };
        let labels = self.labels_of(std::iter::once(&message)).await?;
        Ok(map::placed(&message, &labels))
    }

    /// The addresses the user may send from. Without the permission for the settings it is the account's own.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn addresses(&self) -> Result<Vec<EmailAddress>, ProviderError> {
        match self.client.send_as().await {
            Ok(all) => Ok(all
                .into_iter()
                .filter(|one| one.is_usable)
                .map(|one| one.address)
                .collect()),
            Err(GmailError::PermissionMissing(_)) => Ok(vec![self.client.profile().await?.address]),
            Err(error) => Err(error.into()),
        }
    }
}

/// An id of the store as Gmail's; `None` when it cannot be one.
fn message_id(id: &ServerId) -> Option<MessageId> {
    MessageId::new(id.as_str())
}

/// Whether the failure to get one message is of that one alone, and says nothing about the account or the connection.
fn is_of_one_item(error: &GmailError) -> bool {
    match error.kind() {
        // One that says when to come back speaks for the whole mailbox.
        ErrorKind::ServiceUnavailable => error.retry_after().is_none(),
        ErrorKind::AccessDenied => true,
        ErrorKind::Other => matches!(
            error,
            GmailError::Rejected(_) | GmailError::Decode(_) | GmailError::UnexpectedResponse { .. }
        ),
        _ => false,
    }
}

fn of_item(error: GmailError) -> NewsError {
    if is_of_one_item(&error) {
        NewsError::Item(error.into())
    } else {
        error.into()
    }
}

#[cfg(test)]
#[path = "tests/mod.rs"]
pub(crate) mod tests;
