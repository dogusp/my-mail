//! An account's own page in the settings (DESIGN §3.35): its words, from what the core says of the account, its folders and its
//! server. Plain Rust, tested without Qt.

use my_mail_core::{
    AccountFolders, AccountId, AccountKind, AccountPage, AccountSummary, Capabilities, FolderRole,
    PageServers, Provider, SentCopy,
};

use super::accounts_view::{kind_line, name_of};

/// What a row's button does; the object gives the name back.
pub(crate) const SERVERS: &str = "servers";
pub(crate) const FOLDERS: &str = "folders";
pub(crate) const SIGN_IN: &str = "sign-in";

/// One line of "What works with this account".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Works {
    pub(crate) text: &'static str,
    /// A check; otherwise a dash.
    pub(crate) works: bool,
}

/// A row, as in the rest of the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    /// What its button does; empty for a row that only tells.
    pub(crate) action: &'static str,
    pub(crate) title: &'static str,
    pub(crate) line: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) shown: bool,
    pub(crate) title: String,
    pub(crate) line: String,
    pub(crate) works: Vec<Works>,
    pub(crate) rows: Vec<Row>,
    pub(crate) problem: &'static str,
    pub(crate) details: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AccountPageView {
    account: Option<AccountSummary>,
    page: Option<Result<AccountPage, String>>,
    folders: Option<AccountFolders>,
}

fn works(can: &Capabilities) -> Vec<Works> {
    [
        ("Mail, folders and flags", true),
        ("Search on the server", can.server_search),
        ("New mail at once", can.push),
        ("Focused and Other", can.focused),
        ("Automatic replies", can.automatic_replies),
        ("Calendar and contacts", can.calendar && can.contacts),
    ]
    .map(|(text, works)| Works { text, works })
    .into()
}

/// "imap and smtp at mail.example.org, encrypted".
fn servers_line(servers: &PageServers) -> String {
    let (incoming, outgoing) = (&servers.incoming, &servers.outgoing);
    if incoming == outgoing {
        return format!("imap and smtp at {incoming}, encrypted");
    }
    match (
        incoming.strip_prefix("imap."),
        outgoing.strip_prefix("smtp."),
    ) {
        (Some(place), Some(other)) if place == other => {
            format!("imap and smtp at {place}, encrypted")
        }
        _ => format!("imap at {incoming}, smtp at {outgoing}, encrypted"),
    }
}

