//! An account's own page in the settings (DESIGN §3.35): its words, from what the core says of the account, its folders and its
//! server. Plain Rust, tested without Qt.

use my_mail_core::{
    AccountCategories, AccountFolders, AccountId, AccountKind, AccountPage, AccountSummary, Beside,
    BesideKind, Capabilities, Category, FolderRole, LabelId, Leaving, PageServers, Provider,
    SentCopy, Tags,
};

use my_mail_core::calendar::{CalendarCommand, Invitations, TellingChoice};
use my_mail_core::contacts::{Access, Pane, PaneAccount};

use super::accounts_view::{kind_line, name_of};
use super::adding_card::{Question, about_leaving, domain_of};
use super::beside_view;
use super::label_rows::{LabelRow, label_rows, none_text};

/// What a row's button does; the object gives the name back.
pub(crate) const NAME: &str = "name";
pub(crate) const SENT_COPY: &str = "sent-copy";
pub(crate) const SERVERS: &str = "servers";
pub(crate) const FOLDERS: &str = "folders";
pub(crate) const SIGN_IN: &str = "sign-in";
/// Its card is the page's own: which labels the folder list shows.
pub(crate) const LABELS: &str = "labels";
pub(crate) const OWN_CLIENT: &str = "own-client";
/// The same after the page's question.
pub(crate) const OWN_CLIENT_ANYWAY: &str = "own-client-anyway";

/// Who sends the invitations of its calendars.
pub(crate) const INVITATIONS: &str = "invitations";

/// What its menu offers, and what each means.
const TELLS: [(&str, Option<TellingChoice>); 3] = [
    ("Ask each time", None),
    ("By mail from my-mail", Some(TellingChoice::ByMail)),
    ("Tell nobody", Some(TellingChoice::Nobody)),
];

/// One line of "What works with this account".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Works {
    pub(crate) text: &'static str,
    /// A check; otherwise a dash.
    pub(crate) works: bool,
}

/// What stands at the end of a row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Control {
    /// A button with the row's `button`; nothing without one.
    #[default]
    Button,
    /// A field with `value`.
    Text,
    /// A check box called `value`.
    Check,
    /// A menu of `choices`, of which `value` holds.
    Choice,
}

impl Control {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::Text => "text",
            Self::Check => "check",
            Self::Choice => "choice",
        }
    }
}

/// The question at the top of the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PageNotice {
    pub(crate) title: &'static str,
    pub(crate) text: &'static str,
    pub(crate) action: &'static str,
    pub(crate) button: &'static str,
}

const GUESSED: PageNotice = PageNotice {
    title: "Which folder is which?",
    text: "The server doesn't say. my-mail guessed for sent mail, drafts, deleted mail and junk, and nobody has looked at it \
           yet.",
    action: FOLDERS,
    button: "Look at them…",
};

/// An account at Gmail that has an app password.
const OWN_GOOGLE_CLIENT: PageNotice = PageNotice {
    title: "Your own Google client adds the calendar, contacts and automatic replies.",
    text: "Your mail here stays as it is.",
    action: OWN_CLIENT,
    button: "Set it up…",
};

/// A row, as in the rest of the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    /// What its button does; empty for a row that only tells.
    pub(crate) action: &'static str,
    pub(crate) title: &'static str,
    pub(crate) line: String,
    pub(crate) button: &'static str,
    /// The user should know it: the line has the sign for that.
    pub(crate) is_warning: bool,
    pub(crate) control: Control,
    pub(crate) value: String,
    pub(crate) checked: bool,
    /// The lines of its menu.
    pub(crate) choices: Vec<&'static str>,
}

const CHANGE: &str = "Change…";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) shown: bool,
    pub(crate) title: String,
    pub(crate) line: String,
    pub(crate) works: Vec<Works>,
    pub(crate) rows: Vec<Row>,
    pub(crate) notice: PageNotice,
    /// What the button of the notice asks first; empty for nothing.
    pub(crate) question: Question,
    pub(crate) problem: &'static str,
    pub(crate) details: String,
    /// The labels that "Choose…" lists.
    pub(crate) labels: Vec<LabelRow>,
    pub(crate) labels_empty: String,
    /// It has contacts, and whether they are shown.
    pub(crate) contacts_offered: bool,
    pub(crate) contacts_shown: bool,
}

