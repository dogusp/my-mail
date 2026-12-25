use my_mail_model::{
    CategoryName, Classification, DeltaCursor, FailureReason, FolderId, FolderRole, InternetId,
    MailAction, RemoteMessage, Rule, Timestamp, Whereabouts,
};
use proptest::prelude::*;
use rusqlite::Connection;

use super::*;
use crate::actions::{self, act, delete_forever, queue, transaction, undo};
use crate::mailbox_sync::{MailboxChange, MailboxPage};
use crate::messages::{MessageChange, MessagePage};
use crate::providers::tests::{mailbox, some_servers};
use crate::testing::{add_folders, database, path, remote_folder, remote_message};
use crate::{Answer, Chosen, FolderChange, FolderPage, Send, Work};

const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

/// The folders of the old way in: the token, the role it has there, and what it is at Gmail.
const FOLDERS: [(&str, FolderRole, At); 11] = [
    ("in", FolderRole::Inbox, At::Place(Place::Inbox)),
    ("sent", FolderRole::SentItems, At::Place(Place::Sent)),
    ("drafts", FolderRole::Drafts, At::Place(Place::Drafts)),
    ("bin", FolderRole::DeletedItems, At::Place(Place::Bin)),
    ("spam", FolderRole::JunkEmail, At::Place(Place::Spam)),
    ("all", FolderRole::Archive, At::All),
    ("travel", FolderRole::Regular, At::Label("Travel")),
    ("norway", FolderRole::Regular, At::Label("Travel/Norway")),
    ("starred", FolderRole::Regular, At::Nothing),
    ("snoozed", FolderRole::Regular, At::Place(Place::Snoozed)),
    ("work", FolderRole::Regular, At::Label("Work")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Place(Place),
    All,
    Label(&'static str),
    Nothing,
}

impl At {
    fn written(self) -> FolderAtGmail {
        match self {
            Self::Place(place) => FolderAtGmail::Place(place),
            Self::All => FolderAtGmail::AllMail,
            Self::Label(name) => FolderAtGmail::Label(category(name)),
            Self::Nothing => FolderAtGmail::Nothing,
        }
    }
}

fn category(name: &str) -> CategoryName {
    CategoryName::new(name).unwrap()
}

fn id(text: &str) -> ServerId {
    text.parse().unwrap()
}

/// What Gmail lists.
fn gmail_folders() -> Vec<RemoteFolder> {
    [
        ("INBOX", FolderRole::Inbox),
        ("SENT", FolderRole::SentItems),
        ("DRAFT", FolderRole::Drafts),
        ("TRASH", FolderRole::DeletedItems),
        ("SPAM", FolderRole::JunkEmail),
        ("my-mail:all-mail", FolderRole::Archive),
        ("Snoozed", FolderRole::Regular),
    ]
    .map(|(id, role)| remote_folder(id, role))
    .into()
}

struct Bench {
    connection: Connection,
    account: AccountId,
    folders: HashMap<&'static str, FolderId>,
    with: OwnClient,
}

impl Bench {
    fn new() -> Self {
        let mut connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let servers = some_servers("me", my_mail_model::Origin::Typed);
        transaction(&mut connection, path(), |db| {
            providers::write_servers(db, account, &servers)
        })
        .unwrap();
        let remote = FOLDERS.map(|(id, role, _)| {
            let mut folder = remote_folder(id, role);
            folder.hidden = id == "work";
            if id == "snoozed" {
                folder.name = my_mail_model::FolderName::new(SNOOZED);
            }
            folder
        });
        let ids = add_folders(&mut connection, account, remote.into());
        let folders: HashMap<_, _> = FOLDERS.iter().map(|(name, ..)| *name).zip(ids).collect();
        connection
            .execute(
                "INSERT INTO snoozed_folders (account_id, folder_id) VALUES (?1, ?2)",
                params![account.to_string(), folders["snoozed"].raw()],
            )
            .unwrap();
        let address: String = connection
            .query_row("SELECT address FROM accounts", [], |row| row.get(0))
            .unwrap();
        let labels = [("L1", "Travel"), ("L2", "Travel/Norway"), ("L3", "Work")];
        let with = OwnClient {
            address: address.parse().unwrap(),
            identity: Identity::from_parts("google", "10769150350006150715113082367").unwrap(),
            capabilities: Capabilities::of(MailAccess::Gmail),
            permissions: Permissions::new("https://mail.google.com/"),
            places: gmail_folders(),
            labels: labels
                .map(|(id, name)| RemoteCategory {
                    server_id: id.parse().unwrap(),
                    name: category(name),
                    colour: CategoryColour::NONE,
                })
                .into(),
            folders: FOLDERS
                .iter()
                .map(|(token, _, at)| (id(token), at.written()))
                .collect(),
            messages: HashMap::new(),
        };
        Self {
            connection,
            account,
            folders,
            with,
        }
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    /// Mail `mail` in `folder`: its number here. Its id there is said to the new way in.
    fn mail(&mut self, folder: &'static str, mail: u32) -> i64 {
        self.mail_as(folder, mail, |_| {})
    }

    fn mail_as(
        &mut self,
        folder: &'static str,
        mail: u32,
        change: impl FnOnce(&mut RemoteMessage),
    ) -> i64 {
        let old = format!("{folder}.1.{mail}");
        let mut message = remote_message(&old, i64::from(mail) * 1000);
        message.conversation = Some(format!("{}", 5000 + mail).parse().unwrap());
        change(&mut message);
        let name = InternetId::new(&format!("{mail}@example.com"));
        let page = MessagePage {
            changes: vec![MessageChange::UpsertNamed(message, name.into())],
            cursor: DeltaCursor::Done("link".parse().unwrap()),
        };
        let into = self.folders[folder];
        messages::apply(&mut self.connection, path(), into, page, NOW).unwrap();
        self.with.messages.insert(
            id(&old),
            Some(IdsAtGmail {
                message: id(&format!("{mail:x}a")),
                conversation: Some(format!("{:x}", 5000 + mail).parse().unwrap()),
            }),
        );
        self.number(&old).unwrap()
    }

    fn number(&self, server_id: &str) -> Option<i64> {
        let db = Db::new(&self.connection, path());
        overlay::find(db, &self.account.to_string(), server_id).unwrap()
    }

    /// The row of mail `mail` at the new way in.
    fn now(&self, mail: u32) -> Option<i64> {
        self.number(&format!("{mail:x}a"))
    }

    fn act(&mut self, number: i64, action: &MailAction) -> actions::Acted {
        let chosen = Chosen::Messages(vec![MessageId::from_raw(number).unwrap()]);
        self.db(|db| act(db, &chosen, action, NOW))
    }

    fn move_to(&mut self, number: i64, folder: &str) {
        let into = self.folders[folder];
        self.act(number, &MailAction::MoveTo(into));
    }

    fn try_change(&mut self) -> OwnClientResult {
        let (account, with) = (self.account, self.with.clone());
        self.db(|db| change(db, account, &with))
    }

    fn change(&mut self) -> Touched {
        match self.try_change() {
            OwnClientResult::Done { touched, .. } => touched,
            other => panic!("{other:?}"),
        }
    }

    fn shown(&mut self, number: i64) -> State {
        self.db(|db| overlay::shown(db, number)).unwrap()
    }

    /// The places and labels mail `mail` is shown with.
    fn seen(&mut self, mail: u32) -> (Vec<Place>, Vec<String>) {
        let number = self.now(mail).unwrap();
        seen(&self.shown(number))
    }

    fn next(&mut self) -> Option<Work> {
        let account = self.account.to_string();
        self.db(|db| queue::next(db, &account, NOW))
    }

    fn count(&self, sql: &str) -> i64 {
        self.connection
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    }

    fn sql(&self, sql: &str) {
        self.connection
            .execute_batch(&sql.replace("{account}", &self.account.to_string()))
            .unwrap();
    }

    fn texts(&self, sql: &str) -> Vec<String> {
        let mut statement = self.connection.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }
}

fn seen(state: &State) -> (Vec<Place>, Vec<String>) {
    let places = state.labels.unwrap().places;
    let places = Place::ALL
        .into_iter()
        .filter(|at| places.contains(*at))
        .collect();
    let mut labels = state.categories.clone();
    labels.sort();
    (places, labels)
}

fn labels(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

#[test]
fn the_rows_of_a_mail_become_one_with_all_its_places_and_labels() {
    let mut bench = Bench::new();
    let all = bench.mail("all", 1);
    let inbox = bench.mail("in", 1);
    bench.mail("travel", 1);
    bench.mail("norway", 1);
    let sent = bench.mail("sent", 2);
    bench.mail("starred", 3);
    bench.mail("bin", 4);
    let touched = bench.change();
    assert_eq!(
        bench.now(1),
        Some(inbox),
        "the one the Inbox shows keeps its number"
    );
    assert!(touched.removed.contains(&MessageId::from_raw(all).unwrap()));
    assert_eq!(
        bench.seen(1),
        (vec![Place::Inbox], labels(&["Travel", "Travel/Norway"]))
    );
    assert_eq!(bench.now(2), Some(sent));
    assert_eq!(bench.seen(2), (vec![Place::Sent], vec![]));
    assert_eq!(bench.seen(3), (vec![], vec![]));
    assert_eq!(bench.seen(4), (vec![Place::Bin], vec![]));
    assert_eq!(bench.count("SELECT count(*) FROM messages"), 4);
    // The conversation has Gmail's name.
    assert_eq!(
        bench.texts("SELECT conversation_id FROM messages WHERE server_id = '1a'"),
        ["1389"]
    );
    assert_eq!(bench.count("SELECT count(*) FROM message_shadows"), 0);
}

impl Bench {
    /// An account whose labels are followed over IMAP: its folders are the places, and a mail is one row.
    fn labelled() -> Self {
        let mut bench = Self::new();
        let account = bench.account;
        let can = Capabilities {
            sync_scope: SyncScope::Mailbox,
            tags: my_mail_model::Tags::Labels,
            ..Capabilities::IMAP
        };
        bench.db(|db| providers::write_capabilities(db, account, &can));
        bench.sql("DELETE FROM folders WHERE server_id IN ('travel', 'norway', 'starred', 'work')");
        for name in ["travel", "norway", "starred", "work"] {
            bench.with.folders.remove(&id(name));
        }
        bench
    }

    /// Mail `mail` with its places and labels: its number here.
    fn held(&mut self, mail: u32, places: &[Place], labels: &[&str]) -> i64 {
        let old = format!("all.1.{mail}");
        let mut message = remote_message(&old, i64::from(mail) * 1000);
        message.categories = labels.iter().map(|name| category(name)).collect();
        let page = MailboxPage {
            changes: vec![MailboxChange::Upsert {
                message: Box::new(message),
                internet_id: InternetId::new(&format!("{mail}@example.com")),
                place: Whereabouts::Places(places.iter().copied().collect()),
            }],
            cursor: DeltaCursor::Next("more".parse().unwrap()),
        };
        mailbox_sync::apply(&mut self.connection, path(), self.account, page, NOW).unwrap();
        self.with.messages.insert(
            id(&old),
            Some(IdsAtGmail {
                message: id(&format!("{mail:x}a")),
                conversation: None,
            }),
        );
        self.number(&old).unwrap()
    }
}

#[test]
fn a_mail_whose_labels_were_followed_keeps_all_its_places_and_labels() {
    let mut bench = Bench::labelled();
    let folders = bench.folders.clone();
    let first = bench.held(
        1,
        &[Place::Inbox, Place::Sent],
        &["Travel", "Travel/Norway"],
    );
    let second = bench.held(2, &[], &["Work"]);
    let third = bench.held(3, &[Place::Bin, Place::Inbox], &[]);
    let fourth = bench.held(4, &[Place::Snoozed, Place::Sent], &[]);
    // These wait: a move, and a label given and one taken away.
    let fifth = bench.held(5, &[Place::Inbox, Place::Sent], &["Work"]);
    bench.move_to(fifth, "all");
    bench.act(
        fifth,
        &MailAction::Categories {
            add: vec![category("Travel")],
            remove: vec![category("Work")],
        },
    );
    bench.change();
    assert_eq!(
        [1, 2, 3, 4, 5].map(|mail| bench.now(mail)),
        [first, second, third, fourth, fifth].map(Some)
    );
    assert_eq!(
        bench.seen(1),
        (
            vec![Place::Inbox, Place::Sent],
            labels(&["Travel", "Travel/Norway"])
        )
    );
    assert_eq!(bench.seen(2), (vec![], labels(&["Work"])));
    assert_eq!(bench.seen(3), (vec![Place::Bin, Place::Inbox], vec![]));
    assert_eq!(bench.seen(4), (vec![Place::Snoozed, Place::Sent], vec![]));
    assert_eq!(bench.seen(5), (vec![Place::Sent], labels(&["Travel"])));
    // The server's side of the one that waits is whole, so that only what the user did is sent.
    let there = bench.db(|db| overlay::at_server(db, fifth)).unwrap();
    assert_eq!(
        seen(&there),
        (vec![Place::Inbox, Place::Sent], labels(&["Work"]))
    );
    let Some(Work::Messages(work)) = bench.next() else {
        panic!("it is to be sent");
    };
    assert_eq!((work.len(), work[0].sends.len()), (1, 2));
    let label = work[0].sends.iter().find_map(|send| match send {
        Send::Categories { add, remove, .. } => Some((add.clone(), remove.clone())),
        _ => None,
    });
    assert_eq!(
        label,
        Some((vec![category("Travel")], vec![category("Work")]))
    );
    // Every folder is the one it was.
    for name in ["in", "sent", "drafts", "bin", "spam", "all", "snoozed"] {
        let number = folders[name].raw();
        let sql = format!("SELECT count(*) FROM folders WHERE id = {number}");
        assert_eq!(bench.count(&sql), 1, "{name}");
    }
    assert_eq!(
        bench.count("SELECT count(*) FROM messages AS m JOIN folders AS f ON f.id = m.folder_id"),
        5
    );
}

#[test]
fn the_folders_are_gmails_and_the_labels_are_no_folders_any_more() {
    let mut bench = Bench::new();
    let inbox = bench.folders["in"];
    bench.mail("work", 1);
    bench.change();
    let mut folders = bench.texts("SELECT server_id FROM folders");
    folders.sort();
    assert_eq!(
        folders,
        [
            "DRAFT",
            "INBOX",
            "SENT",
            "SPAM",
            "Snoozed",
            "TRASH",
            "my-mail:all-mail"
        ]
    );
    assert_eq!(
        bench.count("SELECT id FROM folders WHERE role = 'inbox'"),
        inbox.raw(),
        "a folder that stays keeps its number"
    );
    assert_eq!(bench.count("SELECT count(*) FROM snoozed_folders"), 1);
    let account = bench.account.to_string();
    let listed = bench.db(|db| organise::categories(db, &account));
    let listed: Vec<(&str, bool, u32)> = listed
        .iter()
        .map(|one| (one.name.as_str(), one.shown, one.messages))
        .collect();
    assert_eq!(
        listed,
        [
            ("Travel", true, 0),
            ("Travel/Norway", true, 0),
            ("Work", false, 1)
        ],
        "the hidden folder is a label that isn't shown"
    );
}

#[test]
fn the_account_is_the_new_one_and_everything_is_listed_anew() {
    let mut bench = Bench::new();
    bench.mail("in", 1);
    let old = bench.texts("SELECT identity FROM accounts");
    bench.change();
    let account = bench.account;
    assert_eq!(
        bench.db(|db| providers::access(db, account)),
        MailAccess::Gmail
    );
    assert_eq!(
        bench.db(|db| providers::identity_of(db, account)).0,
        "google"
    );
    assert_eq!(
        bench.db(|db| providers::capabilities(db, account)),
        Capabilities::of(MailAccess::Gmail)
    );
    assert_eq!(bench.texts("SELECT key FROM entries_to_remove"), old);
    for table in [
        "account_servers",
        "message_sync",
        "mailbox_sync",
        "folder_list_sync",
        "message_arrivals",
        "folder_numberings",
    ] {
        assert_eq!(
            bench.count(&format!("SELECT count(*) FROM {table}")),
            0,
            "{table}"
        );
    }
    // There is nothing to change a second time.
    let with = bench.with.clone();
    let again = transaction(&mut bench.connection, path(), |db| {
        change(db, account, &with)
    });
    assert!(
        matches!(again, Err(StoreError::NoMailServers { .. })),
        "{again:?}"
    );
}

#[test]
fn what_waits_goes_on_in_gmails_words() {
    // Where it was, where the user put it, and what is sent for that.
    let cases: [(&str, &str, &[Place], &[&str]); 9] = [
        ("in", "travel", &[], &["Travel"]),
        ("in", "all", &[], &[]),
        ("in", "bin", &[Place::Bin, Place::Inbox], &[]),
        ("travel", "in", &[Place::Inbox], &[]),
        ("travel", "work", &[], &["Work"]),
        ("travel", "all", &[], &[]),
        ("travel", "bin", &[Place::Bin], &["Travel"]),
        ("all", "norway", &[], &["Travel/Norway"]),
        ("spam", "in", &[Place::Inbox], &[]),
    ];
    for (from, to, places, names) in cases {
        let mut bench = Bench::new();
        let number = bench.mail(from, 1);
        bench.move_to(number, to);
        bench.act(number, &MailAction::Read(false));
        bench.change();
        assert_eq!(
            bench.seen(1),
            (places.to_vec(), labels(names)),
            "{from} -> {to}"
        );
        assert!(!bench.shown(number).read, "{from} -> {to}");
        let server = bench.db(|db| overlay::at_server(db, number)).unwrap();
        let (_, _, at) = FOLDERS
            .into_iter()
            .find(|(name, ..)| *name == from)
            .unwrap();
        let there = match at {
            At::Place(place) => (vec![place], vec![]),
            At::Label(name) => (vec![], labels(&[name])),
            At::All | At::Nothing => (vec![], vec![]),
        };
        assert_eq!(
            seen(&server),
            there,
            "{from} -> {to}: the server is still told"
        );
        let Some(Work::Messages(work)) = bench.next() else {
            panic!("{from} -> {to}: nothing to send");
        };
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].server_id, id("1a"));
        assert!(work[0].sends.contains(&Send::Read(false)));
        assert!(
            work[0].sends.len() > 1,
            "{from} -> {to}: {:?}",
            work[0].sends
        );
    }
}

#[test]
fn what_was_under_way_is_asked_for_before_it_is_sent_again() {
    let mut bench = Bench::new();
    bench.mail("all", 1);
    let number = bench.mail("in", 1);
    bench.move_to(number, "travel");
    // It is sent, and no answer comes.
    let Some(Work::Messages(_)) = bench.next() else {
        panic!("nothing to send");
    };
    assert_eq!(bench.count("SELECT unsure FROM message_shadows"), 1);
    bench.sql("UPDATE message_shadows SET begun = 'a note', tries = 3, retry_at = 9999999999999;");
    bench.change();
    assert_eq!(bench.seen(1), (vec![], labels(&["Travel"])));
    assert_eq!(
        bench.count("SELECT begun IS NULL AND tries = 0 FROM message_shadows"),
        1
    );
    let Some(Work::Ask(asked)) = bench.next() else {
        panic!("it isn't asked for");
    };
    assert_eq!(asked, [id("1a")]);
    // The old way in had done it.
    let mut message = remote_message("1a", 1000);
    message.categories = vec![category("Travel")];
    let account = bench.account;
    let answer = Answer::There(Box::new(message), Whereabouts::Places(Places::default()));
    bench.db(|db| {
        let mut touched = Touched::default();
        queue::learn(db, account, &id("1a"), &answer, NOW, &mut touched)
    });
    assert_eq!(bench.count("SELECT count(*) FROM message_changes"), 0);
    assert_eq!(bench.next(), None, "nothing is sent twice");
    assert_eq!(bench.seen(1), (vec![], labels(&["Travel"])));
}

#[test]
fn a_move_that_nobody_knows_the_way_of_starts_where_the_user_took_it() {
    let mut bench = Bench::new();
    let number = bench.mail("travel", 1);
    bench.move_to(number, "in");
    // A page says that it left, and nobody has said where it is.
    bench.sql("UPDATE message_shadows SET folder_id = NULL, unsure = 1;");
    bench.change();
    let state = bench.shown(number);
    assert_eq!(state.folder, Some(bench.folders["in"].raw()));
    let changes = bench.db(|db| overlay::changes(db, number));
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(matches!(bench.next(), Some(Work::Ask(_))));
}

#[test]
fn what_was_done_to_two_rows_is_done_to_the_one() {
    let mut bench = Bench::new();
    let all = bench.mail("all", 1);
    let inbox = bench.mail("in", 1);
    let travel = bench.mail("travel", 1);
    bench.act(all, &MailAction::Read(false));
    bench.move_to(travel, "work");
    bench.move_to(inbox, "all");
    bench.change();
    let now = bench.now(1).unwrap();
    assert_eq!(bench.seen(1), (vec![], labels(&["Work"])));
    assert!(!bench.shown(now).read);
}

#[test]
fn undo_takes_back_a_move_into_a_folder_that_is_a_label_now() {
    let mut bench = Bench::new();
    let number = bench.mail("in", 1);
    bench.move_to(number, "travel");
    bench.change();
    assert_eq!(bench.seen(1), (vec![], labels(&["Travel"])));
    bench.db(|db| undo(db, None));
    assert_eq!(bench.seen(1), (vec![Place::Inbox], vec![]));
    assert_eq!(bench.count("SELECT count(*) FROM message_changes"), 0);
    assert_eq!(bench.next(), None);
}

#[test]
fn a_snoozed_mail_comes_back_at_its_time() {
    let mut bench = Bench::new();
    bench.mail("all", 1);
    let number = bench.mail("in", 1);
    let until = Timestamp::from_unix_millis(5_000_000);
    bench.act(number, &MailAction::Snooze(until));
    bench.change();
    assert_eq!(bench.seen(1).0, [Place::Snoozed]);
    assert_eq!(bench.texts("SELECT server_id FROM snoozes"), ["1a"]);
    assert_eq!(bench.db(|db| snooze::time_of(db, number)), Some(until));
    bench.db(|db| snooze::wake(db, until));
    assert_eq!(bench.seen(1).0, [Place::Inbox]);
}

#[test]
fn a_deletion_for_good_goes_on_under_the_new_id() {
    let mut bench = Bench::new();
    let number = bench.mail("bin", 1);
    let acted = bench.act(number, &MailAction::DeleteForever);
    let asked = acted.ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    bench.change();
    assert_eq!(bench.now(1), None);
    assert_eq!(
        bench.texts("SELECT server_id FROM message_deletions"),
        ["1a"]
    );
    // The bin is the one the user was asked about still, so it may be deleted there.
    let Some(Work::Deletions(work)) = bench.next() else {
        panic!("it is not deleted");
    };
    let folders: Vec<_> = work[0]
        .folders
        .iter()
        .map(|seen| seen.folder.as_str())
        .collect();
    assert_eq!(folders, ["TRASH"]);
}

/// The old way in had refused it, and the mail is back in the bin. The new names are nobody's move, so "Try again" still counts.
#[test]
fn a_refused_deletion_can_be_tried_again_under_the_new_id() {
    let mut bench = Bench::new();
    let number = bench.mail("bin", 1);
    let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let old = bench
        .texts("SELECT server_id FROM message_deletions")
        .remove(0);
    let message = remote_message(&old, 1000);
    let there = Answer::There(Box::new(message), Whereabouts::Folder(id("bin")));
    let refused = queue::DeletionResult::Refused(FailureReason::NotAllowed, None, there);
    let account = bench.account;
    bench.db(|db| {
        queue::deleted(
            db,
            account,
            &id(&old),
            &refused,
            NOW,
            &mut Touched::default(),
        )
    });
    bench.change();
    let failure = bench.db(actions::steps::failures).remove(0);
    let again = bench.db(|db| actions::try_again(db, failure.step, NOW));
    assert_eq!(again.done.unwrap().messages, 1);
    assert_eq!(
        bench.texts("SELECT server_id FROM message_deletions"),
        ["1a"]
    );
}

/// Somebody else's mailbox never gets into the account, whatever the caller looked at before.
#[test]
fn another_mailbox_is_refused() {
    let google = Bench::new().with.identity;
    let other = Identity::from_parts("mail_server", "imap.example.com/somebody.else").unwrap();
    let theirs = "somebody.else@example.com".parse().unwrap();
    let ours = Bench::new().with.address;
    for (identity, address) in [(google, theirs), (other, ours)] {
        let mut bench = Bench::new();
        let number = bench.mail("in", 1);
        (bench.with.identity, bench.with.address) = (identity, address);
        let (account, with) = (bench.account, bench.with.clone());
        let before = bench.texts("SELECT provider || identity || access FROM accounts");
        let refused = transaction(&mut bench.connection, path(), |db| {
            change(db, account, &with)
        });
        assert!(matches!(refused, Err(StoreError::AnotherMailbox { id }) if id == account));
        let after = bench.texts("SELECT provider || identity || access FROM accounts");
        assert_eq!(before, after);
        assert!(bench.shown(number).folder.is_some());
    }
}

/// Google has no calendar server of the user's own: the caller hears which there were.
#[test]
fn the_servers_of_calendars_are_told() {
    let mut bench = Bench::new();
    let calendars = my_mail_model::DavServer::new(
        "https://dav.example.com/",
        "me",
        my_mail_model::DavOrigin::Typed,
    )
    .unwrap();
    let servers = DavServers {
        calendars: Some(calendars),
        contacts: None,
    };
    let account = bench.account;
    bench.db(|db| dav_servers::write(db, account, &servers, false));
    let none = "INSERT INTO account_dav_declined SELECT id, 'contacts' FROM accounts";
    bench.sql(none);
    let done = bench.try_change();
    let OwnClientResult::Done {
        dav,
        moved,
        declined,
        ..
    } = done
    else {
        panic!("it is not done");
    };
    assert_eq!(dav, servers);
    // They were wanted from nowhere, so they are not to be asked for at Google either.
    assert!(declined.contacts && !declined.calendars);
    assert!(moved.calendars && !moved.contacts && !moved.mail);
    for table in ["account_dav_servers", "account_dav_declined"] {
        assert_eq!(bench.count(&format!("SELECT count(*) FROM {table}")), 0);
    }
}

/// A change to a contact that its server doesn't have yet would be lost with that server: the account keeps its way in until it is there.
#[test]
fn what_waits_for_the_users_own_servers_comes_first() {
    let mut bench = Bench::new();
    let contacts = my_mail_model::DavServer::new(
        "https://dav.example.com/",
        "me",
        my_mail_model::DavOrigin::Typed,
    )
    .unwrap();
    let servers = DavServers {
        calendars: None,
        contacts: Some(contacts),
    };
    let (account, with) = (bench.account, bench.with.clone());
    bench.db(|db| dav_servers::write(db, account, &servers, false));
    bench.sql(
        "INSERT INTO contact_places (account_id, remote_id, record, position) SELECT id, 'main', '{}', 0 FROM accounts;
         INSERT INTO contact_groups (account_id, place_id, remote_id, record, name) \
            SELECT account_id, id, 'board', '{}', 'Board' FROM contact_places;
         INSERT INTO item_changes (step, account_id, place_id, group_id, kind, call, state) \
            SELECT 2, account_id, place_id, id, 'contact', '{}', 'held' FROM contact_groups;",
    );
    let not_yet = |in_calendars| OwnClientResult::NotYet(NotYet::ItemsUnderWay { in_calendars });
    assert_eq!(bench.db(|db| change(db, account, &with)), not_yet(false));
    assert_eq!(bench.db(|db| dav_servers::read(db, account)), servers);
    bench.sql(
        "INSERT INTO item_changes (step, account_id, kind, call, state) \
         SELECT 3, id, 'event', '{}', 'held' FROM accounts;",
    );
    assert_eq!(bench.db(|db| change(db, account, &with)), not_yet(true));
    bench.sql("DELETE FROM item_changes WHERE kind <> 'contact';");
    assert_eq!(bench.count("SELECT count(*) FROM item_changes"), 1);
    bench.sql("DELETE FROM item_changes;");
    let done = bench.db(|db| change(db, account, &with));
    let OwnClientResult::Done { dav, moved, .. } = done else {
        panic!("{done:?}");
    };
    assert_eq!(dav, servers);
    assert!(moved.contacts && !moved.calendars);
}

/// Copies in the Inbox and in Sent, both with changes that wait: what the user said last is that it sleeps.
#[test]
fn a_mail_that_was_snoozed_again_sleeps_on() {
    let mut bench = Bench::new();
    let (inbox, sent) = (bench.mail("in", 1), bench.mail("sent", 1));
    let last = Timestamp::from_unix_millis(9_500_000);
    bench.act(
        inbox,
        &MailAction::Snooze(Timestamp::from_unix_millis(9_000_000)),
    );
    bench.act(sent, &MailAction::Archive);
    bench.act(inbox, &MailAction::Snooze(last));
    bench.change();
    let row = bench.now(1).unwrap();
    assert_eq!(bench.db(|db| snooze::time_of(db, row)), Some(last));
}

/// A mail had its turn, and is not where it was at the old way in: nobody can say its new id. When it comes under that, it had its turn still.
#[test]
fn a_mail_whose_old_id_is_gone_has_no_second_turn() {
    for is_the_same in [true, false] {
        let mut bench = Bench::new();
        let account = bench.account.to_string();
        let rule = Rule::<RuleFolder> {
            name: "R".to_owned(),
            tests: Vec::new(),
            one_is_enough: false,
            exceptions: Vec::new(),
            actions: vec![RuleAction::MarkRead],
            stops: false,
        };
        let text = rule.to_stored().unwrap();
        bench
            .connection
            .execute(
                "INSERT INTO rules (account_id, at_server, place, name, rule, is_on, since) VALUES (?1, 0, 0, 'R', ?2, 1, 500)",
                params![account, text],
            )
            .unwrap();
        let had = MessageId::from_raw(bench.mail("in", 1)).unwrap();
        bench.db(|db| {
            rules::mark_anew(db, &account, [(had, 55)].into_iter(), std::iter::empty())?;
            db.run("DELETE FROM rule_mail", [])
        });
        bench.with.messages.insert(id("in.1.1"), None);
        bench.change();
        let received = if is_the_same { 1000 } else { 7000 };
        let mut message = remote_message("1a", received);
        message.subject = remote_message("in.1.1", 1000).subject;
        let page = MailboxPage {
            changes: vec![MailboxChange::Upsert {
                message: Box::new(message),
                internet_id: None,
                place: Whereabouts::Places(Places::from_iter([Place::Inbox])),
            }],
            cursor: DeltaCursor::Next("more".parse().unwrap()),
        };
        mailbox_sync::apply(&mut bench.connection, path(), bench.account, page, NOW).unwrap();
        let waiting = bench.count("SELECT count(*) FROM rule_mail");
        assert_eq!(waiting, i64::from(!is_the_same));
    }
}

#[test]
fn categories_that_were_keywords_become_labels() {
    let mut bench = Bench::new();
    bench.mail("all", 1);
    bench.mail_as("in", 1, |message| {
        message.categories = vec![category("Family"), category("Work")];
    });
    let other = bench.mail_as("in", 2, |message| {
        message.categories = vec![category("Old")];
    });
    // The user took this one away, and that waits.
    bench.act(
        other,
        &MailAction::Categories {
            add: vec![],
            remove: vec![category("Old")],
        },
    );
    bench.change();
    assert_eq!(
        bench.seen(1),
        (vec![Place::Inbox], labels(&["Family", "Work"]))
    );
    assert_eq!(bench.seen(2), (vec![Place::Inbox], vec![]));
    let server = bench.now(1).unwrap();
    let server = bench.db(|db| overlay::at_server(db, server)).unwrap();
    assert_eq!(
        seen(&server),
        (vec![Place::Inbox], vec![]),
        "Gmail doesn't have them yet"
    );
    let made = "SELECT name FROM categories WHERE server_id IS NULL AND step_id IS NOT NULL";
    assert_eq!(bench.texts(made), ["Family"]);
    assert_eq!(bench.count("SELECT count(*) FROM message_changes"), 1);
    assert_eq!(
        bench.count("SELECT count(*) FROM action_steps WHERE undoable = 1"),
        1,
        "only what the user did can be undone"
    );
}

#[test]
fn the_rules_here_go_on_with_gmails_folders_and_labels() {
    let mut bench = Bench::new();
    let folder = |name: &str| RuleFolder {
        id: Some(bench.folders[name]),
        server: None,
        name: my_mail_model::FolderName::new("As it was"),
    };
    let rules = [
        vec![RuleAction::MoveTo(folder("travel"))],
        vec![RuleAction::MoveTo(folder("bin")), RuleAction::MarkRead],
        vec![
            RuleAction::Categorise(vec!["Red".into(), "WORK".into()]),
            RuleAction::CopyTo(folder("work")),
            RuleAction::CopyTo(folder("norway")),
        ],
        vec![RuleAction::MoveTo(folder("starred"))],
        vec![RuleAction::MarkRead],
    ];
    let account = bench.account.to_string();
    for (place, actions) in (0_i64..).zip(rules) {
        let rule = Rule {
            name: "R".into(),
            tests: Vec::new(),
            one_is_enough: false,
            exceptions: Vec::new(),
            actions,
            stops: false,
        };
        bench
            .connection
            .execute(
                "INSERT INTO rules (account_id, at_server, place, name, rule, is_on) VALUES (?1, 0, ?2, 'R', ?3, 1)",
                params![account, place, rule.to_stored().unwrap()],
            )
            .unwrap();
    }
    let starred = bench.folders["starred"];
    bench.change();
    let folder_at = |bench: &Bench, server_id: &str| {
        let id = bench
            .connection
            .query_row(
                "SELECT id FROM folders WHERE server_id = ?1",
                [server_id],
                |row| row.get(0),
            )
            .unwrap();
        FolderId::from_raw(id).unwrap()
    };
    let (all, bin) = (
        folder_at(&bench, "my-mail:all-mail"),
        folder_at(&bench, "TRASH"),
    );
    let account = bench.account;
    let kept = bench.db(|db| rules::list(db, account));
    let said: Vec<Vec<String>> = kept
        .iter()
        .map(|kept| {
            let one = |action: &RuleAction<RuleFolder>| match action {
                RuleAction::MoveTo(to) if to.id == Some(all) => "to all mail".to_owned(),
                RuleAction::MoveTo(to) if to.id == Some(bin) => "to the bin".to_owned(),
                RuleAction::MoveTo(to) if to.id == Some(starred) => "to what is gone".to_owned(),
                RuleAction::Categorise(names) => names.join(", "),
                RuleAction::MarkRead => "read".to_owned(),
                _ => "something else".to_owned(),
            };
            kept.rule.actions.iter().map(one).collect()
        })
        .collect();
    let expected = [
        vec!["Travel", "to all mail"],
        vec!["to the bin", "read"],
        vec!["Red, WORK, Travel/Norway"],
        vec!["to what is gone"],
        vec!["read"],
    ];
    assert_eq!(said, expected);
    assert_eq!(kept[3].problem, Some(crate::RuleProblem::FolderGone));
    assert!(kept.iter().all(|kept| kept.is_on));
    assert_eq!(kept.iter().filter(|kept| kept.problem.is_some()).count(), 1);
    // Only those that say something else began anew.
    assert_eq!(
        bench.texts("SELECT version || '' FROM rules ORDER BY place"),
        ["1", "1", "1", "0", "0"]
    );
}

#[test]
fn a_mail_has_its_turn_with_the_rules_once() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    let rule = Rule::<RuleFolder> {
        name: "R".into(),
        tests: Vec::new(),
        one_is_enough: false,
        exceptions: Vec::new(),
        actions: vec![RuleAction::MarkRead],
        stops: false,
    };
    bench
        .connection
        .execute(
            "INSERT INTO rules (account_id, at_server, place, name, rule, is_on, since) VALUES (?1, 0, 0, 'R', ?2, 1, 2000)",
            params![account, rule.to_stored().unwrap()],
        )
        .unwrap();
    // One from before the rule, one that had its turn, and one that waits, each with its copy in All Mail.
    for mail in 1..=3 {
        bench.mail("all", mail);
        bench.mail("in", mail);
    }
    assert_eq!(bench.count("SELECT count(*) FROM rule_mail"), 2);
    let (second, third) = (
        bench.number("in.1.2").unwrap(),
        bench.number("in.1.3").unwrap(),
    );
    bench.sql(&format!(
        "UPDATE rule_mail SET tries = 2, retry_at = 7 WHERE message_id = {third}"
    ));
    let had = MessageId::from_raw(second).unwrap();
    bench.db(|db| rules::mark_anew(db, &account, [(had, 55)].into_iter(), std::iter::empty()));
    bench.sql(&format!(
        "DELETE FROM rule_mail WHERE message_id = {second}"
    ));

    bench.change();
    let row = |bench: &Bench, mail| bench.now(mail).unwrap();
    assert_eq!(
        bench.texts("SELECT message_id || ' ' || tries || ' ' || retry_at FROM rule_mail"),
        [format!("{} 2 7", row(&bench, 3))]
    );
    assert_eq!(
        bench.texts("SELECT marked_at || '' FROM rule_marks"),
        ["55"]
    );
    // It goes and comes back as a new row, as when somebody moves it: it is known. One that never came is new.
    let again = |bench: &mut Bench, mail: u32| {
        let server_id = format!("{mail:x}a");
        if let Some(id) = bench.now(mail) {
            bench.db(|db| messages::delete(db, id));
        }
        let page = MailboxPage {
            changes: vec![MailboxChange::Upsert {
                message: Box::new(remote_message(&server_id, i64::from(mail) * 1000)),
                internet_id: None,
                place: Whereabouts::Places(Places::from_iter([Place::Inbox])),
            }],
            cursor: DeltaCursor::Next("more".parse().unwrap()),
        };
        mailbox_sync::apply(&mut bench.connection, path(), bench.account, page, NOW).unwrap();
    };
    again(&mut bench, 2);
    again(&mut bench, 4);
    let mut waiting = [row(&bench, 3), row(&bench, 4)];
    waiting.sort_unstable();
    assert_eq!(
        bench.texts("SELECT message_id || '' FROM rule_mail ORDER BY message_id"),
        waiting.map(|id| id.to_string())
    );
}

#[test]
fn the_text_and_the_files_of_any_row_stay() {
    let mut bench = Bench::new();
    let all = bench.mail("all", 1);
    let inbox = bench.mail("in", 1);
    bench.sql(&format!(
        "INSERT INTO contents (hash, size) VALUES (zeroblob(32), 5); \
         INSERT INTO message_bodies (message_id, revision, kind, content, reply_to, bcc, used_at) \
           SELECT id, body_revision, 0, zeroblob(32), '[]', '[]', 7 FROM messages WHERE id = {all}; \
         INSERT INTO message_attachments (message_id, position, server_id, kind, name, file_name, media_type, size, is_inline, content) \
           VALUES ({all}, 0, '2', 0, 'a', 'a', 'image/png', 5, 0, zeroblob(32));"
    ));
    bench.change();
    let current = "SELECT b.message_id FROM message_bodies AS b JOIN messages AS m ON m.id = b.message_id \
                   WHERE b.revision = m.body_revision";
    assert_eq!(bench.count(current), inbox);
    assert_eq!(
        bench.count("SELECT message_id FROM message_attachments"),
        inbox
    );
}

#[test]
fn a_mail_the_old_way_in_has_no_more_goes() {
    let mut bench = Bench::new();
    bench.mail("in", 1);
    bench.mail("in", 2);
    bench.with.messages.insert(id("in.1.1"), None);
    bench.change();
    assert_eq!(bench.count("SELECT count(*) FROM messages"), 1);
    assert!(bench.now(2).is_some());
}

#[test]
fn drafts_keep_their_words_and_go_on_at_their_copy() {
    let mut bench = Bench::new();
    bench.mail("drafts", 1);
    bench.mail("drafts", 2);
    bench.with.messages.insert(id("drafts.1.2"), None);
    bench.sql(
        "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, saved_revision, server_id, asked, changed_at) VALUES \
         (1, '{account}', 'one', '{\"answers\": {\"account\": \"{account}\", \"message\": 3, \"server_id\": \"in.1.9\"}}', 'first', 2, 1, 'drafts.1.1', 0, 5), \
         (2, '{account}', 'two', '{}', 'second', 2, 1, 'drafts.1.2', 0, 5);",
    );
    let account = bench.account;
    let missing = bench.db(|db| needs(db, &account.to_string(), &bench_folders(), &HashMap::new()));
    assert_eq!(
        missing.messages,
        [id("drafts.1.1"), id("drafts.1.2"), id("in.1.9")]
    );
    bench.with.messages.insert(
        id("in.1.9"),
        Some(IdsAtGmail {
            message: id("9a"),
            conversation: None,
        }),
    );
    bench.change();
    assert_eq!(
        bench.texts("SELECT body || ':' || coalesce(server_id, '-') FROM drafts ORDER BY id"),
        ["first:1a", "second:-"]
    );
    assert_eq!(
        bench.texts("SELECT json_extract(fields, '$.answers.server_id') FROM drafts WHERE id = 1"),
        ["9a"]
    );
}

fn bench_folders() -> HashMap<ServerId, FolderAtGmail> {
    FOLDERS
        .iter()
        .map(|(token, _, at)| (id(token), at.written()))
        .collect()
}

#[test]
fn what_nobody_named_is_said_and_nothing_changes() {
    let mut bench = Bench::new();
    bench.mail("in", 1);
    bench.with.messages.clear();
    bench.with.folders.remove(&id("work"));
    let OwnClientResult::Missing(missing) = bench.try_change() else {
        panic!("it changed");
    };
    assert!(!missing.is_empty());
    assert_eq!(missing.folders, [id("work")]);
    assert_eq!(missing.messages, [id("in.1.1")]);
    assert_eq!(missing.snoozed, Some(id("snoozed")));
    assert!(bench.number("in.1.1").is_some());
    let account = bench.account;
    assert_eq!(
        bench.db(|db| providers::access(db, account)),
        MailAccess::Imap
    );
}

#[test]
fn what_only_the_old_way_in_can_end_is_waited_for() {
    let under_way = [
        "UPDATE folders SET server_id = server_id; INSERT INTO folder_changes (folder_id, step_id, renamed, server_name, server_hidden) \
         SELECT id, 1, 1, 'x', 0 FROM folders WHERE server_id = 'work';",
        "INSERT INTO categories (account_id, name_key, name, wanted, step_id) VALUES ('{account}', 'x', 'X', 1, 1);",
        "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, saved_revision, asked, changed_at) \
         VALUES (1, '{account}', 'one', '{}', '', 1, 0, 1, 5);",
        "INSERT INTO read_marks SELECT id, 5, 1 FROM folders WHERE server_id = 'travel';",
    ];
    for sql in under_way {
        let mut bench = Bench::new();
        bench.sql(sql);
        assert_eq!(
            bench.try_change(),
            OwnClientResult::NotYet(NotYet::ChangesUnderWay),
            "{sql}"
        );
    }
    // "Mark all as read" of a place goes over.
    let mut bench = Bench::new();
    bench.sql("INSERT INTO read_marks SELECT id, 5, 1 FROM folders WHERE server_id = 'in';");
    bench.change();
    assert_eq!(bench.count("SELECT count(*) FROM read_marks"), 1);

    // One that is being changed and isn't where it was: the old way in has to look for it.
    let mut bench = Bench::new();
    let number = bench.mail("in", 1);
    bench.act(number, &MailAction::Read(false));
    bench.with.messages.insert(id("in.1.1"), None);
    assert_eq!(
        bench.try_change(),
        OwnClientResult::NotYet(NotYet::ChangesUnderWay)
    );

    let mut bench = Bench::new();
    bench.sql(
        "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, saved_revision, asked, changed_at) \
         VALUES (1, '{account}', 'one', '{}', '', 1, 0, 0, 5); \
         INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at) VALUES (1, 'sending', 1, 1, 0, 5);",
    );
    assert_eq!(
        bench.try_change(),
        OwnClientResult::NotYet(NotYet::MailMayBeOut)
    );
    // One that hasn't left goes on.
    bench.sql("UPDATE outbox SET state = 'queued';");
    bench.change();
    assert_eq!(bench.count("SELECT count(*) FROM outbox"), 1);
}

#[test]
fn it_is_refused_for_others() {
    let mut bench = Bench::new();
    let with = bench.with.clone();
    let microsoft = crate::testing::add_account(&mut bench.connection, 3).id;
    let refused = transaction(&mut bench.connection, path(), |db| {
        change(db, microsoft, &with, false)
    });
    assert!(
        matches!(refused, Err(StoreError::NoMailServers { .. })),
        "{refused:?}"
    );

    // The same mailbox is here twice.
    let other = mailbox(&bench.connection, 2, "google", "gmail");
    bench
        .connection
        .execute(
            "UPDATE accounts SET identity = ?2 WHERE id = ?1",
            [other.to_string(), with.identity.key()],
        )
        .unwrap();
    let account = bench.account;
    let refused = transaction(&mut bench.connection, path(), |db| {
        change(db, account, &with)
    });
    assert!(
        matches!(refused, Err(StoreError::AlreadyAdded { existing }) if existing == other),
        "{refused:?}"
    );
    assert_eq!(
        bench.count("SELECT count(*) FROM folders WHERE server_id = 'in'"),
        1,
        "nothing changed"
    );

    // Not all of Gmail's folders were read.
    let mut bench = Bench::new();
    bench
        .with
        .places
        .retain(|folder| folder.role != FolderRole::Archive);
    let (account, with) = (bench.account, bench.with.clone());
    let refused = transaction(&mut bench.connection, path(), |db| {
        change(db, account, &with)
    });
    assert!(matches!(refused, Err(StoreError::NoAllMail)), "{refused:?}");
}

#[test]
fn a_folder_that_was_not_shown_there_is_made_and_a_label_that_is_gone_leaves_its_mail() {
    let mut bench = Bench::new();
    // "All Mail" can be hidden from mail programs.
    let all = bench.folders["all"];
    bench.sql(&format!("DELETE FROM folders WHERE id = {};", all.raw()));
    bench
        .with
        .places
        .retain(|folder| folder.role != FolderRole::Regular);
    let number = bench.mail("travel", 1);
    let snoozed = bench.mail("snoozed", 2);
    bench.change();
    let archive = bench.count("SELECT id FROM folders WHERE role = 'archive'");
    assert_eq!(bench.shown(number).folder, Some(archive));
    assert_eq!(bench.shown(snoozed).folder, Some(archive));
    assert_eq!(bench.seen(2), (vec![], vec![]));
    assert_eq!(bench.count("SELECT count(*) FROM snoozed_folders"), 0);
}

#[test]
fn whom_a_list_names_follows_what_its_folder_is_now() {
    // The user had said that a label is the folder for sent mail.
    let mut bench = Bench::new();
    bench.sql(
        "UPDATE folders SET role = 'regular' WHERE server_id = 'sent'; \
         UPDATE folders SET role = 'sent_items' WHERE server_id = 'work';",
    );
    let work = bench.mail("work", 1);
    let sent = bench.mail("sent", 2);
    bench.change();
    let key = |bench: &Bench, id: i64| {
        bench.texts(&format!(
            "SELECT correspondent_key FROM messages WHERE id = {id}"
        ))
    };
    assert_eq!(key(&bench, work), ["sender"]);
    assert_eq!(key(&bench, sent), ["reader"]);
}

// ----- Any mailbox, and anything done to it -----

/// The folders a move can go into.
const TARGETS: [&str; 7] = ["in", "bin", "spam", "all", "travel", "norway", "work"];

#[derive(Debug, Clone)]
struct OneMail {
    /// Which of [`FOLDERS`] it is in.
    copies: Vec<usize>,
    read: bool,
    /// What the user does to one of its rows: the row, the moves, and whether it is marked as read or unread last.
    done: Option<(prop::sample::Index, Vec<usize>, Option<bool>)>,
}

fn mails() -> impl Strategy<Value = Vec<OneMail>> {
    let copies = prop::sample::subsequence((0..FOLDERS.len()).collect::<Vec<_>>(), 1..5);
    let done = (
        any::<prop::sample::Index>(),
        prop::collection::vec(0..TARGETS.len(), 0..4),
        any::<Option<bool>>(),
    );
    let one = (copies, any::<bool>(), prop::option::of(done))
        .prop_map(|(copies, read, done)| OneMail { copies, read, done });
    prop::collection::vec(one, 1..8)
}

fn at(name: &str) -> At {
    FOLDERS.iter().find(|(one, ..)| *one == name).unwrap().2
}

/// What Gmail has of a mail with these copies.
fn at_gmail(copies: &[usize]) -> (Places, Vec<String>) {
    let (mut places, mut labels) = (Places::default(), Vec::new());
    for copy in copies {
        match FOLDERS[*copy].2 {
            At::Place(place) => places = places.with([place].into_iter().collect()),
            At::Label(name) => labels.push(name.to_owned()),
            At::All | At::Nothing => {}
        }
    }
    labels.sort();
    (places, labels)
}

/// What a move of the copy in `from` makes of it, written apart from the code it is to prove.
fn moved(server: &(Places, Vec<String>), from: At, to: At) -> (Places, Vec<String>) {
    let (mut places, mut labels) = server.clone();
    let into_place = match (from, to) {
        (_, At::Place(place)) => Some(Some(place)),
        (At::Place(_), At::Label(_)) => Some(None),
        (At::Label(_), At::All) | (_, At::Label(_)) => None,
        _ => Some(None),
    };
    if let Some(place) = into_place {
        places = places.moved_into(place);
    }
    if let At::Label(name) = from
        && !matches!(to, At::Place(Place::Bin | Place::Spam))
    {
        labels.retain(|one| one != name);
    }
    if let At::Label(name) = to
        && !labels.iter().any(|one| one == name)
    {
        labels.push(name.to_owned());
    }
    labels.sort();
    (places, labels)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    #[test]
    fn any_mailbox_is_the_same_mailbox_afterwards(mails in mails()) {
        let mut bench = Bench::new();
        let mut expected = Vec::new();
        for (number, mail) in (1_u32..).zip(&mails) {
            let rows: Vec<i64> = mail
                .copies
                .iter()
                .map(|copy| {
                    bench.mail_as(FOLDERS[*copy].0, number, |message| {
                        message.read = mail.read;
                        message.classification = Classification::Focused;
                    })
                })
                .collect();
            let server = at_gmail(&mail.copies);
            let mut then = (server.clone(), mail.read);
            if let Some((row, moves, read)) = &mail.done {
                let which = row.index(rows.len());
                let from = FOLDERS[mail.copies[which]].2;
                for to in moves {
                    bench.move_to(rows[which], TARGETS[*to]);
                }
                if let Some(read) = read {
                    bench.act(rows[which], &MailAction::Read(*read));
                    then.1 = *read;
                }
                let last = moves.last().map(|to| at(TARGETS[*to]));
                if let Some(to) = last.filter(|to| *to != from) {
                    then.0 = moved(&server, from, to);
                }
            }
            expected.push((server, then));
        }
        bench.change();
        prop_assert_eq!(bench.count("SELECT count(*) FROM messages"), i64::try_from(mails.len()).unwrap());
        for (mail, (server, then)) in (1_u32..).zip(expected) {
            let row = bench.now(mail).unwrap();
            let there = bench.db(|db| overlay::at_server(db, row)).unwrap();
            let shown = bench.shown(row);
            let read = |state: &State| {
                let mut labels = state.categories.clone();
                labels.sort();
                (state.labels.unwrap().places, labels)
            };
            prop_assert_eq!(read(&there), server, "mail {}: what the server has", mail);
            prop_assert_eq!((read(&shown), shown.read), then, "mail {}: what is shown", mail);
            // The folder is the one that shows its places, and no change waits that is done.
            prop_assert_eq!(shown.folder, shown.labels.unwrap().folder());
            prop_assert_eq!(
                bench.db(|db| overlay::is_changing(db, row)),
                there != shown
            );
        }
        let bad = bench.texts("SELECT \"table\" FROM pragma_foreign_key_check");
        prop_assert!(bad.is_empty(), "{:?}", bad);
    }
}

// ----- Folders that become labels, by the same way in -----

/// The folders of the old way in that are labels, and what each is called.
const LABELS: [(&str, &str); 3] = [
    ("travel", "Travel"),
    ("norway", "Travel/Norway"),
    ("work", "Work"),
];

impl Bench {
    /// The account is followed by its labels from now on: what the next round of the folder list says.
    fn turn(&mut self) -> folders::FoldersApplied {
        let labels =
            LABELS.map(|(token, name)| FolderChange::BecameLabel(id(token), category(name)));
        let mut changes = vec![FolderChange::Remove(id("starred"))];
        changes.extend(labels);
        let page = FolderPage {
            changes,
            cursor: DeltaCursor::Done("list".parse().unwrap()),
        };
        let account = self.account;
        let applied = folders::apply(&mut self.connection, path(), account, page, NOW).unwrap();
        let can = Capabilities {
            sync_scope: SyncScope::Mailbox,
            tags: my_mail_model::Tags::Labels,
            ..Capabilities::IMAP
        };
        self.db(|db| providers::write_capabilities(db, account, &can));
        applied
    }

    /// The server says what mail `mail` is called now, which was asked for as `old`, and how it is.
    fn is_now(&mut self, old: &str, mail: u32, places: &[Place], names: &[&str]) {
        let mut message = remote_message(&format!("all.1.{mail}"), i64::from(mail) * 1000);
        message.categories = names.iter().map(|name| category(name)).collect();
        let place = Whereabouts::Places(places.iter().copied().collect());
        let answer = Answer::There(Box::new(message), place);
        let account = self.account;
        self.db(|db| queue::learn(db, account, &id(old), &answer, NOW, &mut Touched::default()));
    }

    fn sends(&mut self) -> Vec<Send> {
        match self.next() {
            Some(Work::Messages(mut work)) if work.len() == 1 => work.remove(0).sends,
            other => panic!("not one message to send: {other:?}"),
        }
    }

    fn failures(&mut self) -> Vec<FailureReason> {
        let failures = self.db(actions::steps::failures);
        failures.iter().map(|failure| failure.reason).collect()
    }
}

#[test]
fn what_waits_in_a_folder_that_becomes_a_label_goes_on() {
    let mut bench = Bench::new();
    let one = bench.mail("travel", 1);
    let other = bench.mail("travel", 2);
    let all = bench.mail("all", 1);
    bench.act(one, &MailAction::Read(false));
    let applied = bench.turn();
    assert_eq!(applied.removed.len(), 4);
    assert!(!applied.again);
    // The one with nothing to do comes in with the mailbox, once.
    assert_eq!(bench.number("travel.1.2"), None);
    let sql = format!("SELECT count(*) FROM messages WHERE id = {other}");
    assert_eq!(bench.count(&sql), 0);
    assert_eq!(bench.number("travel.1.1"), Some(one));
    assert_eq!(bench.shown(one).folder, Some(bench.folders["all"].raw()));
    assert!(
        applied
            .touched
            .messages
            .contains(&MessageId::from_raw(one).unwrap())
    );
    // Nobody knows by this name any more where it is.
    assert_eq!(bench.next(), Some(Work::Ask(vec![id("travel.1.1")])));
    bench.is_now("travel.1.1", 1, &[Place::Inbox], &["Travel"]);
    assert_eq!(bench.number("all.1.1"), Some(one));
    let sql = format!("SELECT count(*) FROM messages WHERE id = {all}");
    assert_eq!(bench.count(&sql), 0, "it is here once");
    assert_eq!(
        seen(&bench.shown(one)),
        (vec![Place::Inbox], labels(&["Travel"]))
    );
    assert_eq!(bench.sends(), [Send::Read(false)]);
    assert_eq!(bench.failures(), []);
}

#[test]
fn a_move_that_waits_is_one_of_labels_where_folders_become_labels() {
    // Where it was, where the user put it; the places and labels it has at the server then, and those it is to have.
    type Has<'a> = (&'a [Place], &'a [&'a str]);
    let cases: [(&str, &str, Has<'_>, Has<'_>); 6] = [
        ("in", "travel", (&[Place::Inbox], &[]), (&[], &["Travel"])),
        ("travel", "in", (&[], &["Travel"]), (&[Place::Inbox], &[])),
        ("travel", "work", (&[], &["Travel"]), (&[], &["Work"])),
        ("all", "norway", (&[], &[]), (&[], &["Travel/Norway"])),
        (
            "travel",
            "bin",
            (&[], &["Travel"]),
            (&[Place::Bin], &["Travel"]),
        ),
        // Nothing of this is new.
        ("in", "all", (&[Place::Inbox], &[]), (&[], &[])),
    ];
    for (from, to, there, wanted) in cases {
        let context = format!("{from} -> {to}");
        let mut bench = Bench::new();
        let number = bench.mail(from, 1);
        bench.move_to(number, to);
        bench.turn();
        let old = format!("{from}.1.1");
        assert_eq!(bench.number(&old), Some(number), "{context}");
        if from == "travel" || to != "all" {
            assert_eq!(bench.next(), Some(Work::Ask(vec![id(&old)])), "{context}");
        }
        bench.is_now(&old, 1, there.0, there.1);
        assert_eq!(
            seen(&bench.shown(number)),
            (wanted.0.to_vec(), labels(wanted.1)),
            "{context}"
        );
        assert!(!bench.sends().is_empty(), "{context}");
        // It can be taken back, and then nothing is sent.
        bench.db(|db| undo(db, None));
        bench.is_now("all.1.1", 1, there.0, there.1);
        assert_eq!(
            seen(&bench.shown(number)),
            (there.0.to_vec(), labels(there.1)),
            "{context}"
        );
        assert_eq!(bench.next(), None, "{context}");
        assert_eq!(bench.failures(), [], "{context}");
    }
}

