//! The server's side of a search: whom to ask what, and the answers made into results.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use my_mail_model::{Account, AccountId, FlagStatus, Folder, FolderId, RemoteMessage, ServerId};
use my_mail_provider::{ErrorKind, Found, Placed, ProviderError, Search};
use my_mail_search::{Calendar, Facts, Filter, Kql, Places, Query, Term, admits, fold};
use my_mail_store::{Store, StoreError};

use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::{Problem, ProblemReason};

/// With more folders than this the whole mailbox is searched, in one request, and the others' mail is
/// left out here.
const MOST_FOLDERS: usize = 5;

/// What the server is asked for a search.
pub(super) struct Plan {
    query: Query,
    calendar: Calendar,
    accounts: Vec<Account>,
    folders: Vec<Folder>,
    /// Which mailboxes, and where in them.
    targets: BTreeMap<AccountId, Where>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Where {
    Everywhere,
    Folders(Vec<ServerId>),
}

/// A message the server found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hit {
    pub(super) account: AccountId,
    pub(super) message: RemoteMessage,
    pub(super) folder: Option<FolderId>,
}

/// What one mailbox answered.
#[derive(Debug, Default)]
pub(super) struct Answer {
    pub(super) hits: Vec<Hit>,
    /// There is more than it gives.
    pub(super) cut: bool,
}

impl Plan {
    /// What the server is asked for `query`; `None` when there is nothing to ask it, or nobody.
    pub(super) async fn new(
        store: &Store,
        query: Query,
        calendar: Calendar,
    ) -> Result<Option<Arc<Self>>, StoreError> {
        let accounts = store.accounts().await?;
        let mut folders = Vec::new();
        for account in &accounts {
            folders.extend(store.folders(account.id).await?);
        }
        Ok(Self::of(query, calendar, accounts, folders).map(Arc::new))
    }

    fn of(
        query: Query,
        calendar: Calendar,
        accounts: Vec<Account>,
        folders: Vec<Folder>,
    ) -> Option<Self> {
        let places = Places {
            accounts: &accounts,
            folders: &folders,
        };
        // With nothing in it that a server searches for, nobody is asked.
        Kql::new(&query, &places, &calendar).expression()?;
        let mut only: Option<HashSet<AccountId>> = None;
        let mut without = HashSet::new();
        let mut inside: Option<Vec<FolderId>> = None;
        for item in query.items() {
            match item.term() {
                Term::Filter(Filter::Account(name)) if !fold(name.as_str()).is_empty() => {
                    let named = places.accounts_named(name);
                    if item.is_excluded() {
                        without.extend(named);
                    } else {
                        only.get_or_insert_default().extend(named);
                    }
                }
                // What is not in a folder is known once the server has answered.
                Term::Filter(Filter::In(name))
                    if !item.is_excluded() && !fold(name.as_str()).is_empty() =>
                {
                    inside
                        .get_or_insert_default()
                        .extend(places.folders_named(name));
                }
                _ => {}
            }
        }
        let targets: BTreeMap<AccountId, Where> = accounts
            .iter()
            .filter(|account| !account.removal_pending)
            .map(|account| account.id)
            .filter(|id| only.as_ref().is_none_or(|only| only.contains(id)))
            .filter(|id| !without.contains(id))
            .filter_map(|id| {
                let Some(inside) = &inside else {
                    return Some((id, Where::Everywhere));
                };
                let named: Vec<ServerId> = folders
                    .iter()
                    .filter(|folder| folder.account == id && inside.contains(&folder.id))
                    .map(|folder| folder.server_id.clone())
                    .collect();
                match named.len() {
                    0 => None,
                    1..=MOST_FOLDERS => Some((id, Where::Folders(named))),
                    _ => Some((id, Where::Everywhere)),
                }
            })
            .collect();
        (!targets.is_empty()).then_some(Self {
            query,
            calendar,
            accounts,
            folders,
            targets,
        })
    }

    /// The accounts that are asked.
    pub(super) fn accounts(&self) -> impl Iterator<Item = AccountId> {
        self.targets.keys().copied()
    }

    /// The folder `id`, when it is known here.
    pub(super) fn folder(&self, id: Option<FolderId>) -> Option<&Folder> {
        let id = id?;
        self.folders.iter().find(|folder| folder.id == id)
    }

    /// Asks one account's server.
    pub(super) async fn ask<M: Mailbox>(
        &self,
        clients: Clients<M>,
        account: AccountId,
        mailbox: M,
    ) -> Result<Answer, Problem> {
        self.request(&clients, account, &mailbox)
            .await
            .map_err(|error| problem(&error, &mailbox))
    }

