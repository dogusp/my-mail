//! What the main window's objects know of the accounts and their folders: the core's events put
//! together. Each object keeps its own, so none has to wait for another.

use std::collections::HashMap;

use my_mail_core::{
    AccountCategories, AccountFolders, AccountId, AccountKind, AccountSummary, ActionEvent,
    Activity, Category, Event, Favourites, FolderId, FolderRole, FolderRow, LabelId, ListScope,
    MailEvent, ProblemKind, Provider, SyncStatus, Tags,
};

use super::writing_text::AtServer;

/// The accounts, their folders and how their sync stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MailData {
    accounts: Vec<AccountSummary>,
    trees: HashMap<AccountId, AccountFolders>,
    favourites: Option<Favourites>,
    categories: HashMap<AccountId, AccountCategories>,
    syncs: HashMap<AccountId, SyncStatus>,
}

impl MailData {
    /// Takes in `event`; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        match event {
            Event::Accounts(accounts) => {
                self.accounts.clone_from(accounts);
                // An account that left has no event of its own.
                let here = |id: &AccountId| accounts.iter().any(|account| account.id == *id);
                self.trees.retain(|id, _| here(id));
                self.categories.retain(|id, _| here(id));
                self.syncs.retain(|id, _| here(id));
            }
            Event::Mail(MailEvent::Folders(tree)) => {
                self.trees.insert(tree.account, tree.clone());
            }
            Event::Mail(MailEvent::Favourites(favourites)) => {
                self.favourites = Some(favourites.clone());
            }
            Event::Mail(MailEvent::Did(ActionEvent::Categories(list))) => {
                self.categories.insert(list.account, list.clone());
            }
            Event::Mail(MailEvent::Sync(sync)) => {
                self.syncs.insert(sync.account, sync.status.clone());
            }
            _ => return false,
        }
        true
    }

    /// The accounts, in the user's order.
    pub(crate) fn accounts(&self) -> &[AccountSummary] {
        &self.accounts
    }

    pub(crate) fn account(&self, id: AccountId) -> Option<&AccountSummary> {
        self.accounts.iter().find(|account| account.id == id)
    }

    /// The accounts alone, with whether each has to sign in again: for what shows their names and none of their folders.
    pub(crate) fn names(&self) -> Self {
        let named = |account: &AccountSummary| AccountSummary {
            needs_sign_in: self.needs_sign_in(account.id),
            ..account.clone()
        };
        Self {
            accounts: self.accounts.iter().map(named).collect(),
            ..Self::default()
        }
    }

    /// Whether an account has labels in place of categories.
    pub(crate) fn has_labels(&self, id: AccountId) -> bool {
        self.categories
            .get(&id)
            .is_some_and(|told| told.tags == Tags::Labels)
    }

    /// Whether mail of a list is sorted into Focused and Other: at a server that does so, unless the user switched it off. In All
    /// inboxes one such account is enough; the mail of the others stands under Focused.
    pub(crate) fn sorts_focused(&self, scope: ListScope) -> bool {
        match self.account_of(scope) {
            Some(account) => self.account_sorts(account),
            None => self.trees.values().any(|tree| tree.sorts_focused),
        }
    }

    /// The same of one account.
    pub(crate) fn account_sorts(&self, id: AccountId) -> bool {
        self.trees.get(&id).is_some_and(|tree| tree.sorts_focused)
    }

    /// An account's categories, or its labels.
    pub(crate) fn categories(&self, id: AccountId) -> &[Category] {
        self.categories
            .get(&id)
            .map_or(&[], |told| told.categories.as_slice())
    }

    /// They as the core told them last.
    pub(crate) fn told_categories(&self, id: AccountId) -> Option<&AccountCategories> {
        self.categories.get(&id)
    }

    /// A label, or a category, with its account.
    pub(crate) fn label(&self, id: LabelId) -> Option<(AccountId, &Category)> {
        self.categories.values().find_map(|told| {
            Some((
                told.account,
                told.categories.iter().find(|one| one.id == id)?,
            ))
        })
    }

    /// The account a list is of; `None` for one of all accounts.
    pub(crate) fn account_of(&self, scope: ListScope) -> Option<AccountId> {
        match scope {
            ListScope::Folder(id) => self.folder(id).map(|(account, _)| account),
            ListScope::Label(id) => self.label(id).map(|(account, _)| account),
            ListScope::AllInboxes | ListScope::Flagged | ListScope::Drafts => None,
        }
    }

    /// What a list is called; empty as long as nobody knows it.
    pub(crate) fn name_of(&self, scope: ListScope) -> &str {
        match scope {
            ListScope::AllInboxes => "All inboxes",
            ListScope::Flagged => "Flagged",
            ListScope::Drafts => "Drafts",
            ListScope::Label(id) => self.label(id).map_or("", |(_, label)| label.name.as_str()),
            ListScope::Folder(id) => self
                .folder(id)
                .map_or("", |(_, folder)| folder.name.as_str()),
        }
    }

    /// An account's folders; `None` before the core has told them.
    pub(crate) fn tree(&self, id: AccountId) -> Option<&AccountFolders> {
        self.trees.get(&id)
    }

    /// Whether anything in an account's folders is unread.
    pub(crate) fn has_unread(&self, id: AccountId) -> bool {
        self.tree(id)
            .is_some_and(|tree| tree.rows.iter().any(|folder| folder.unread > 0))
    }

    pub(crate) fn favourites(&self) -> Option<&Favourites> {
        self.favourites.as_ref()
    }

    pub(crate) fn sync(&self, id: AccountId) -> Option<&SyncStatus> {
        self.syncs.get(&id)
    }

    /// A folder with its account.
    pub(crate) fn folder(&self, id: FolderId) -> Option<(AccountId, &FolderRow)> {
        self.trees
            .values()
            .find_map(|tree| Some((tree.account, tree.rows.iter().find(|row| row.id == id)?)))
    }

    /// Whether a folder is Deleted Items or lies in it, at any depth.
    pub(crate) fn is_in_bin(&self, id: FolderId) -> bool {
        self.trees.values().any(|tree| {
            let Some(at) = tree.rows.iter().position(|row| row.id == id) else {
                return false;
            };
            // The folders above it stand before it, each less deep than the one before.
            let mut depth = usize::MAX;
            tree.rows[..=at].iter().rev().any(|row| {
                let is_above = row.depth < depth;
                if is_above {
                    depth = row.depth;
                }
                is_above && row.role == FolderRole::DeletedItems
            })
        })
    }

    /// An account's Inbox.
    pub(crate) fn inbox(&self, account: AccountId) -> Option<&FolderRow> {
        self.trees
            .get(&account)?
            .rows
            .iter()
            .find(|row| row.role == FolderRole::Inbox)
    }

    /// Whether the account has to sign in again. The accounts' list and the sync say it at slightly
    /// different times; either is enough.
    pub(crate) fn needs_sign_in(&self, id: AccountId) -> bool {
        self.account(id)
            .is_some_and(|account| account.needs_sign_in)
            || self
                .sync(id)
                .is_some_and(|sync| sync.activity == Activity::NeedsSignIn)
    }

    /// Whether the account signs in with a password that my-mail keeps: a new one has to be typed, and nothing opens in the
    /// browser.
    pub(crate) fn has_password(&self, id: AccountId) -> bool {
        self.account(id)
            .is_some_and(|account| account.server.is_some())
    }

    /// Whose password it is: "iCloud", or the account's address when more than one is there.
    fn place(&self, id: AccountId) -> &str {
        let Some(account) = self.account(id) else {
            return "";
        };
        let provider = account.provider();
        let there = self
            .accounts
            .iter()
            .filter(|one| one.provider() == provider);
        match provider {
            Some(provider) if there.count() == 1 => provider.name(),
            _ => &account.address,
        }
    }

    /// "Work needs you to sign in again", or "iCloud needs a new password" (DESIGN §3.35).
    pub(crate) fn needs_words(&self, id: AccountId) -> String {
        if self.has_password(id) {
            format!("{} needs a new password", self.place(id))
        } else {
            format!("{} needs you to sign in again", self.name(id))
        }
    }

    /// For the words of mail that leaves from it: `None` for an account at Microsoft, whose words are the usual ones.
    pub(crate) fn at_server(&self, id: AccountId) -> Option<AtServer> {
        let account = self
            .account(id)
            .filter(|account| !account.kind.is_microsoft())?;
        // Google's own interface names no server.
        let is_google = account.server.is_none() || account.provider() == Some(Provider::Google);
        let place = match account.provider() {
            _ if is_google => Provider::Google.name(),
            Some(provider) => provider.name(),
            None => "the mail server",
        };
        Some(AtServer {
            place: place.to_owned(),
            needs: self.needs_words(id),
            // Only Gmail promises it; every other server is asked no more than whether the mail is there.
            keeps_copy: is_google,
            has_password: account.server.is_some(),
        })
    }

    /// The bar for an account whose server leads into the network this computer is in (DESIGN §3.34), and whether its servers can be
    /// changed: one that my-mail knows is on the internet, so there is nothing to allow.
    pub(crate) fn server_in_network(&self, id: AccountId) -> Option<(String, bool)> {
        let Activity::Problem {
            kind: ProblemKind::PrivateServer,
            ..
        } = self.sync(id)?.activity
        else {
            return None;
        };
        let account = self.account(id)?;
        let provider = account.provider();
        let begin = match (provider, account.server.as_deref()) {
            (Some(provider), _) => format!("{}'s server leads", provider.name()),
            (None, Some(server)) => format!("{server} now leads"),
            (None, None) => format!("The server of {} now leads", self.name(id)),
        };
        let words = format!(
            "{begin} into the network you are in. my-mail tries again by itself. No password was sent."
        );
        Some((words, provider.is_none() && account.server.is_some()))
    }

    /// The button beside it.
    pub(crate) fn sign_in_word(&self, id: AccountId) -> &'static str {
        if self.has_password(id) {
            "Enter password"
        } else {
            "Sign in again"
        }
    }

    /// The accounts whose password works no longer since `before`.
    pub(crate) fn newly_refused(&self, before: &[AccountId]) -> Vec<AccountId> {
        let refused = self.refused_passwords();
        refused
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect()
    }

    /// The accounts whose password works no longer.
    pub(crate) fn refused_passwords(&self) -> Vec<AccountId> {
        let ids = self.accounts.iter().map(|account| account.id);
        ids.filter(|id| self.has_password(*id) && self.needs_sign_in(*id))
            .collect()
    }

    /// Who didn't answer, at the start of a sentence: "Microsoft", "iCloud", "mail.example.org", or "The server". Where nobody knows
    /// which account it was about, it is the one that all of them share.
    pub(crate) fn server_name(&self, account: Option<AccountId>) -> &str {
        let id = match (account, self.accounts()) {
            (Some(id), _) => id,
            (None, [one]) => one.id,
            (None, all) => {
                let all: Vec<_> = all.iter().map(|one| one.id).collect();
                return self.company(&all);
            }
        };
        let Some(account) = self.account(id) else {
            return SERVER;
        };
        self.whose_servers(&[id])
            .or_else(|| account.provider().map(my_mail_core::Provider::name))
            .or(account.server.as_deref())
            .unwrap_or(SERVER)
    }

    /// The same for their calendars and contacts, which can be at another server than the mail: only a company is named.
    pub(crate) fn company(&self, accounts: &[AccountId]) -> &'static str {
        self.whose_servers(accounts).unwrap_or(SERVER)
    }

    /// Whether what is put on messages there are Outlook's categories, neither labels nor the keywords of a mail server.
    pub(crate) fn has_outlook_categories(&self, id: AccountId) -> bool {
        let told = self.categories.get(&id);
        told.is_none_or(|told| told.tags == Tags::Categories)
            && self.account(id).is_some_and(|one| one.kind.is_microsoft())
    }

    /// Whose servers the mail of these accounts is at, when all of it is at one company's that has a name in the interface.
    pub(crate) fn whose_servers(&self, accounts: &[AccountId]) -> Option<&'static str> {
        let is_google =
            |kind: AccountKind| matches!(kind, AccountKind::Gmail | AccountKind::GoogleWorkspace);
        let mut kinds = accounts
            .iter()
            .filter_map(|id| self.account(*id))
            .map(|account| account.kind);
        if kinds.clone().next().is_none() {
            None
        } else if kinds.clone().all(AccountKind::is_microsoft) {
            Some("Microsoft")
        } else {
            kinds.all(is_google).then_some("Google")
        }
    }

    /// What an account is called in the main window: "Work" or "Personal", or its address when
    /// there is more than one of its kind.
    pub(crate) fn name(&self, id: AccountId) -> &str {
        let Some(account) = self.account(id) else {
            return "";
        };
        let same = |other: &&AccountSummary| other.kind.word() == account.kind.word();
        match account.kind.word() {
            Some(word) if self.accounts.iter().filter(same).count() == 1 => word,
            _ => &account.address,
        }
    }
}