/// Without a size nobody can say which mail it is by now, and without an archive nobody can say where it is: it goes with its folder, and the user
/// hears of it.
#[test]
fn what_cannot_be_found_again_is_told() {
    for is_known in [false, true] {
        let mut bench = Bench::new();
        let one = bench.mail_as("travel", 1, |message| {
            if !is_known {
                message.size = None;
            }
        });
        let moved = bench.mail_as("in", 2, |message| {
            if !is_known {
                message.size = None;
            }
        });
        bench.act(one, &MailAction::Read(false));
        bench.move_to(moved, "travel");
        if is_known {
            bench.sql("UPDATE folders SET role = 'regular' WHERE server_id = 'all'");
        }
        bench.turn();
        assert_eq!(bench.number("travel.1.1"), None);
        assert_eq!(
            bench.shown(moved).folder,
            Some(bench.folders["in"].raw()),
            "it is back where it was"
        );
        assert_eq!(bench.failures(), [FailureReason::FolderGone; 2]);
        assert_eq!(bench.next(), None);
    }
}

/// The list names the folder with every message anew in the same page, whatever role it had here.
#[test]
fn the_archive_can_be_new_with_the_labels() {
    let mut bench = Bench::new();
    let one = bench.mail("travel", 1);
    bench.act(one, &MailAction::Read(false));
    bench.sql("UPDATE folders SET role = 'regular' WHERE server_id = 'all'");
    let page = FolderPage {
        changes: vec![
            FolderChange::BecameLabel(id("travel"), category("Travel")),
            FolderChange::Upsert(remote_folder("all", FolderRole::Archive)),
        ],
        cursor: DeltaCursor::Done("list".parse().unwrap()),
    };
    let account = bench.account;
    folders::apply(&mut bench.connection, path(), account, page, NOW).unwrap();
    assert_eq!(bench.shown(one).folder, Some(bench.folders["all"].raw()));
}