    async fn request<M: Mailbox>(
        &self,
        clients: &Clients<M>,
        account: AccountId,
        mailbox: &M,
    ) -> Result<Answer, ProviderError> {
        let client = clients.mailbox(account, mailbox)?;
        let places = Places {
            accounts: &self.accounts,
            folders: &self.folders,
        };
        let search = Search {
            query: &self.query,
            places: &places,
            calendar: &self.calendar,
        };
        let mut answer = Answer::default();
        let mut known = HashSet::new();
        let mut take = |found: Found, answer: &mut Answer| {
            answer.cut |= found.is_cut;
            for found in found.messages {
                if let Some(hit) = self.hit(account, found)
                    && known.insert(hit.message.server_id.clone())
                {
                    answer.hits.push(hit);
                }
            }
        };
        match self.targets.get(&account) {
            None => {}
            Some(Where::Everywhere) => {
                let found = client.search(search, None).await?;
                take(found, &mut answer);
            }
            Some(Where::Folders(folders)) => {
                for folder in folders {
                    match client.search(search, Some(folder)).await {
                        Ok(found) => take(found, &mut answer),
                        // It was deleted, and the sync has not heard of it yet: nothing is in it.
                        Err(error) if error.kind() == ErrorKind::NotFound => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(answer)
    }

    /// A message the server returned as a result; `None` when it is not one that was asked for.
    fn hit(&self, account: AccountId, found: Placed) -> Option<Hit> {
        let Placed { message, place, .. } = found;
        let folder = place.as_ref().and_then(|place| {
            self.folders
                .iter()
                .find(|folder| folder.account == account && place.is_in(folder))
                .map(|folder| folder.id)
        });
        let in_a_folder = self.query.items().iter().any(|item| {
            !item.is_excluded()
                && matches!(item.term(), Term::Filter(Filter::In(name)) if !fold(name.as_str()).is_empty())
        });
        if in_a_folder && folder.is_none() {
            return None;
        }
        let categories: Vec<&str> = message
            .categories
            .iter()
            .map(my_mail_model::CategoryName::as_str)
            .collect();
        let facts = Facts {
            received_at: message.received_at,
            read: message.read,
            flagged: message.flag == FlagStatus::Flagged,
            categories: &categories,
            size: message.size,
            folder,
        };
        let places = Places {
            accounts: &self.accounts,
            folders: &self.folders,
        };
        admits(&self.query, &facts, &places, &self.calendar).then_some(Hit {
            account,
            message,
            folder,
        })
    }
}

/// Why the server gave nothing. A sign-in it refuses is told to the account, which then asks for
/// another.
pub(super) fn problem<M: Mailbox>(error: &ProviderError, mailbox: &M) -> Problem {
    let problem = Problem::from_provider(error);
    if problem.reason == ProblemReason::SignInAgain {
        mailbox.refused(error.claims().map(str::to_owned));
    }
    tracing::debug!(reason = ?problem.reason, "the server's search failed");
    problem
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use my_mail_model::{
        AppRegistration, DisplayName, FolderName, FolderRole, IdentityKey, ObjectId, Timestamp,
    };
    use my_mail_search::Weekday;

    use super::*;

    fn account(number: u8, removal_pending: bool) -> Account {
        Account {
            id: format!("00000000-0000-4000-8000-00000000000{number}")
                .parse()
                .unwrap(),
            identity: IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: ObjectId::from_bytes([number; 16]).unwrap(),
            }
            .into(),
            address: format!("user{number}@example.com").parse().unwrap(),
            display_name: DisplayName::new(&format!("User {number}")),
            registration: AppRegistration::MyMail,
            access: my_mail_model::MailAccess::Graph,
            added_at: Timestamp::from_unix_millis(0),
            position: 0,
            removal_pending,
        }
    }

    fn folder(id: i64, account: u8, name: &str, role: FolderRole) -> Folder {
        Folder {
            id: FolderId::from_raw(id).unwrap(),
            account: self::account(account, false).id,
            server_id: format!("f{id}").parse().unwrap(),
            parent: None,
            name: FolderName::new(name),
            role,
            unread: 0,
            total: 0,
            hidden: false,
        }
    }

    fn plan(text: &str) -> Option<Plan> {
        let accounts = vec![account(1, false), account(2, false), account(3, true)];
        let mut folders = vec![
            folder(1, 1, "Inbox", FolderRole::Inbox),
            folder(2, 2, "Inbox", FolderRole::Inbox),
            folder(3, 1, "Projects", FolderRole::Regular),
            folder(4, 3, "Inbox", FolderRole::Inbox),
        ];
        folders
            .extend((10..16).map(|id| folder(id, 2, &format!("Team {id}"), FolderRole::Regular)));
        let now = date(2026, 12, 22).at(9, 0, 0, 0).in_tz("UTC").unwrap();
        let calendar = Calendar::at(&now, Weekday::Monday);
        Plan::of(Query::parse(text), calendar, accounts, folders)
    }

    /// The accounts by number, with the folders.
    fn targets(text: &str) -> Vec<(u8, String)> {
        let Some(plan) = plan(text) else {
            return Vec::new();
        };
        let numbers = (1..=3).filter_map(|number| {
            let folders = match plan.targets.get(&account(number, false).id)? {
                Where::Everywhere => "all".to_owned(),
                Where::Folders(folders) => folders
                    .iter()
                    .map(ServerId::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            Some((number, folders))
        });
        numbers.collect()
    }

    #[test]
    fn the_right_mailboxes_and_folders_are_asked() {
        let of = |list: &[(u8, &str)]| -> Vec<(u8, String)> {
            list.iter().map(|(n, f)| (*n, (*f).to_owned())).collect()
        };
        assert_eq!(targets("budget"), of(&[(1, "all"), (2, "all")]));
        assert_eq!(targets("budget in:inbox"), of(&[(1, "f1"), (2, "f2")]));
        assert_eq!(targets("budget in:projects"), of(&[(1, "f3")]));
        assert_eq!(
            targets("budget in:projects in:inbox"),
            of(&[(1, "f1 f3"), (2, "f2")])
        );
        assert_eq!(targets("budget in:team"), of(&[(2, "all")]));
        assert_eq!(targets("budget -in:inbox"), of(&[(1, "all"), (2, "all")]));
        assert_eq!(targets("budget account:user2"), of(&[(2, "all")]));
        assert_eq!(targets("budget -account:user2"), of(&[(1, "all")]));
        assert_eq!(targets("budget account:!"), of(&[(1, "all"), (2, "all")]));
        assert_eq!(targets("budget in:nowhere"), of(&[]));
        assert_eq!(targets("budget account:user3"), of(&[]));
        // Nothing the server's search knows.
        for text in ["", "is:unread", "from:", "in:inbox"] {
            assert_eq!(targets(text), of(&[]), "{text}");
        }
    }
}