/// "14 labels, 12 shown".
fn labels_line(labels: &[Category]) -> String {
    let word = if labels.len() == 1 { "label" } else { "labels" };
    let shown = labels.iter().filter(|label| label.shown).count();
    format!("{} {word}, {shown} shown", labels.len())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AccountPageView {
    account: Option<AccountSummary>,
    page: Option<Result<AccountPage, String>>,
    folders: Option<AccountFolders>,
    contacts: Option<Pane>,
    beside: Option<Beside>,
    /// Who sends its invitations, as its server says and as the user said once and for all.
    telling: (Option<Invitations>, Option<TellingChoice>),
    /// Its labels; `None` where there are categories in their place, or before they were told.
    labels: Option<Vec<Category>>,
    label_query: String,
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
fn folders_line(folders: Option<&AccountFolders>, is_guessed: bool) -> String {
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
    if is_guessed && !parts.is_empty() {
        return format!("Guessed: {parts}");
    }
    if let Some(first) = parts.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    parts
}

/// Who sends the invitations: only where the server leaves it open, or where something was chosen when it did.
fn invitations((server, choice): (Option<Invitations>, Option<TellingChoice>)) -> Option<Row> {
    let line = match (server, choice) {
        (Some(Invitations::Undecided), _) => "This server doesn't say who sends them.",
        (_, None) => return None,
        (Some(Invitations::ByServer), Some(TellingChoice::ByMail)) => {
            "This server now sends them itself. Meetings you invited to by mail stay by mail."
        }
        (Some(Invitations::ByServer), Some(TellingChoice::Nobody)) => {
            "This server now sends them itself. New meetings are saved without telling anybody. Before a change to one it already has, \
             my-mail asks."
        }
        (Some(Invitations::ByMail), Some(_)) => "This server now says that it sends none.",
        // It is being asked, or doesn't answer.
        (Some(Invitations::Unknown) | None, Some(_)) => "",
    };
    let (name, _) = TELLS.iter().find(|(_, means)| *means == choice)?;
    Some(Row {
        action: INVITATIONS,
        title: "Invitations",
        line: line.to_owned(),
        control: Control::Choice,
        value: (*name).to_owned(),
        choices: TELLS.map(|(name, _)| name).into(),
        ..Row::default()
    })
}

impl AccountPageView {
    pub(crate) fn telling_told(
        &mut self,
        account: AccountId,
        server: Option<Invitations>,
        choice: Option<TellingChoice>,
    ) {
        if self.account.as_ref().map(|account| account.id) == Some(account) {
            self.telling = (server, choice);
        }
    }

    /// A line of a row's menu was chosen.
    pub(crate) fn chosen(&self, action: &str, index: usize) -> Option<CalendarCommand> {
        let account = self.account.as_ref()?.id;
        let (_, choice) = TELLS.get(index).filter(|_| action == INVITATIONS)?;
        (*choice != self.telling.1).then_some(CalendarCommand::SetTelling {
            account,
            choice: *choice,
        })
    }

    /// How the accounts' contacts stand.
    pub(crate) fn contacts_told(&mut self, pane: &Pane) {
        self.contacts = Some(pane.clone());
    }

    /// This account's contacts, when my-mail may read them.
    fn contacts(&self) -> Option<&PaneAccount> {
        let account = self.account.as_ref()?.id;
        let mut accounts = self.contacts.iter().flat_map(|pane| &pane.accounts);
        accounts.find(|known| known.account == account && known.access == Access::Here)
    }

    pub(crate) fn open(&mut self, account: &AccountSummary, folders: Option<&AccountFolders>) {
        *self = Self {
            account: Some(account.clone()),
            folders: folders.cloned(),
            contacts: self.contacts.take(),
            ..Self::default()
        };
    }

    pub(crate) fn categories_told(&mut self, told: &AccountCategories) {
        if self.account.as_ref().map(|account| account.id) == Some(told.account) {
            self.labels = (told.tags == Tags::Labels).then(|| told.categories.clone());
        }
    }

    /// Shows the labels that fit what is typed.
    pub(crate) fn find_labels(&mut self, text: &str) {
        text.clone_into(&mut self.label_query);
    }

    fn label_rows(&self) -> Vec<LabelRow> {
        let labels = self.labels.as_deref().unwrap_or_default();
        label_rows(labels, &self.label_query)
    }

    /// Shows the label of a row in the folder list, or hides it there.
    pub(crate) fn toggle_label(&self, row: usize) -> Option<(AccountId, LabelId, bool)> {
        let account = self.account.as_ref()?.id;
        let rows = self.label_rows();
        let row = rows.get(row)?;
        Some((account, row.id?, !row.shown))
    }

    /// Shows all the labels that are listed in the folder list, or hides them there: those that change, `None` when there are none.
    pub(crate) fn show_labels(&self, shown: bool) -> Option<(AccountId, Vec<(LabelId, bool)>)> {
        let account = self.account.as_ref()?.id;
        let changed: Vec<_> = self
            .label_rows()
            .iter()
            .filter(|row| row.shown != shown)
            .filter_map(|row| Some((row.id?, shown)))
            .collect();
        (!changed.is_empty()).then_some((account, changed))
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

    /// How it stands with the calendar and the contacts. True for news of this account.
    pub(crate) fn beside_told(&mut self, beside: &Beside) -> bool {
        let is_ours = self.account.as_ref().map(|account| account.id) == Some(beside.account);
        if is_ours {
            self.beside = Some(beside.clone());
        }
        is_ours
    }

    /// Whether the account can have a calendar and contacts beside its mail.
    pub(crate) fn has_beside(&self) -> bool {
        self.account.as_ref().is_some_and(|account| {
            account.kind == AccountKind::MailServer && account.provider() != Some(Provider::Google)
        })
    }

    /// How it stands with them, as shown.
    pub(crate) const fn beside(&self) -> Option<&Beside> {
        self.beside.as_ref()
    }

    /// The servers that the page's question names.
    pub(crate) fn leaving(&self) -> Leaving {
        match &self.page {
            Some(Ok(page)) => page.leaving.clone(),
            _ => Leaving::default(),
        }
    }

    fn rows(&self, account: &AccountSummary, page: &AccountPage) -> Vec<Row> {
        let sign_in = |line: &str| Row {
            action: SIGN_IN,
            title: "Sign-in",
            line: line.to_owned(),
            button: CHANGE,
            ..Row::default()
        };
        let is_gmail = account.provider() == Some(Provider::Google);
        let mut rows = vec![Row {
            action: NAME,
            title: "Your name",
            line: "What others see as the sender.".to_owned(),
            control: Control::Text,
            value: account.display_name.clone(),
            ..Row::default()
        }];
        // The kind is Google's by either way in; only an account with a password has a server.
        let is_google = matches!(
            account.kind,
            AccountKind::Gmail | AccountKind::GoogleWorkspace
        );
        if is_google && account.server.is_none() {
            rows.push(sign_in("With your own Google client"));
        } else if is_gmail {
            rows.push(sign_in("With an app password"));
        } else if let Some(servers) = &page.servers {
            rows.push(Row {
                action: SERVERS,
                title: "Servers and password",
                line: servers_line(servers),
                button: CHANGE,
                ..Row::default()
            });
            rows.push(Row {
                action: FOLDERS,
                title: "Folders",
                line: folders_line(self.folders.as_ref(), page.folders_guessed),
                button: CHANGE,
                ..Row::default()
            });
            rows.push(Row {
                action: SENT_COPY,
                title: "A copy of what you send",
                // Only what the mails showed that went out there; before the first one nobody knows.
                line: if page.sent_copies.seen == Some(SentCopy::Ours) {
                    "my-mail found out that this server keeps none.".to_owned()
                } else {
                    String::new()
                },
                control: Control::Check,
                value: "Put one into Sent".to_owned(),
                checked: page.can.sent_copy == SentCopy::Ours,
                ..Row::default()
            });
        }
        if let Some(labels) = self.labels.as_ref().filter(|labels| !labels.is_empty()) {
            rows.push(Row {
                action: LABELS,
                title: "Labels in the folder list",
                line: labels_line(labels),
                button: "Choose…",
                ..Row::default()
            });
        }
        rows.extend(invitations(self.telling));
        if let Some(beside) = self.beside.as_ref().filter(|_| self.has_beside()) {
            let domain = domain_of(&account.address);
            rows.extend(
                [BesideKind::Calendars, BesideKind::Contacts]
                    .map(|kind| beside_view::row(kind, beside, domain)),
            );
        }
        rows
    }

    pub(crate) fn face(&self) -> Face {
        let Some(account) = &self.account else {
            return Face::default();
        };
        let contacts = self.contacts();
        let mut face = Face {
            shown: true,
            contacts_offered: contacts.is_some(),
            contacts_shown: contacts.is_some_and(|known| known.is_shown),
            title: name_of(account).to_owned(),
            line: format!("{} · {}", account.address, kind_line(account)),
            labels: self.label_rows(),
            labels_empty: none_text(&self.label_rows(), &self.label_query),
            ..Face::default()
        };
        match &self.page {
            Some(Ok(page)) => {
                face.works = works(&page.can);
                face.rows = self.rows(account, page);
                if page.folders_guessed {
                    face.notice = GUESSED;
                } else if page.can_have_own_client {
                    face.notice = OWN_GOOGLE_CLIENT;
                    face.question = about_leaving(&page.leaving);
                }
                if let Some(details) = &page.not_saved {
                    face.problem = "my-mail couldn't write to its data on this computer; the disk may be full.";
                    face.details.clone_from(details);
                }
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
    use my_mail_core::{BesideState, Event, MailEvent, SentCopies, ServerName};

    use super::*;
    use crate::bridge::mail_data::tests::{account, folder, label, labels_of, tree};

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
        AccountPage {
            can,
            servers,
            sent_copies: SentCopies::default(),
            folders_guessed: false,
            can_have_own_client: false,
            leaving: Leaving::default(),
            not_saved: None,
        }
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

    #[test]
    fn who_sends_the_invitations_is_there_while_it_means_something() {
        use Invitations::{ByMail, ByServer, Undecided, Unknown};
        let account = mailbox("mail.example.org");
        let row = |server, choice| {
            let mut view = AccountPageView::default();
            view.open(&account, None);
            view.page_told(account.id, &Ok(page(Capabilities::IMAP, None)));
            view.telling_told(AccountId::random(), Some(Undecided), None);
            assert!(view.face().rows.iter().all(|row| row.action != INVITATIONS));
            view.telling_told(account.id, server, choice);
            let mut rows = view.face().rows.into_iter();
            rows.find(|row| row.action == INVITATIONS)
        };
        let (mail, nobody) = (Some(TellingChoice::ByMail), Some(TellingChoice::Nobody));
        for server in [None, Some(Unknown), Some(ByServer), Some(ByMail)] {
            assert_eq!(row(server, None), None, "{server:?}");
        }
        let open = "This server doesn't say who sends them.";
        for (server, choice, line, value) in [
            (Some(Undecided), None, open, "Ask each time"),
            (Some(Undecided), mail, open, "By mail from my-mail"),
            (Some(Undecided), nobody, open, "Tell nobody"),
            (
                Some(ByServer),
                mail,
                "This server now sends them itself. Meetings you invited to by mail stay by mail.",
                "By mail from my-mail",
            ),
            (
                Some(ByServer),
                nobody,
                "This server now sends them itself. New meetings are saved without telling anybody. Before a change to one it already has, my-mail asks.",
                "Tell nobody",
            ),
            (
                Some(ByMail),
                nobody,
                "This server now says that it sends none.",
                "Tell nobody",
            ),
            (Some(Unknown), mail, "", "By mail from my-mail"),
            (None, nobody, "", "Tell nobody"),
        ] {
            let row = row(server, choice).expect("a row");
            assert_eq!((row.line.as_str(), row.value.as_str()), (line, value));
            assert_eq!((row.title, row.control), ("Invitations", Control::Choice));
            assert_eq!(
                row.choices,
                ["Ask each time", "By mail from my-mail", "Tell nobody"]
            );
        }
    }

    #[test]
    fn another_way_to_send_invitations_goes_to_the_core() {
        let mut view = AccountPageView::default();
        assert!(view.chosen(INVITATIONS, 1).is_none());
        let account = mailbox("mail.example.org");
        view.open(&account, None);
        view.telling_told(
            account.id,
            Some(Invitations::Undecided),
            Some(TellingChoice::ByMail),
        );
        let choice = |index| match view.chosen(INVITATIONS, index) {
            Some(CalendarCommand::SetTelling {
                account: of,
                choice,
            }) => {
                assert_eq!(of, account.id);
                Some(choice)
            }
            None => None,
            other => panic!("{other:?}"),
        };
        assert_eq!(choice(0), Some(None));
        assert_eq!(choice(1), None, "it is so already");
        assert_eq!(choice(2), Some(Some(TellingChoice::Nobody)));
        assert_eq!(choice(3), None);
        assert!(view.chosen(SENT_COPY, 0).is_none());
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
                (NAME, "What others see as the sender."),
                (SERVERS, "imap and smtp at mail.example.org, encrypted"),
                (FOLDERS, "Sent mail in Gesendet, deleted mail in Papierkorb"),
                // Nobody knows yet whether the server keeps one, so nothing is said of it.
                (SENT_COPY, ""),
            ]
        );
        assert_eq!(face.rows[0].value, "Club");
        assert!(face.rows[3].checked);
        assert_eq!(face.notice, PageNotice::default());
    }

    #[test]
    fn what_the_server_keeps_is_said_once_it_is_known() {
        let club = mailbox("mail.example.org");
        let one = servers("mail.example.org", "mail.example.org");
        let line = |seen, chosen, counts| {
            let can = Capabilities {
                sent_copy: counts,
                ..Capabilities::MICROSOFT
            };
            let page = AccountPage {
                sent_copies: SentCopies { seen, chosen },
                ..page(can, Some(one.clone()))
            };
            let face = shown(&club, &Ok(page));
            (face.rows[3].line.clone(), face.rows[3].checked)
        };
        let (ours, server) = (SentCopy::Ours, SentCopy::Server);
        let found = "my-mail found out that this server keeps none.".to_owned();
        assert_eq!(line(Some(ours), None, ours), (found.clone(), true));
        assert_eq!(line(Some(ours), Some(server), server), (found, false));
        assert_eq!(line(Some(server), None, server), (String::new(), false));
        assert_eq!(line(None, Some(ours), ours), (String::new(), true));
    }

    #[test]
    fn guessed_folders_are_asked_about_and_a_failed_change_is_said() {
        let club = mailbox("mail.example.org");
        let one = servers("mail.example.org", "mail.example.org");
        let guessed = AccountPage {
            folders_guessed: true,
            not_saved: Some("full".to_owned()),
            ..page(Capabilities::MICROSOFT, Some(one))
        };
        let face = shown(&club, &Ok(guessed));
        assert_eq!(face.notice.action, FOLDERS);
        assert_eq!(
            face.rows[2].line,
            "Guessed: sent mail in Gesendet, deleted mail in Papierkorb"
        );
        assert_eq!(face.details, "full");
        assert!(face.problem.contains("couldn't write"));
        assert_eq!(folders_line(None, true), "");
    }

    #[test]
    fn a_mail_server_has_rows_for_its_calendar_and_contacts() {
        let club = mailbox("mail.example.org");
        let news = |id| Beside {
            account: id,
            calendars: BesideState::Nothing,
            contacts: BesideState::Declined,
            calendars_at: None,
            contacts_at: None,
        };
        let one = servers("mail.example.org", "mail.example.org");
        let mut view = AccountPageView::default();
        view.open(&club, None);
        view.page_told(club.id, &Ok(page(Capabilities::MICROSOFT, Some(one))));
        assert!(!view.beside_told(&news(AccountId::random())));
        assert_eq!(view.face().rows.len(), 4);
        assert!(view.beside_told(&news(club.id)));
        let rows = view.face().rows;
        let titles: Vec<_> = rows[4..]
            .iter()
            .map(|row| (row.title, &*row.line))
            .collect();
        assert_eq!(
            titles,
            [
                ("Calendar", "None found at example.org"),
                ("Contacts", "You chose to have none here"),
            ]
        );
        // Google has its own.
        view.open(&mailbox("imap.gmail.com"), None);
        assert!(!view.has_beside());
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
        assert_eq!(face.rows.len(), 2);
        assert_eq!(
            (face.rows[1].action, &*face.rows[1].line),
            (SIGN_IN, "With an app password")
        );
        let client = account(AccountKind::Gmail, "sam@example.com");
        let face = shown(&client, &Ok(page(Capabilities::GMAIL, None)));
        assert_eq!(face.rows[1].line, "With your own Google client");
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let face = shown(&work, &Ok(page(Capabilities::MICROSOFT, None)));
        let actions: Vec<_> = face.rows.iter().map(|row| row.action).collect();
        assert_eq!(actions, [NAME]);
        assert_eq!(face.works.len(), 6);
    }

    #[test]
    fn one_question_stands_on_the_page_at_a_time() {
        let gmail = mailbox("imap.gmail.com");
        let at_google = Some(servers("imap.gmail.com", "smtp.gmail.com"));
        let can = |can_have_own_client, folders_guessed| AccountPage {
            can_have_own_client,
            folders_guessed,
            ..page(Capabilities::GMAIL, at_google.clone())
        };
        let notice = |page| shown(&gmail, &Ok(page)).notice;
        assert_eq!(notice(can(false, false)), PageNotice::default());
        let offer = notice(can(true, false));
        assert_eq!((offer.action, offer.button), (OWN_CLIENT, "Set it up…"));
        assert_eq!(
            shown(&gmail, &Ok(can(true, false))).question,
            Question::default()
        );
        assert_eq!(notice(can(true, true)).action, FOLDERS);
    }

    #[test]
    fn servers_that_would_leave_are_asked_about_first() {
        let gmail = mailbox("imap.gmail.com");
        let leaving = Leaving {
            calendars: Some(ServerName {
                before: "dav.".to_owned(),
                domain: "example.org".to_owned(),
            }),
            contacts: None,
            stars: 0,
        };
        let told = AccountPage {
            can_have_own_client: true,
            leaving: leaving.clone(),
            ..page(Capabilities::GMAIL, None)
        };
        let mut view = AccountPageView::default();
        view.open(&gmail, None);
        assert!(view.leaving().is_nothing());
        view.page_told(gmail.id, &Ok(told));
        assert_eq!(view.face().question, about_leaving(&leaving));
        assert_eq!(view.leaving(), leaving);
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
        assert_eq!(folders_line(view.folders.as_ref(), false), "");
        view.page_told(AccountId::random(), &Ok(page(Capabilities::GMAIL, None)));
        assert_eq!(view.face().works, [] as [Works; 0]);
        // Removed: the page closes.
        assert!(!view.accounts_told(&[]));
        assert!(!view.face().shown);
    }

    #[test]
    fn labels_are_shown_and_hidden_one_by_one() {
        let gmail = account(AccountKind::Gmail, "alex@example.net");
        let mut view = AccountPageView::default();
        view.open(&gmail, None);
        view.page_told(gmail.id, &Ok(page(Capabilities::GMAIL, None)));
        let line = |view: &AccountPageView| {
            let face = view.face();
            let row = face.rows.iter().find(|row| row.action == LABELS);
            row.map(|row| (row.line.clone(), row.button))
        };
        let tell = |view: &mut AccountPageView, account, event: Event| {
            let Event::Mail(MailEvent::Did(my_mail_core::ActionEvent::Categories(mut told))) =
                event
            else {
                panic!("labels");
            };
            told.account = account;
            view.categories_told(&told);
            told
        };
        assert_eq!(line(&view), None, "before they are known");
        let labels = vec![
            label(1, "Travel", true),
            label(2, "Travel/Norway", false),
            label(3, "Receipts", true),
        ];
        let mut told = tell(&mut view, gmail.id, labels_of(gmail.id, labels));
        assert_eq!(
            line(&view),
            Some(("3 labels, 2 shown".to_owned(), "Choose…"))
        );
        let names = |view: &AccountPageView| -> Vec<(String, bool)> {
            let rows = view.face().labels.into_iter();
            rows.map(|row| (row.name, row.shown)).collect()
        };
        let row = |name: &str, shown| (name.to_owned(), shown);
        assert_eq!(
            names(&view),
            [
                row("Receipts", true),
                row("Travel", true),
                row("Norway", false)
            ]
        );
        let id = |raw| LabelId::from_raw(raw).expect("an id");
        assert_eq!(view.toggle_label(2), Some((gmail.id, id(2), true)));
        assert_eq!(view.toggle_label(0), Some((gmail.id, id(3), false)));
        assert_eq!(view.toggle_label(9), None);
        // All of those listed at once: only what is not so already is told to the core.
        assert_eq!(
            view.show_labels(true),
            Some((gmail.id, vec![(id(2), true)]))
        );
        assert_eq!(
            view.show_labels(false),
            Some((gmail.id, vec![(id(3), false), (id(1), false)]))
        );
        view.find_labels("nor");
        assert_eq!(view.show_labels(false), None, "it is hidden already");
        assert_eq!(
            view.show_labels(true),
            Some((gmail.id, vec![(id(2), true)]))
        );
        assert_eq!(names(&view), [row("Travel/Norway", false)]);
        assert_eq!(view.toggle_label(0), Some((gmail.id, id(2), true)));
        view.find_labels("xyz");
        assert_eq!(view.face().labels_empty, "No label matches “xyz”.");
        assert_eq!(view.show_labels(true), None);
        view.find_labels("");

        // Those of another account are not this one's, and one is a label.
        let other = account(AccountKind::Gmail, "sam@example.net");
        tell(
            &mut view,
            other.id,
            labels_of(other.id, vec![label(9, "Home", true)]),
        );
        assert_eq!(names(&view).len(), 3);
        tell(
            &mut view,
            gmail.id,
            labels_of(gmail.id, vec![label(9, "Home", true)]),
        );
        assert_eq!(
            line(&view),
            Some(("1 label, 1 shown".to_owned(), "Choose…"))
        );
        // None, or categories: nothing to choose from.
        tell(&mut view, gmail.id, labels_of(gmail.id, Vec::new()));
        assert_eq!(line(&view), None);
        told.tags = Tags::Categories;
        view.categories_told(&told);
        assert_eq!(line(&view), None);
    }

    /// The kind is Gmail by either way in; only the one with a password has a server.
    #[test]
    fn gmail_with_an_app_password_does_not_say_it_has_a_client() {
        let line = |server: Option<&str>| {
            let gmail = AccountSummary {
                server: server.map(str::to_owned),
                ..account(AccountKind::Gmail, "alex@example.net")
            };
            let face = shown(&gmail, &Ok(page(Capabilities::GMAIL, None)));
            let row = face.rows.iter().find(|row| row.action == SIGN_IN);
            row.map(|row| row.line.clone())
        };
        assert_eq!(line(None).as_deref(), Some("With your own Google client"));
        assert_eq!(
            line(Some("imap.gmail.com")).as_deref(),
            Some("With an app password")
        );
    }
}