#[test]
fn a_change_of_the_folder_itself_is_told_when_it_becomes_a_label() {
    let mut bench = Bench::new();
    let travel = bench.folders["travel"];
    let named = actions::organise::Rearranged::Named("Journeys");
    bench
        .db(|db| actions::change_folder(db, travel, named))
        .unwrap();
    bench.turn();
    assert_eq!(bench.failures(), [FailureReason::FolderGone]);
    assert_eq!(bench.next(), None);
}

#[test]
fn a_deletion_for_good_knows_its_mail_where_folders_become_labels() {
    let mut bench = Bench::new();
    let number = bench.mail("travel", 1);
    // Out of the folder itself, as "Delete for good" does.
    let asked = bench.act(number, &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    bench.turn();
    let Some(Work::Deletions(work)) = bench.next() else {
        panic!("it is forgotten");
    };
    assert_eq!(work[0].server_id, id("travel.1.1"));
    let facts = work[0].facts.as_ref().unwrap();
    assert_eq!(facts.received_at, Timestamp::from_unix_millis(1000));
    assert_eq!(facts.size, 1000);
}

#[test]
fn the_rules_here_name_the_label_a_folder_became() {
    let mut bench = Bench::new();
    let folder = |name: &str| RuleFolder {
        id: Some(bench.folders[name]),
        server: None,
        name: my_mail_model::FolderName::new("As it was"),
    };
    let rules = [
        vec![RuleAction::MoveTo(folder("travel"))],
        vec![RuleAction::CopyTo(folder("norway")), RuleAction::MarkRead],
        vec![RuleAction::MoveTo(folder("bin"))],
        vec![RuleAction::MoveTo(folder("starred"))],
    ];
    let account = bench.account.to_string();
    for (place, actions) in (0_i64..).zip(rules) {
        let rule = Rule {
            name: "R".into(),
            tests: Vec::new(),
            one_is_enough: false,
            exceptions: Vec::new(),
            actions,
            stops: false,
        };
        bench
            .connection
            .execute(
                "INSERT INTO rules (account_id, at_server, place, name, rule, is_on) VALUES (?1, 0, ?2, 'R', ?3, 1)",
                params![account, place, rule.to_stored().unwrap()],
            )
            .unwrap();
    }
    bench.turn();
    let account = bench.account;
    let kept = bench.db(|db| rules::list(db, account));
    let to = |name: &str| Some(bench.folders[name]);
    assert!(matches!(
        kept[0].rule.actions.as_slice(),
        [RuleAction::Categorise(names), RuleAction::MoveTo(all)]
            if names == &["Travel"] && all.id == to("all")
    ));
    assert!(matches!(
        kept[1].rule.actions.as_slice(),
        [RuleAction::Categorise(names), RuleAction::MarkRead] if names == &["Travel/Norway"]
    ));
    assert!(matches!(
        kept[2].rule.actions.as_slice(),
        [RuleAction::MoveTo(bin)] if bin.id == to("bin")
    ));
    let problems: Vec<_> = kept.iter().map(|kept| kept.problem).collect();
    assert_eq!(
        problems,
        [None, None, None, Some(crate::RuleProblem::FolderGone)]
    );
    assert_eq!(
        bench.texts("SELECT version || '' FROM rules ORDER BY place"),
        ["1", "1", "0", "0"]
    );
}

/// By its name nobody can tell whose the folder is.
#[test]
fn the_folder_of_snoozed_mail_is_ours_when_we_made_it_or_use_it() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    let ours = |bench: &mut Bench| bench.db(|db| organise::own_snoozed_folder(db, &account));
    assert_eq!(ours(&mut bench), None, "the user's own");
    let number = bench.mail("in", 1);
    let until = Timestamp::from_unix_millis(5_000_000);
    bench.act(number, &MailAction::Snooze(until));
    assert_eq!(ours(&mut bench), Some(id("snoozed")), "a mail sleeps in it");
    bench.db(|db| snooze::wake(db, until));
    assert_eq!(ours(&mut bench), None);
    bench.sql("UPDATE folders SET made_here = 1 WHERE server_id = 'snoozed'");
    assert_eq!(ours(&mut bench), Some(id("snoozed")));
    // Not made at the server yet.
    let made = ServerId::provisional(1);
    bench.sql(&format!(
        "UPDATE folders SET server_id = '{}' WHERE server_id = 'snoozed'",
        made.as_str()
    ));
    assert_eq!(ours(&mut bench), None);
    bench.sql("DELETE FROM snoozed_folders");
    assert_eq!(ours(&mut bench), None);
}
