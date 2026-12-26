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
//! | [`people`] | Looking for the key of somebody else, and keeping what was found |
//! | [`known`] | Everybody whose key is here: the page "People's keys" and what is done on it |
//! | [`choose`] | Which key for whom, without asking anybody |
//! | [`view`] | Commands and events |

#![allow(clippy::doc_markdown, reason = "OpenPGP is a name")]

mod backup;
pub(crate) mod choose;
mod entries;
mod hub;
mod known;
mod locksmith;
mod own;
mod people;
#[cfg(test)]
mod tests;
mod view;
mod workshop;

use std::collections::BTreeSet;
use std::sync::Arc;

use my_mail_model::{AccountId, DraftId};
use my_mail_store::{KeyStore, StoreError};
use tokio::sync::{Mutex, mpsc, oneshot};

pub use view::{
    AskPassphrase, CompanyId, CompanyRow, DamagedFile, FileTrouble, KeyKind, KeyRef, KeyReminder,
    KeyRow, KeyStanding, KeyState, KeyTrouble, KeyWord, KeysCommand, KeysDone, KeysEvent, KeysPage,
    KeysTask, KeysWork, Looked, OfferedCompany, OfferedKey, OwnKeyId, PeoplePage, PersonKey,
    PersonRow, PersonState, key_kind_name, passphrase_trouble,
};
pub use workshop::{Easy, KeyFacts, KeyOver, KeyPlace, LeftOut, PlaceTrouble};
pub(crate) use {
    entries::NoStore,
    known::{Memory as PeopleMemory, certificate_ref, groups_of},
    locksmith::{
        Bench, For, Helper, NoKey, NoPassphrase, Opener, fingerprint, key_address, subkey,
    },
    own::{Keys, Listed, NotDone},
};

use crate::Event;
use crate::accounts::{Bus, ports::Vault};
use crate::driver::Work;
use crate::event::EventSink;
use entries::Entries;
use locksmith::Locksmith;

/// A made-up key and its form, for the tests of others.
#[cfg(test)]
pub(crate) fn made_up_key(no: u8) -> (my_mail_store::KeyRef, my_mail_store::KeyForm) {
    tests::made_up(no)
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    Command(KeysTask, KeysCommand),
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

    /// Forgets the words of the messages that the key named `key` opened, where they are kept to be found by.
    fn forget_words_of(&self, key: Vec<u8>) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// How many messages the key named `key` opened here.
    fn count_opened_with(
        &self,
        key: Vec<u8>,
    ) -> impl Future<Output = Result<u32, StoreError>> + Send;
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

    async fn count_opened_with(&self, key: Vec<u8>) -> Result<u32, StoreError> {
        self.messages_opened_with(key).await
    }

    async fn forget_words_of(&self, key: Vec<u8>) -> Result<(), StoreError> {
        self.forget_opened_texts_of(key).await
    }
}

/// What whoever keeps the drafts is told of a key.
pub(crate) enum ForDrafts {
    /// This one is to be removed: what is encrypted for it and is needed here is to be encrypted for another one first.
    Leave {
        key: OwnKeyId,
        /// The drafts and messages that wait to be sent that could be opened by nothing else, and would be lost. It is dropped when
        /// that can't be said.
        reply: oneshot::Sender<BTreeSet<DraftId>>,
    },
    /// It stays after all, and is used again.
    Stays,
}

/// What the hub works with.
pub(crate) struct Parts<V, H> {
    /// The keys, or why they can't be opened. Mail goes on without them.
    pub(crate) store: Result<KeyStore, StoreError>,
    pub(crate) vault: Arc<V>,
    /// The manager's lock of the credential store.
    pub(crate) writes: Arc<Mutex<()>>,
    pub(crate) holders: H,
    /// Whoever keeps the drafts. A key is removed only when there is an answer.
    pub(crate) drafts: mpsc::UnboundedSender<ForDrafts>,
    /// Where the desktop shows a folder.
    pub(crate) bus: Bus,
    pub(crate) events: EventSink,
}

/// The hub, and the way to it.
pub(crate) struct Opened<V> {
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    pub(crate) run: Work,
    /// The keys, if they could be opened, for whoever opens and writes protected mail.
    pub(crate) keys: Option<Keys<V, Helper>>,
}

/// Makes the hub.
pub(crate) fn open<V: Vault, H: Holders>(parts: Parts<V, H>) -> Opened<V> {
    let (inputs, receiver) = mpsc::unbounded_channel();
    let Parts {
        store,
        vault,
        writes,
        holders,
        drafts,
        bus,
        events,
    } = parts;
    let mut opened = None;
    let run: Work = match store {
        Ok(store) => {
            let entries = Entries::new(vault, writes);
            let smith = Locksmith::new(store.clone(), entries, Helper::installed());
            let keys = own::Keys::new(store, Arc::new(smith));
            opened = Some(keys.clone());
            Box::pin(hub::Hub::new(keys, holders, drafts, bus, events).run(receiver))
        }
        Err(error) => {
            tracing::error!(%error, "the keys could not be opened");
            Box::pin(hub::without_keys(error, receiver, events))
        }
    };
    Opened {
        inputs,
        run,
        keys: opened,
    }
}

/// Answers `command` in a core that has no mail: there are no keys.
pub(crate) fn answer_without_mail(command: &KeysCommand, events: &EventSink) {
    match command {
        KeysCommand::Open => events.emit(Event::Keys(KeysEvent::Page(KeysPage::default()))),
        KeysCommand::OpenPeople => {
            events.emit(Event::Keys(KeysEvent::People(PeoplePage::default())));
        }
        _ => {}
    }
}
