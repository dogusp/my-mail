//! The server's side of a search: whom to ask what, and the answers made into results.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{
    Account, AccountId, FlagStatus, Folder, FolderId, RemoteMessage, ServerId, Timestamp,
};
use my_mail_provider::{ErrorKind, Found, Placed, ProviderError, Search, SearchOn};
use my_mail_search::{Calendar, Facts, Filter, Places, Query, Term, admits, fold};
use my_mail_store::{Store, StoreError};

use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::{Problem, ProblemReason};

/// With more folders than this the whole mailbox is searched, in one request, and the others' mail is
/// left out here.
const MOST_FOLDERS: usize = 5;

/// How many parts of an answer are read one after the other while nothing in them is a result.
const MOST_IN_VAIN: usize = 3;

/// What the server is asked for a search.
pub(super) struct Plan {
    query: Query,
    calendar: Calendar,
    accounts: Vec<Account>,
    folders: Vec<Folder>,
    /// Which mailboxes, and where in them.
    targets: BTreeMap<AccountId, Where>,
    /// The accounts it is about whose server knows nothing of it.
    left_out: Vec<AccountId>,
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

/// A part of what one mailbox answered.
#[derive(Debug, Default)]
pub(super) struct Answer {
    pub(super) hits: Vec<Hit>,
    /// There is more that nobody can have.
    pub(super) cut: bool,
    /// What can still be asked for.
    pub(super) rest: Option<Rest>,
}

/// What a mailbox has not given yet.
#[derive(Debug, Clone)]
pub(super) struct Rest {
    /// Each place that has more, and where that begins.
    places: Vec<(Option<ServerId>, SearchOn)>,
    /// What was received after this has been given; `None` when the rest can be of any date.
    pub(super) reached: Option<Timestamp>,
}

#[cfg(test)]
impl Rest {
    /// Some rest, of any date.
    pub(super) const fn anywhere() -> Self {
        Self {
            places: Vec::new(),
            reached: None,
        }
    }
}

#[cfg(test)]
impl Plan {
    /// One that asks nobody anything.
    pub(super) fn empty() -> Self {
        let now = jiff::Timestamp::UNIX_EPOCH.to_zoned_datetime(jiff::tz::TimeZone::UTC);
        Self {
            query: Query::parse(""),
            calendar: Calendar::at(&now, my_mail_search::Weekday::Monday),
            accounts: Vec::new(),
            folders: Vec::new(),
            targets: BTreeMap::new(),
            left_out: Vec::new(),
        }
    }
}

/// Whether an account's server can be asked something.
pub(super) type CanAsk = Box<dyn Fn(AccountId, Search<'_>) -> bool + Send>;

impl Plan {
    /// What the server is asked for `query`; `None` when there is nothing to ask it, or nobody.
    pub(super) async fn new(
        store: &Store,
        query: Query,
        calendar: Calendar,
        can_ask: CanAsk,
    ) -> Result<Option<Arc<Self>>, StoreError> {
        let accounts = store.accounts().await?;
        let mut folders = Vec::new();
        for account in &accounts {
            folders.extend(store.folders(account.id).await?);
        }
        Ok(Self::of(query, calendar, accounts, folders, &can_ask).map(Arc::new))
    }

    fn of(
        query: Query,
        calendar: Calendar,
        accounts: Vec<Account>,
        folders: Vec<Folder>,
        can_ask: &dyn Fn(AccountId, Search<'_>) -> bool,
    ) -> Option<Self> {
        let places = Places {
            accounts: &accounts,
            folders: &folders,
        };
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
        let mut targets: BTreeMap<AccountId, Where> = accounts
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
        let search = Search {
            query: &query,
            places: &places,
            calendar: &calendar,
        };
        // A server that knows nothing of what is in it is not asked.
        let mut left_out = Vec::new();
        targets.retain(|id, _| {
            let can = can_ask(*id, search);
            if !can {
                left_out.push(*id);
            }
            can
        });
        (!targets.is_empty()).then_some(Self {
            query,
            calendar,
            accounts,
            folders,
            targets,
            left_out,
        })
    }

    /// The accounts that are asked.
    pub(super) fn accounts(&self) -> impl Iterator<Item = AccountId> {
        self.targets.keys().copied()
    }

    /// The accounts that would be asked if their server knew anything of the query.
    pub(super) fn left_out(&self) -> &[AccountId] {
        &self.left_out
    }

    /// The folder `id`, when it is known here.
    pub(super) fn folder(&self, id: Option<FolderId>) -> Option<&Folder> {
        let id = id?;
        self.folders.iter().find(|folder| folder.id == id)
    }

    /// Asks one account's server, from the beginning or for what is left. Nobody waits for it longer than `patience`.
    pub(super) async fn ask<M: Mailbox>(
        &self,
        clients: Clients<M>,
        account: AccountId,
        mailbox: M,
        after: Option<Rest>,
        patience: Duration,
    ) -> Result<Answer, Problem> {
        let request = self.request(&clients, account, &mailbox, after);
        match tokio::time::timeout(patience, request).await {
            Ok(answer) => answer.map_err(|error| problem(&error, &mailbox)),
            Err(_) => Err(Problem::slow()),
        }
    }

    async fn request<M: Mailbox>(
        &self,
        clients: &Clients<M>,
        account: AccountId,
        mailbox: &M,
        after: Option<Rest>,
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
        let mut asked: Vec<(Option<ServerId>, Option<SearchOn>)> = match after {
            Some(rest) => {
                let places = rest.places.into_iter();
                places.map(|(place, on)| (place, Some(on))).collect()
            }
            None => match self.targets.get(&account) {
                None => Vec::new(),
                Some(Where::Everywhere) => vec![(None, None)],
                Some(Where::Folders(folders)) => {
                    folders.iter().map(|id| (Some(id.clone()), None)).collect()
                }
            },
        };
        let mut answer = Answer::default();
        let mut known = HashSet::new();
        for _ in 0..MOST_IN_VAIN {
            let mut reached = Some(Timestamp::from_unix_millis(i64::MIN));
            let mut left = Vec::new();
            for (place, on) in std::mem::take(&mut asked) {
                let found = match client.search(search, place.as_ref(), on.as_ref()).await {
                    Ok(found) => found,
                    // It was deleted, and the sync has not heard of it yet: nothing is in it.
                    Err(error) if place.is_some() && error.kind() == ErrorKind::NotFound => {
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let Found {
                    messages,
                    is_cut,
                    next,
                    reached: until,
                } = found;
                answer.cut |= is_cut;
                let hits = messages
                    .into_iter()
                    .filter_map(|found| self.hit(account, found));
                answer
                    .hits
                    .extend(hits.filter(|hit| known.insert(hit.message.server_id.clone())));
                if let Some(next) = next {
                    left.push((place, next));
                    reached = reached.zip(until).map(|(one, other)| one.max(other));
                }
            }
            if left.is_empty() {
                answer.rest = None;
                break;
            }
            answer.rest = Some(Rest {
                places: left.clone(),
                reached,
            });
            if !answer.hits.is_empty() {
                break;
            }
            asked = left
                .into_iter()
                .map(|(place, on)| (place, Some(on)))
                .collect();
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
    use my_mail_search::{Kql, Weekday};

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
        // The first account's server is Microsoft's, the others know which mail is unread too.
        let can_ask = |id: AccountId, search: Search<'_>| {
            let is_state = |term: &Term| matches!(term, Term::Filter(Filter::Is(_)));
            Kql::new(search.query, search.places, search.calendar)
                .expression()
                .is_some()
                || (id != account(1, false).id
                    && search
                        .query
                        .items()
                        .iter()
                        .any(|item| is_state(item.term())))
        };
        Plan::of(Query::parse(text), calendar, accounts, folders, &can_ask)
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
        // Nothing any server's search knows.
        for text in ["", "from:", "in:inbox"] {
            assert_eq!(targets(text), of(&[]), "{text}");
        }
        // What the first one's search does not know is asked of the second alone, and that is said.
        assert_eq!(targets("is:unread"), of(&[(2, "all")]));
        let left_out = |text: &str| plan(text).map(|plan| plan.left_out().to_vec());
        assert_eq!(left_out("is:unread"), Some(vec![account(1, false).id]));
        assert_eq!(left_out("budget is:unread"), Some(Vec::new()));
        // Nor is it said of an account the search is not about.
        assert_eq!(left_out("is:unread account:user2"), Some(Vec::new()));
        assert_eq!(targets("is:unread account:user1"), of(&[]));
    }
}