/// Whose service it is: "Microsoft 365", "Gmail"; "Mail server" for any other.
pub(crate) fn provider(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Personal => "Outlook.com",
        AccountKind::WorkOrSchool => "Microsoft 365",
        AccountKind::Gmail => "Gmail",
        AccountKind::GoogleWorkspace => "Google Workspace",
        AccountKind::MailServer => "Mail server",
    }
}

/// A server that has no name, at the start of a sentence.
pub(crate) const SERVER: &str = "The server";

/// The name of a server inside a sentence.
pub(crate) fn inside(server: &str) -> &str {
    if server == SERVER {
        "the server"
    } else {
        server
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use my_mail_core::{AccountSync, FavouriteCounts, FolderName};

    use super::*;

    pub(crate) fn label(id: i64, name: &str, shown: bool) -> Category {
        Category {
            id: LabelId::from_raw(id).expect("an id"),
            name: my_mail_core::CategoryName::new(name).expect("a name"),
            colour: my_mail_core::CategoryColour::NONE,
            messages: 48,
            unread: 0,
            shown,
        }
    }

    /// The core told these labels of `account`.
    pub(crate) fn labels_of(account: AccountId, categories: Vec<Category>) -> Event {
        let told = AccountCategories {
            account,
            tags: Tags::Labels,
            categories,
        };
        Event::Mail(MailEvent::Did(ActionEvent::Categories(told)))
    }

    pub(crate) fn account(kind: AccountKind, address: &str) -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: "Alex Morgan".to_owned(),
            address: address.to_owned(),
            initials: "AM".to_owned(),
            kind,
            server: None,
            own_registration: false,
            needs_sign_in: false,
        }
    }

    #[test]
    fn whoever_did_not_answer_is_named() {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let gmail = account(AccountKind::Gmail, "alex.morgan@example.net");
        let at = |host: &str| AccountSummary {
            server: Some(host.to_owned()),
            ..account(AccountKind::MailServer, "club@example.org")
        };
        let (icloud, club) = (at("imap.mail.me.com"), at("mail.example.org"));
        let nameless = account(AccountKind::MailServer, "old@example.org");
        let data = |accounts: &[&AccountSummary]| {
            let mut data = MailData::default();
            let accounts = accounts.iter().map(|one| (*one).clone()).collect();
            data.apply(&Event::Accounts(accounts));
            data
        };
        let all = data(&[&work, &home, &gmail, &icloud, &club, &nameless]);
        for (one, name, calendar) in [
            (&work, "Microsoft", "Microsoft"),
            (&home, "Microsoft", "Microsoft"),
            (&gmail, "Google", "Google"),
            (&icloud, "iCloud", "The server"),
            (&club, "mail.example.org", "The server"),
            (&nameless, "The server", "The server"),
        ] {
            assert_eq!(all.server_name(Some(one.id)), name);
            assert_eq!(all.company(&[one.id]), calendar);
        }
        // An account that left, and one that nobody knows.
        assert_eq!(all.server_name(Some(AccountId::random())), "The server");
        assert_eq!(all.server_name(None), "The server");
        assert_eq!(data(&[&work, &home]).server_name(None), "Microsoft");
        assert_eq!(data(&[&club]).server_name(None), "mail.example.org");
        assert_eq!(MailData::default().server_name(None), "The server");
        assert_eq!(inside("The server"), "the server");
        assert_eq!(inside("Google"), "Google");
    }

    #[test]
    fn only_microsoft_has_outlooks_categories() {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let club = account(AccountKind::MailServer, "club@example.org");
        let mut data = MailData::default();
        data.apply(&Event::Accounts(vec![work.clone(), club.clone()]));
        assert!(data.has_outlook_categories(work.id));
        assert!(!data.has_outlook_categories(club.id));
        let told = AccountCategories {
            account: club.id,
            tags: Tags::Keywords,
            categories: Vec::new(),
        };
        data.apply(&Event::Mail(MailEvent::Did(ActionEvent::Categories(told))));
        assert!(!data.has_outlook_categories(club.id));
    }

    pub(crate) fn folder_id(id: i64) -> FolderId {
        FolderId::from_raw(id).expect("a folder's id")
    }

    pub(crate) fn folder(id: i64, name: &str, role: FolderRole, unread: u32) -> FolderRow {
        FolderRow {
            id: folder_id(id),
            name: FolderName::new(name),
            role,
            depth: 0,
            has_children: false,
            collapsed: false,
            unread,
            total: unread + 2,
            loaded: true,
        }
    }

    #[test]
    fn what_lies_in_the_bin_is_known_at_any_depth() {
        let mut data = MailData::default();
        let one = account(AccountKind::MailServer, "ada@example.com");
        let row = |id, role, depth| FolderRow {
            depth,
            ..folder(id, "Folder", role, 0)
        };
        let rows = vec![
            row(1, FolderRole::Inbox, 0),
            row(2, FolderRole::Regular, 1),
            row(3, FolderRole::DeletedItems, 0),
            row(4, FolderRole::Regular, 1),
            row(5, FolderRole::Regular, 2),
            row(6, FolderRole::Regular, 0),
            row(7, FolderRole::Regular, 1),
        ];
        data.apply(&tree(&one, rows));
        let is_in: Vec<bool> = (1..=8).map(|id| data.is_in_bin(folder_id(id))).collect();
        assert_eq!(is_in, [false, false, true, true, true, false, false, false]);
    }

    pub(crate) fn tree(account: &AccountSummary, rows: Vec<FolderRow>) -> Event {
        Event::Mail(MailEvent::Folders(AccountFolders {
            account: account.id,
            collapsed_unread: rows.iter().map(|row| row.unread).max().unwrap_or(0),
            rows,
            collapsed: false,
            snoozed: None,
            recent: Vec::new(),
            sorts_focused: true,
        }))
    }

    pub(crate) fn favourites(folders: Vec<my_mail_core::FavouriteFolder>) -> Event {
        Event::Mail(MailEvent::Favourites(Favourites {
            counts: FavouriteCounts {
                all_inboxes_unread: 10,
                flagged: 4,
                drafts: 2,
            },
            folders,
        }))
    }

    pub(crate) fn sync(account: &AccountSummary, status: SyncStatus) -> Event {
        Event::Mail(MailEvent::Sync(AccountSync {
            account: account.id,
            status,
        }))
    }

    pub(crate) fn activity(activity: Activity) -> SyncStatus {
        SyncStatus {
            activity,
            ..SyncStatus::default()
        }
    }

    #[test]
    fn an_account_is_named_by_its_kind_while_that_is_enough() {
        let mut data = MailData::default();
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        data.apply(&Event::Accounts(vec![work.clone(), home.clone()]));
        assert_eq!(data.name(work.id), "Work");
        assert_eq!(data.name(home.id), "Personal");
        let second = account(AccountKind::WorkOrSchool, "a.morgan@example.net");
        data.apply(&Event::Accounts(vec![
            work.clone(),
            home.clone(),
            second.clone(),
        ]));
        assert_eq!(data.name(work.id), "alex.morgan@example.com");
        assert_eq!(data.name(second.id), "a.morgan@example.net");
        assert_eq!(data.name(home.id), "Personal");
        assert_eq!(data.name(AccountId::random()), "");
    }

    #[test]
    fn accounts_that_would_be_called_the_same_go_by_their_address() {
        let mut data = MailData::default();
        let gmail = account(AccountKind::Gmail, "alex@gmail.example");
        let server = account(AccountKind::MailServer, "alex@example.net");
        data.apply(&Event::Accounts(vec![gmail.clone(), server.clone()]));
        assert_eq!(data.name(gmail.id), "Personal");
        // Nobody says what a mail server is for.
        assert_eq!(data.name(server.id), "alex@example.net");
        // Another service, but the same word.
        let outlook = account(AccountKind::Personal, "alex@example.org");
        data.apply(&Event::Accounts(vec![gmail.clone(), outlook.clone()]));
        assert_eq!(data.name(gmail.id), "alex@gmail.example");
        assert_eq!(data.name(outlook.id), "alex@example.org");
    }

    #[test]
    fn a_password_is_asked_for_by_the_name_of_its_provider() {
        let mut data = MailData::default();
        let at = |address: &str, server: &str| AccountSummary {
            server: Some(server.to_owned()),
            ..account(AccountKind::MailServer, address)
        };
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let mut cloud = at("sam@icloud.com", "imap.mail.me.com");
        let club = at("club@example.org", "mail.example.org");
        data.apply(&Event::Accounts(vec![
            work.clone(),
            cloud.clone(),
            club.clone(),
        ]));
        assert_eq!(data.needs_words(cloud.id), "iCloud needs a new password");
        assert_eq!(
            data.needs_words(club.id),
            "club@example.org needs a new password"
        );
        assert_eq!(data.needs_words(work.id), "Work needs you to sign in again");
        assert_eq!(data.sign_in_word(cloud.id), "Enter password");
        assert_eq!(data.sign_in_word(work.id), "Sign in again");
        let before = data.refused_passwords();
        assert_eq!(before, []);
        cloud.needs_sign_in = true;
        let second = at("sam@me.com", "imap.mail.me.com");
        data.apply(&Event::Accounts(vec![work.clone(), cloud.clone(), second]));
        assert_eq!(data.newly_refused(&before), [cloud.id]);
        assert_eq!(data.newly_refused(&data.refused_passwords()), []);
        assert_eq!(
            data.needs_words(cloud.id),
            "sam@icloud.com needs a new password"
        );
        // The browser's sign-in has its own words, and no toast.
        data.apply(&sync(&work, activity(Activity::NeedsSignIn)));
        assert_eq!(data.newly_refused(&before), [cloud.id]);
        assert_eq!(
            data.needs_words(AccountId::random()),
            " needs you to sign in again"
        );
    }

    #[test]
    fn what_belongs_to_an_account_goes_with_it() {
        let mut data = MailData::default();
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        data.apply(&Event::Accounts(vec![work.clone()]));
        data.apply(&tree(&work, vec![folder(1, "Inbox", FolderRole::Inbox, 7)]));
        data.apply(&sync(&work, activity(Activity::NeedsSignIn)));
        assert_eq!(
            data.folder(folder_id(1)).map(|found| found.0),
            Some(work.id)
        );
        assert_eq!(data.inbox(work.id).map(|row| row.unread), Some(7));
        assert!(data.needs_sign_in(work.id));
        assert!(!data.apply(&Event::Accounts(Vec::new())) || data.accounts().is_empty());
        assert!(data.tree(work.id).is_none());
        assert!(data.sync(work.id).is_none());
        assert!(data.folder(folder_id(1)).is_none());
        assert!(!data.needs_sign_in(work.id));
    }

    #[test]
    fn the_accounts_list_can_say_it_needs_signing_in_too() {
        let mut data = MailData::default();
        let mut work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        work.needs_sign_in = true;
        data.apply(&Event::Accounts(vec![work.clone()]));
        assert!(data.needs_sign_in(work.id));
    }
}