/// "Sent mail in Gesendet, deleted mail in Papierkorb".
fn folders_line(folders: Option<&AccountFolders>) -> String {
    let rows = folders.map_or(&[][..], |folders| &folders.rows);
    let named = |role: FolderRole, words: &str| {
        let folder = rows.iter().find(|row| row.role == role)?;
        Some(format!("{words} in {}", folder.name.as_str()))
    };
    let mut parts = [
        named(FolderRole::SentItems, "sent mail"),
        named(FolderRole::DeletedItems, "deleted mail"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    if let Some(first) = parts.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    parts
}

impl AccountPageView {
    pub(crate) fn open(&mut self, account: &AccountSummary, folders: Option<&AccountFolders>) {
        *self = Self {
            account: Some(account.clone()),
            page: None,
            folders: folders.cloned(),
        };
    }

    pub(crate) fn account(&self) -> Option<&AccountSummary> {
        self.account.as_ref()
    }

    /// The core's list. True when what the page tells may be another now, so that the core is asked again.
    pub(crate) fn accounts_told(&mut self, accounts: &[AccountSummary]) -> bool {
        let Some(shown) = &self.account else {
            return false;
        };
        let Some(now) = accounts.iter().find(|account| account.id == shown.id) else {
            *self = Self::default();
            return false;
        };
        if now == shown {
            return false;
        }
        self.account = Some(now.clone());
        true
    }

    pub(crate) fn folders_told(&mut self, folders: &AccountFolders) {
        if self.account.as_ref().map(|account| account.id) == Some(folders.account) {
            self.folders = Some(folders.clone());
        }
    }

    pub(crate) fn page_told(&mut self, account: AccountId, page: &Result<AccountPage, String>) {
        if self.account.as_ref().map(|account| account.id) == Some(account) {
            self.page = Some(page.clone());
        }
    }

    fn rows(&self, account: &AccountSummary, page: &AccountPage) -> Vec<Row> {
        let sign_in = |line: &str| Row {
            action: SIGN_IN,
            title: "Sign-in",
            line: line.to_owned(),
        };
        let is_gmail = account.provider() == Some(Provider::Google);
        let mut rows = Vec::new();
        if matches!(
            account.kind,
            AccountKind::Gmail | AccountKind::GoogleWorkspace
        ) {
            rows.push(sign_in("With your own Google client"));
        } else if is_gmail {
            rows.push(sign_in("With an app password"));
        } else if let Some(servers) = &page.servers {
            rows.push(Row {
                action: SERVERS,
                title: "Servers and password",
                line: servers_line(servers),
            });
            rows.push(Row {
                action: FOLDERS,
                title: "Folders",
                line: folders_line(self.folders.as_ref()),
            });
        }
        if page.servers.is_some() && !is_gmail && page.can.sent_copy == SentCopy::Ours {
            rows.push(Row {
                title: "A copy of what you send",
                line: "Put one into Sent: my-mail found out that this server keeps none."
                    .to_owned(),
                ..Row::default()
            });
        }
        rows
    }

    pub(crate) fn face(&self) -> Face {
        let Some(account) = &self.account else {
            return Face::default();
        };
        let mut face = Face {
            shown: true,
            title: name_of(account).to_owned(),
            line: format!("{} · {}", account.address, kind_line(account)),
            ..Face::default()
        };
        match &self.page {
            Some(Ok(page)) => {
                face.works = works(&page.can);
                face.rows = self.rows(account, page);
            }
            Some(Err(details)) => {
                face.problem = "my-mail couldn't read its data on this computer.";
                face.details.clone_from(details);
            }
            None => {}
        }
        face
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{Event, MailEvent};

    use super::*;
    use crate::bridge::mail_data::tests::{account, folder, tree};

    fn mailbox(server: &str) -> AccountSummary {
        AccountSummary {
            server: Some(server.to_owned()),
            display_name: "Club".to_owned(),
            ..account(AccountKind::MailServer, "club@example.org")
        }
    }

    fn servers(incoming: &str, outgoing: &str) -> PageServers {
        PageServers {
            incoming: incoming.to_owned(),
            outgoing: outgoing.to_owned(),
        }
    }

    fn page(can: Capabilities, servers: Option<PageServers>) -> AccountPage {
        AccountPage { can, servers }
    }

    fn folders(account: &AccountSummary) -> AccountFolders {
        let rows = vec![
            folder(1, "Gesendet", FolderRole::SentItems, 0),
            folder(2, "Papierkorb", FolderRole::DeletedItems, 0),
        ];
        match tree(account, rows) {
            Event::Mail(MailEvent::Folders(tree)) => tree,
            other => panic!("folders, not {other:?}"),
        }
    }

    fn shown(account: &AccountSummary, page: &Result<AccountPage, String>) -> Face {
        let mut view = AccountPageView::default();
        view.open(account, Some(&folders(account)));
        view.page_told(account.id, page);
        view.face()
    }

    #[test]
    fn a_mail_server_has_its_servers_and_its_folders() {
        let club = mailbox("mail.example.org");
        let can = Capabilities {
            push: true,
            focused: false,
            automatic_replies: false,
            calendar: false,
            sent_copy: SentCopy::Ours,
            ..Capabilities::MICROSOFT
        };
        let one = servers("mail.example.org", "mail.example.org");
        let face = shown(&club, &Ok(page(can, Some(one))));
        assert_eq!(face.title, "Club");
        assert_eq!(
            face.line,
            "club@example.org · Mail server · mail.example.org"
        );
        let works: Vec<_> = face.works.iter().map(|one| one.works).collect();
        assert_eq!(works, [true, true, true, false, false, false]);
        let rows: Vec<_> = face
            .rows
            .iter()
            .map(|row| (row.action, &*row.line))
            .collect();
        assert_eq!(
            rows,
            [
                (SERVERS, "imap and smtp at mail.example.org, encrypted"),
                (FOLDERS, "Sent mail in Gesendet, deleted mail in Papierkorb"),
                (
                    "",
                    "Put one into Sent: my-mail found out that this server keeps none."
                ),
            ]
        );
    }

    #[test]
    fn the_names_of_two_servers_are_shortened_only_when_they_match() {
        for (incoming, outgoing, line) in [
            (
                "imap.example.org",
                "smtp.example.org",
                "imap and smtp at example.org, encrypted",
            ),
            (
                "imap.example.org",
                "smtp.example.net",
                "imap at imap.example.org, smtp at smtp.example.net, encrypted",
            ),
        ] {
            assert_eq!(servers_line(&servers(incoming, outgoing)), line);
        }
    }

    #[test]
    fn gmail_shows_how_it_signs_in_and_microsoft_nothing_more() {
        let gmail = mailbox("imap.gmail.com");
        let at_google = Some(servers("imap.gmail.com", "smtp.gmail.com"));
        let face = shown(&gmail, &Ok(page(Capabilities::GMAIL, at_google)));
        assert_eq!(face.rows.len(), 1);
        assert_eq!(
            (face.rows[0].action, &*face.rows[0].line),
            (SIGN_IN, "With an app password")
        );
        let client = account(AccountKind::Gmail, "sam@example.com");
        let face = shown(&client, &Ok(page(Capabilities::GMAIL, None)));
        assert_eq!(face.rows[0].line, "With your own Google client");
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let face = shown(&work, &Ok(page(Capabilities::MICROSOFT, None)));
        assert_eq!(face.rows, [] as [Row; 0]);
        assert_eq!(face.works.len(), 6);
    }

    #[test]
    fn it_follows_the_account() {
        let club = mailbox("mail.example.org");
        let mut view = AccountPageView::default();
        assert_eq!(view.face(), Face::default());
        assert!(!view.accounts_told(std::slice::from_ref(&club)));
        view.open(&club, None);
        view.page_told(club.id, &Err("disk".to_owned()));
        assert_eq!(view.face().details, "disk");
        assert!(!view.accounts_told(std::slice::from_ref(&club)));
        let renamed = AccountSummary {
            display_name: "Rowing".to_owned(),
            ..club.clone()
        };
        assert!(view.accounts_told(std::slice::from_ref(&renamed)));
        assert_eq!(view.face().title, "Rowing");
        view.folders_told(&folders(&mailbox("other.example.org")));
        assert_eq!(folders_line(view.folders.as_ref()), "");
        view.page_told(AccountId::random(), &Ok(page(Capabilities::GMAIL, None)));
        assert_eq!(view.face().works, [] as [Works; 0]);
        // Removed: the page closes.
        assert!(!view.accounts_told(&[]));
        assert!(!view.face().shown);
    }
}
