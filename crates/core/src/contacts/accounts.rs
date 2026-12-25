//! What is known of the accounts' contacts without asking anybody: whether they may be read, what can be kept there, and where.

use std::collections::BTreeMap;

use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_model::{
    Account, AccountId, AccountKind, ContactAbilities, ContactGroups, ContactPlaceId, Identity,
    Permissions, RemoteId,
};
use my_mail_provider::contacts::abilities;
use my_mail_store::{ContactPlace, OpenContact, Store, StoreError};

use super::view::{Access, Directory, Place};
use crate::accounts::manager::permission::state;
use crate::accounts::{Permission, PermissionState};

/// An account, as far as its contacts go.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Known {
    pub(super) account: AccountId,
    pub(super) access: Access,
    pub(super) is_asked_later: bool,
    pub(super) is_shown: bool,
    /// What can be done there; `None` without contacts.
    pub(super) can: Option<ContactAbilities>,
    pub(super) directory: Directory,
    pub(super) places: Vec<Book>,
}

/// An address book, with the name a call has for it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Book {
    pub(super) place: Place,
    pub(super) remote: RemoteId,
    /// It was read to its end once.
    pub(super) is_read: bool,
}

/// All of them, in the user's order.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Accounts(pub(super) Vec<Known>);

impl Accounts {
    /// Those of `there` only: the store knows the order, and `there` who has a mailbox.
    pub(super) async fn read(store: &Store, there: &[AccountId]) -> Result<Self, StoreError> {
        let accounts = store.accounts().await?;
        let said = store.contact_accounts().await?;
        let mut places: BTreeMap<AccountId, Vec<Book>> = BTreeMap::new();
        for place in store.contact_places().await? {
            places
                .entry(place.account)
                .or_default()
                .push(Book::from(place));
        }
        let mut all = Vec::with_capacity(there.len());
        for account in accounts.iter().filter(|one| there.contains(&one.id)) {
            let id = &account.id;
            let granted = match store.permissions(*id).await {
                Ok(granted) => granted,
                // It went a moment ago, and the hub hears of it.
                Err(StoreError::NotFound { .. }) => continue,
                Err(error) => return Err(error),
            };
            let has_server = matches!(account.identity, Identity::Mailbox(_))
                && store.dav_servers(*id).await?.contacts.is_some();
            let said = said.get(id).copied().unwrap_or_default();
            let mut own = places.remove(id).unwrap_or_default();
            own.sort_by_key(|book| (!book.place.is_main, book.place.id));
            let (access, can) = access(account, &granted, has_server);
            all.push(Known {
                account: *id,
                access,
                is_asked_later: said.is_asked_later,
                is_shown: said.is_shown,
                can,
                directory: directory(account, &granted, can.as_ref()),
                places: own,
            });
        }
        Ok(Self(all))
    }

    pub(super) fn get(&self, account: AccountId) -> Option<&Known> {
        self.0.iter().find(|known| known.account == account)
    }

    pub(super) fn book(&self, place: ContactPlaceId) -> Option<&Book> {
        let mut all = self.0.iter().flat_map(|known| &known.places);
        all.find(|book| book.place.id == place)
    }

    /// What the contacts of an account can keep.
    pub(super) fn can(&self, account: AccountId) -> Option<ContactAbilities> {
        self.get(account)?.can
    }

    /// The address books somebody new can be kept in, those of `account` first and in each account its main one.
    pub(super) fn open_books(&self, account: Option<AccountId>) -> Vec<(&Book, ContactAbilities)> {
        let own = |known: &&Known| known.is_shown && known.access == Access::Here;
        let mut accounts: Vec<&Known> = self.0.iter().filter(own).collect();
        accounts.sort_by_key(|known| Some(known.account) != account);
        let books = accounts.into_iter().filter_map(|known| {
            let can = known.can?;
            let open = known.places.iter().filter(|book| book.place.rights.add);
            Some(open.map(move |book| (book, can)))
        });
        books.flatten().collect()
    }

    /// The parts of a person whose account and address book are known.
    pub(super) fn known_parts<'a>(
        &'a self,
        parts: &'a [OpenContact],
    ) -> impl Iterator<Item = (&'a OpenContact, &'a Book, ContactAbilities)> {
        parts.iter().filter_map(|part| {
            let known = self.get(part.account)?;
            let book = known
                .places
                .iter()
                .find(|book| book.place.id == part.place)?;
            Some((part, book, known.can?))
        })
    }
}

impl Known {
    /// Whether a new group is a name on its people here, which is there as long as somebody has it.
    pub(super) fn names_groups(&self) -> bool {
        self.can
            .is_some_and(|can| can.groups == ContactGroups::Names)
    }
}

impl From<ContactPlace> for Book {
    fn from(place: ContactPlace) -> Self {
        Self {
            is_read: place.synced_at.is_some(),
            place: Place {
                id: place.id,
                account: place.account,
                name: place.record.name,
                is_main: place.record.is_main,
                rights: place.record.rights,
            },
            remote: place.record.id,
        }
    }
}

fn scopes(granted: &Permissions) -> GrantedScopes {
    GrantedScopes::new(&granted.to_line())
}

fn access(
    account: &Account,
    granted: &Permissions,
    has_server: bool,
) -> (Access, Option<ContactAbilities>) {
    let kind = account.kind();
    let is_needed = state(account, granted, Permission::Contacts) == PermissionState::Needed;
    match &account.identity {
        Identity::Mailbox(_) if has_server => (Access::Here, Some(abilities::at_server())),
        Identity::Mailbox(_) => (Access::None, None),
        _ if is_needed => (Access::Needed, None),
        Identity::Microsoft(_) => (Access::Here, Some(abilities::at_microsoft(kind))),
        Identity::Google(_) => {
            let in_company = kind == AccountKind::GoogleWorkspace;
            match abilities::at_google(&scopes(granted), in_company) {
                Some(can) => (Access::Here, Some(can)),
                None => (Access::None, None),
            }
        }
    }
}

/// The directory of an account whose contacts can be read. Its name is the part of the address everybody there has.
fn directory(
    account: &Account,
    granted: &Permissions,
    can: Option<&ContactAbilities>,
) -> Directory {
    let state = state(account, granted, Permission::Directory);
    if can.is_none() || state == PermissionState::NotOffered {
        return Directory::None;
    }
    Directory::Here {
        name: account.address.domain().to_owned(),
        needs_permission: state == PermissionState::Needed,
    }
}
