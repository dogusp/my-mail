//! Keys for signed and encrypted mail: our own, what is done with them, and what the user is told about them.
//!
//! | Module | Owns |
//! | --- | --- |
//! | [`hub`] | The one task that takes the commands, looks after what is unfinished, renews, and reminds |
//! | [`own`] | Making, bringing in, backing up, renewing, removing: the order in which nothing is lost |
//! | [`locksmith`] | The helper and the passphrases. **Nobody else has either** |
//! | [`entries`] | The passphrases in the credential store |
//! | [`workshop`] | What can be done with a private key |
//! | [`backup`] | The file of a backup |
//! | [`choose`] | Which key for whom, without asking anybody |
//! | [`view`] | Commands and events |

#![allow(clippy::doc_markdown, reason = "OpenPGP is a name")]

mod backup;
pub(crate) mod choose;
mod entries;
mod hub;
mod locksmith;
mod own;
#[cfg(test)]
mod tests;
mod view;
mod workshop;

use std::sync::Arc;

use my_mail_model::AccountId;
use my_mail_store::{KeyStore, StoreError};
use tokio::sync::{Mutex, mpsc, oneshot};

pub use view::{
    AskPassphrase, FileTrouble, KeyReminder, KeyRow, KeyState, KeyTrouble, KeysCommand, KeysDone,
    KeysEvent, KeysPage, KeysWork, OwnKeyId, key_kind_name,
};
pub use workshop::{Easy, KeyFacts, LeftOut};
pub(crate) use {
    entries::NoStore,
    locksmith::{NoKey, NoPassphrase},
};

use crate::Event;
use crate::accounts::ports::Vault;
use crate::driver::Work;
use crate::event::EventSink;
use entries::Entries;
use locksmith::{Helper, Locksmith};

/// A made-up key and its form, for the tests of others.
#[cfg(test)]
pub(crate) fn made_up_key(no: u8) -> (my_mail_store::KeyRef, my_mail_store::KeyForm) {
    tests::made_up(no)
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    Command(KeysCommand),
    /// Stop. Whatever is under way ends where it is: every step of it leaves one whole key.
    Shutdown(oneshot::Sender<()>),
}

/// An account, as far as keys go by it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Holder {
    pub(crate) account: AccountId,
    pub(crate) name: String,
    pub(crate) address: String,
}

/// Who has an account here now.
pub(crate) trait Holders: Send + Sync + 'static {
    fn all(&self) -> impl Future<Output = Vec<Holder>> + Send;
}

impl Holders for my_mail_store::Store {
    async fn all(&self) -> Vec<Holder> {
        let accounts = match self.accounts().await {
            Ok(accounts) => accounts,
            Err(error) => {
                tracing::warn!(%error, "the accounts could not be read for their keys");
                return Vec::new();
            }
        };
        let is_here = |account: &my_mail_model::Account| !account.removal_pending;
        let holder = |account: my_mail_model::Account| Holder {
            account: account.id,
            name: account.display_name.as_str().to_owned(),
            address: account.address.as_str().to_owned(),
        };
        accounts.into_iter().filter(is_here).map(holder).collect()
    }
}

/// What the hub works with.
pub(crate) struct Parts<V, H> {
    /// The keys, or why they can't be opened. Mail goes on without them.
    pub(crate) store: Result<KeyStore, StoreError>,
    pub(crate) vault: Arc<V>,
    /// The manager's lock of the credential store.
    pub(crate) writes: Arc<Mutex<()>>,
    pub(crate) holders: H,
    pub(crate) events: EventSink,
}

/// The hub, and the way to it.
pub(crate) struct Opened {
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    pub(crate) run: Work,
}

/// Makes the hub.
pub(crate) fn open<V: Vault, H: Holders>(parts: Parts<V, H>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    let Parts {
        store,
        vault,
        writes,
        holders,
        events,
    } = parts;
    let run: Work = match store {
        Ok(store) => {
            let entries = Entries::new(vault, writes);
            let smith = Locksmith::new(store.clone(), entries, Helper::installed());
            let keys = own::Keys::new(store, Arc::new(smith));
            Box::pin(hub::Hub::new(keys, holders, events).run(receiver))
        }
        Err(error) => {
            tracing::error!(%error, "the keys could not be opened");
            Box::pin(hub::without_keys(error, receiver, events))
        }
    };
    Opened { inputs, run }
}

/// Answers `command` in a core that has no mail: there are no keys.
pub(crate) fn answer_without_mail(command: &KeysCommand, events: &EventSink) {
    if *command == KeysCommand::Open {
        events.emit(Event::Keys(KeysEvent::Page(KeysPage::default())));
    }
}
