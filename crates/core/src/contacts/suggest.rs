//! Whom to write to, out of the contacts, while a name or an address is being typed. Only the store is asked: an organisation's directory
//! is offered as a line of its own, and searched when the user presses it ([`ContactsCommand::AskDirectory`](super::ContactsCommand)).

use std::collections::HashMap;
use std::sync::Arc;

use my_mail_model::{AccountId, ContactGroupId};
use my_mail_store::{Store, StoreError, SuggestedContact};

use super::accounts::Accounts;
use super::shown::members;
use super::view::{Directory, GroupAddress};

/// How often one wrote to an address, in ASCII lower case.
pub type Written = HashMap<String, u32>;

/// What the contacts have for what was typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Suggested {
    /// People and groups, the best first.
    pub contacts: Vec<SuggestedContact>,
    /// The directories that can be searched for it, in the order of the accounts.
    pub directories: Vec<SuggestedDirectory>,
}

/// An organisation whose directory can be searched. `Debug` shows no name.
#[derive(Clone, PartialEq, Eq)]
pub struct SuggestedDirectory {
    /// The account it belongs to.
    pub account: AccountId,
    /// The organisation, by the part of the account's address behind the `@`.
    pub name: String,
    /// The permission ([`Permission::Directory`](crate::Permission::Directory)) has to be asked for first.
    pub needs_permission: bool,
}

impl std::fmt::Debug for SuggestedDirectory {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SuggestedDirectory")
            .field("account", &self.account)
            .field("needs_permission", &self.needs_permission)
            .finish_non_exhaustive()
    }
}

/// Whom `text` may mean: at most `most` people and groups. `written` is how often one wrote to an address, in ASCII lower case; `order`
/// the accounts as the user has them.
///
/// # Errors
///
/// The read errors of [`Store::accounts`].
pub async fn suggest(
    store: &Store,
    text: &str,
    written: Arc<Written>,
    order: &[AccountId],
    most: usize,
) -> Result<Suggested, StoreError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Suggested::default());
    }
    let contacts = store
        .suggest_contacts(text.to_owned(), written, most)
        .await?;
    let accounts = Accounts::read(store, order).await?;
    let directories = accounts.0.into_iter().filter(|known| known.is_shown);
    let directories = directories.filter_map(|known| match known.directory {
        Directory::None => None,
        Directory::Here {
            name,
            needs_permission,
        } => Some(SuggestedDirectory {
            account: known.account,
            name,
            needs_permission,
        }),
    });
    Ok(Suggested {
        contacts,
        directories: directories.collect(),
    })
}

/// Whom mail to a group reaches now, each address once: for its chip in To, and when it is sent. `None` when it is not there any more.
///
/// # Errors
///
/// The read errors of [`Store::accounts`].
pub async fn people_of(
    store: &Store,
    group: ContactGroupId,
) -> Result<Option<Vec<GroupAddress>>, StoreError> {
    let Some(open) = store.open_contact_group(group).await? else {
        return Ok(None);
    };
    Ok(Some(members(store, &open).await?.0))
}
