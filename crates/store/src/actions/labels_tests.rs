//! A mailbox that has labels (Gmail): one message in several places, labels that are renamed, and folders that lie in nothing.

use my_mail_model::{
    Capabilities, CategoryColour, FolderName, Marks, Place, Places, RemoteFolder, SNOOZED,
    ServerId, Whereabouts,
};

use super::organise::{NewParent, RemoteCategory};
use super::queue::Answer;
use super::*;
use crate::mailbox_sync::{self, MailboxChange, MailboxPage};
use crate::testing::{
    add_account, add_folders, add_messages, database, path, remote_folder, remote_message,
};
use crate::{messages, providers};

const NOW: Timestamp = Timestamp::from_unix_millis(1_700_000_000_000);

struct Bench {
    connection: Connection,
    account: AccountId,
    inbox: FolderId,
    sent: FolderId,
    all: FolderId,
    bin: FolderId,
}

fn id(text: &str) -> ServerId {
    text.parse().unwrap()
}

fn name(text: &str) -> CategoryName {
    CategoryName::new(text).unwrap()
}

/// Given the label `called` and taken out of the Inbox, or out of `folders`.
fn out_of(called: &str, inbox: bool, folders: &[&str]) -> ActionKind {
    ActionKind::Label {
        name: name(called),
        inbox,
        folders: folders.iter().map(|name| FolderName::new(name)).collect(),
    }
}

fn places(all: &[Place]) -> Places {
    all.iter().copied().collect()
}

fn marks(all: &[Place], unread: bool, categories: &[&str]) -> Marks {
    Marks {
        places: places(all),
        unread,
        flagged: false,
        categories: categories.iter().map(|text| name(text)).collect(),
    }
}

fn label(server_id: &str, called: &str) -> RemoteCategory {
    RemoteCategory {
        server_id: id(server_id),
        name: name(called),
        colour: CategoryColour::NONE,
    }
}

fn mail(server_id: &str, at: &[Place], categories: &[&str]) -> MailboxChange {
    let mut message = remote_message(server_id, 1);
    message.categories = categories.iter().map(|text| name(text)).collect();
    MailboxChange::Upsert {
        message: Box::new(message),
        internet_id: None,
        place: Whereabouts::Places(places(at)),
    }
}

impl Bench {
    /// `new` has just come in, `own` was sent to oneself, `old` is archived and has the label "Trip".
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let folders = [
            ("INBOX", FolderRole::Inbox),
            ("SENT", FolderRole::SentItems),
            ("all-mail", FolderRole::Archive),
            ("TRASH", FolderRole::DeletedItems),
            ("SPAM", FolderRole::JunkEmail),
            ("DRAFT", FolderRole::Drafts),
        ];
        let folders = folders.map(|(id, role)| remote_folder(id, role));
        let ids = add_folders(&mut connection, account, folders.into());
        let mut bench = Self {
            connection,
            account,
            inbox: ids[0],
            sent: ids[1],
            all: ids[2],
            bin: ids[3],
        };
        bench.db(|db| providers::write_capabilities(db, account, &Capabilities::GMAIL));
        bench.page(vec![
            mail("new", &[Place::Inbox], &[]),
            mail("own", &[Place::Inbox, Place::Sent], &[]),
            mail("old", &[], &["Trip"]),
        ]);
        bench
    }

    fn page(&mut self, changes: Vec<MailboxChange>) -> mailbox_sync::MailboxApplied {
        let cursor = my_mail_model::DeltaCursor::Done("history".parse().unwrap());
        let page = MailboxPage { changes, cursor };
        mailbox_sync::apply(&mut self.connection, path(), self.account, page, NOW).unwrap()
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn number(&mut self, server_id: &str) -> i64 {
        let account = self.account.to_string();
        self.db(|db| overlay::find(db, &account, server_id))
            .unwrap()
    }

    fn act(&mut self, server_id: &str, action: &MailAction) -> Acted {
        let id = MessageId::from_raw(self.number(server_id)).unwrap();
        self.db(|db| act(db, &Chosen::Messages(vec![id]), action, NOW))
    }

    fn count(&mut self, folders: &[FolderId]) -> Vec<(FolderId, u64)> {
        let account = self.account;
        self.db(|db| super::chosen_folders::count(db, account, folders))
    }

    fn folder(&mut self, server_id: &str) -> FolderId {
        self.message(server_id).folder
    }

    fn message(&mut self, server_id: &str) -> my_mail_model::MessageSummary {
        let id = MessageId::from_raw(self.number(server_id)).unwrap();
        messages::summary(&self.connection, path(), id)
            .unwrap()
            .unwrap()
    }

    fn places(&mut self, server_id: &str) -> Option<Places> {
        let id = self.number(server_id);
        let shown = self.db(|db| overlay::shown(db, id)).unwrap();
        shown.labels.map(|labels| labels.places)
    }

    fn work(&mut self) -> Option<Work> {
        let account = self.account.to_string();
        self.db(|db| queue::next(db, &account, NOW))
    }

    /// What is to be sent of the one message that waits.
    fn sends(&mut self) -> Vec<Send> {
        match self.work() {
            Some(Work::Messages(work)) if work.len() == 1 => work[0].sends.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// Everything that waits is done.
    fn send_all(&mut self) {
        while let Some(work) = self.work() {
            let Work::Messages(work) = work else {
                panic!("{work:?}");
            };
            let report: Vec<_> = work
                .into_iter()
                .map(|one| {
                    let done = vec![Sent::Done; one.sends.len()];
                    (one, done)
                })
                .collect();
            self.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
        }
    }

    fn labels(&mut self, list: &[RemoteCategory]) -> bool {
        let account = self.account.to_string();
        self.db(|db| organise::heard_categories(db, &account, list))
    }

    fn categories(&mut self, server_id: &str) -> Vec<String> {
        let all = self.message(server_id).categories;
        all.iter().map(|one| one.as_str().to_owned()).collect()
    }

    fn waits(&mut self) -> u32 {
        self.db(|db| {
            db.count(
                "SELECT (SELECT count(*) FROM message_shadows) + (SELECT count(*) FROM message_changes)",
                [],
            )
        })
    }
}

/// Mail one sent to oneself is in Sent once it is archived, on both sides, and Undo brings it back to where it was.
#[test]
fn what_was_sent_is_in_sent_after_it_was_archived() {
    let (inbox, both) = (places(&[Place::Inbox]), [Place::Inbox, Place::Sent]);
    let mut bench = Bench::new();
    assert_eq!(bench.folder("own"), bench.inbox);
    for (mail, shown, before) in [
        ("own", bench.sent, places(&both)),
        ("new", bench.all, inbox),
    ] {
        for is_sent in [false, true] {
            bench.act(mail, &MailAction::Archive);
            assert_eq!(bench.folder(mail), shown);
            assert_eq!(bench.places(mail), Some(before.without(inbox)));
            if is_sent {
                bench.send_all();
                assert_eq!(bench.waits(), 0);
                assert_eq!(bench.places(mail), Some(before.without(inbox)));
            }
            bench.db(|db| undo(db, None)).unwrap();
            assert_eq!(bench.folder(mail), bench.inbox);
            assert_eq!(bench.places(mail), Some(before));
            bench.send_all();
            assert_eq!(bench.waits(), 0);
        }
    }
    // The server is told to archive it; that it is in Sent then is its own doing.
    let all = bench.all;
    bench.act("own", &MailAction::Archive);
    assert!(matches!(&bench.sends()[..], [Send::Move { folder, .. }] if *folder == all));
}

/// What the bin takes in keeps its places: taken out again, it is there still.
#[test]
fn the_bin_forgets_no_place() {
    let mut bench = Bench::new();
    let (bin, sent) = (bench.bin, bench.sent);
    bench.act("own", &MailAction::Delete);
    assert_eq!(bench.folder("own"), bin);
    bench.send_all();
    let all = [Place::Bin, Place::Inbox, Place::Sent];
    assert_eq!(bench.places("own"), Some(places(&all)));
    bench.act("own", &MailAction::MoveTo(sent));
    assert_eq!(bench.folder("own"), sent);
    assert_eq!(bench.places("own"), Some(places(&[Place::Sent])));
}

/// What nobody sent does not get into Sent, and the user hears why.
#[test]
fn a_message_that_was_received_cannot_be_moved_into_sent() {
    let mut bench = Bench::new();
    let (inbox, sent) = (bench.inbox, bench.sent);
    bench.act("new", &MailAction::MoveTo(sent));
    assert_eq!(bench.folder("new"), inbox);
    let failures = bench.db(steps::failures);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].reason, FailureReason::NotAllowed);
    assert_eq!(bench.work(), None);
}

/// Only what is put on and taken off is sent, without a question before it, and what another device put on meanwhile stays.
#[test]
fn categories_are_put_on_and_taken_off() {
    let mut bench = Bench::new();
    bench.act(
        "old",
        &MailAction::Categories {
            add: vec![name("Home")],
            remove: vec![name("Trip")],
        },
    );
    let [Send::Categories { add, remove, .. }] = &bench.sends()[..] else {
        panic!("something else is sent");
    };
    assert_eq!(
        (&add[..], &remove[..]),
        (&[name("Home")][..], &[name("Trip")][..])
    );
    let elsewhere = MailboxChange::Marked {
        server_id: id("old"),
        on: marks(&[], false, &["Work"]),
        off: Marks::default(),
    };
    bench.page(vec![elsewhere]);
    assert_eq!(bench.categories("old"), ["Work", "Home"]);
    // Nobody said whether the first one arrived, so it is asked about.
    assert!(matches!(bench.work(), Some(Work::Ask(_))));
    let mut there = remote_message("old", 1);
    there.categories = vec![name("Trip"), name("Work")];
    let answer = Answer::There(Box::new(there), Whereabouts::Places(Places::default()));
    let account = bench.account;
    let old = id("old");
    bench.db(|db| queue::learn(db, account, &old, &answer, NOW, &mut Touched::default()));
    bench.send_all();
    assert_eq!(bench.categories("old"), ["Work", "Home"]);
    assert_eq!(bench.waits(), 0);
}

/// The history tells of marks alone. What the user is changing holds over them.
#[test]
fn marks_are_put_on_and_taken_off() {
    let mut bench = Bench::new();
    let marked = |on: Marks, off: Marks| MailboxChange::Marked {
        server_id: id("new"),
        on,
        off,
    };
    let read = |mut marks: Marks| {
        marks.flagged = true;
        marks
    };
    let page = bench.page(vec![marked(
        read(marks(&[], true, &["Trip"])),
        marks(&[Place::Inbox], false, &[]),
    )]);
    assert_eq!(page.changed.len(), 1);
    assert_eq!(page.folders, [bench.inbox, bench.all]);
    let now = bench.message("new");
    assert!(!now.read && now.flag == my_mail_model::FlagStatus::Flagged);
    assert_eq!(
        (now.folder, now.categories),
        (bench.all, vec![name("Trip")])
    );
    // The same again changes nothing.
    let page = bench.page(vec![marked(marks(&[], true, &["trip"]), Marks::default())]);
    assert_eq!(page.changed, Vec::new());

    bench.act("new", &MailAction::Delete);
    let spam = marks(&[Place::Spam], false, &[]);
    bench.page(vec![marked(spam, Marks::default())]);
    assert_eq!(bench.folder("new"), bench.bin);
    bench.send_all();
    assert_eq!(bench.folder("new"), bench.bin);
    // One that is not here is passed over, and one that became a draft is asked for: it is another thing now.
    let nobody = MailboxChange::Marked {
        server_id: id("nobody"),
        on: marks(&[], true, &[]),
        off: Marks::default(),
    };
    assert_eq!(bench.page(vec![nobody]).changed, Vec::new());
    let draft = marks(&[Place::Drafts], false, &[]);
    assert!(bench.page(vec![marked(draft, Marks::default())]).asks);
}

/// A list says what a message has at least: that is put on, and one that seems to have lost something is asked about.
#[test]
fn a_list_takes_nothing_away() {
    let mut bench = Bench::new();
    let listed = |server_id: &str, marks: Marks| MailboxChange::Listed {
        server_id: id(server_id),
        marks,
    };
    let same = marks(&[Place::Inbox], false, &[]);
    let page = bench.page(vec![listed("new", same.clone())]);
    assert!(page.changed.is_empty() && !page.asks);
    let more = marks(&[Place::Inbox], true, &["Trip"]);
    let page = bench.page(vec![listed("new", more)]);
    assert!(page.changed.len() == 1 && !page.asks);
    assert_eq!(bench.categories("new"), ["Trip"]);
    let page = bench.page(vec![listed("new", same)]);
    assert!(page.changed.is_empty() && page.asks);
    assert_eq!(bench.categories("new"), ["Trip"], "until the answer");
    assert!(matches!(bench.work(), Some(Work::Check(ids)) if ids == [id("new")]));
}

/// The places of what is here from before the update are not known, so what a page says of it is not enough, unless it is of the folder that shows it.
#[test]
fn a_message_without_places_is_asked_for() {
    let mut bench = Bench::new();
    bench.db(|db| db.run("UPDATE messages SET places = NULL", []));
    for change in [
        MailboxChange::Listed {
            server_id: id("own"),
            marks: marks(&[Place::Sent], false, &[]),
        },
        MailboxChange::Marked {
            server_id: id("new"),
            on: marks(&[], true, &[]),
            off: Marks::default(),
        },
    ] {
        assert!(bench.page(vec![change]).asks);
    }
}

/// A label is one thing: with another name it has it on every message, and in what the user is just doing with it; deleted, it is off them.
#[test]
fn a_label_is_renamed_and_deleted_on_every_message() {
    let mut bench = Bench::new();
    bench.page(vec![
        mail("a", &[Place::Inbox], &["Trip", "Home"]),
        mail("b", &[Place::Inbox], &["Home"]),
    ]);
    bench.labels(&[label("1", "Trip"), label("2", "Home")]);
    let add = |added: &str| MailAction::Categories {
        add: vec![name(added)],
        remove: Vec::new(),
    };
    bench.act("b", &add("Trip"));
    assert!(bench.labels(&[label("1", "Journeys"), label("2", "Home")]));
    assert_eq!(bench.categories("a"), ["Journeys", "Home"]);
    assert_eq!(bench.categories("old"), ["Journeys"]);
    assert_eq!(bench.categories("b"), ["Home", "Journeys"]);
    let [Send::Categories { add: added, .. }] = &bench.sends()[..] else {
        panic!("something else is sent");
    };
    assert_eq!(added[..], [name("Journeys")]);
    // Undo takes off what it is called now.
    bench.db(|db| undo(db, None)).unwrap();
    assert_eq!(bench.categories("b"), ["Home"]);

    assert!(bench.labels(&[label("1", "Journeys")]));
    assert_eq!(bench.categories("a"), ["Journeys"]);
    assert!(!bench.labels(&[label("1", "Journeys")]));
}

/// A whole mailbox from before places were noted is read anew. What the lists have where it is shown here takes its places from them, and only the
/// rest is asked about.
#[test]
fn the_lists_say_the_places_of_what_is_here_from_before() {
    let mut bench = Bench::new();
    let (inbox, all) = (Place::Inbox, [Place::Inbox, Place::Sent]);
    bench.act("new", &MailAction::Read(false));
    bench.db(|db| {
        db.run("UPDATE messages SET places = NULL", [])?;
        db.run("UPDATE message_shadows SET places = NULL", [])
    });
    let listed = |server_id: &str, marks: Marks| MailboxChange::Listed {
        server_id: id(server_id),
        marks,
    };
    let page = bench.page(vec![
        listed("own", marks(&all, false, &[])),
        listed("old", marks(&[], false, &["Trip"])),
        listed("new", marks(&[inbox], false, &[])),
    ]);
    assert!(!page.asks);
    assert_eq!(bench.places("own"), Some(places(&all)));
    assert_eq!(bench.places("old"), Some(Places::default()));
    assert_eq!(bench.places("new"), Some(places(&[inbox])));
    assert!(!bench.message("new").read, "what the user did holds");
    bench.send_all();
    assert_eq!(bench.waits(), 0);

    // Another device moved this one meanwhile.
    bench.db(|db| db.run("UPDATE messages SET places = NULL", []));
    let page = bench.page(vec![listed("old", marks(&[inbox], false, &["Trip"]))]);
    assert!(page.asks && page.changed.is_empty());
    assert_eq!(bench.work(), Some(Work::Check(vec![id("old")])));
}

/// What is in doubt can be a whole mailbox: the user's own changes go first, those the server had no time for too, and it goes on after a restart
/// where it was.
#[test]
fn what_the_user_did_goes_before_what_is_in_doubt() {
    let mut bench = Bench::new();
    let many: Vec<String> = (0..50).map(|number| format!("m{number}")).collect();
    let page = many.iter().map(|one| mail(one, &[Place::Inbox], &[]));
    bench.page(page.collect());
    let doubts = many.iter().map(|one| MailboxChange::Doubt(id(one)));
    bench.page(doubts.collect());
    bench.act("new", &MailAction::Read(false));
    let is_the_users = |work: &Option<Work>| matches!(work, Some(Work::Messages(_)));
    assert!(is_the_users(&bench.work()));
    // The server answers nothing at all. What the user did is tried every other time, and each of the others has its turn as well.
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..60 {
        let Some(Work::Check(ids)) = bench.work() else {
            panic!("one piece of the others");
        };
        assert!(ids.len() <= 20);
        seen.extend(ids);
        let asked = bench.work();
        assert_eq!(asked, Some(Work::Ask(vec![id("new")])));
    }
    assert_eq!(seen.len(), 50, "each of them had its turn");
}

/// A draft in the inbox is shown in Drafts, and a message in the bin forgets no place. The folder alone would not bring them back.
#[test]
fn undo_brings_back_every_place() {
    let (drafts, inbox, bin, sent) = (Place::Drafts, Place::Inbox, Place::Bin, Place::Sent);
    for many in [false, true] {
        for (before, action) in [
            (&[drafts, inbox][..], MailAction::Archive),
            (&[drafts, inbox], MailAction::Delete),
            (&[bin, inbox, sent], MailAction::Archive),
            (&[Place::Snoozed, inbox], MailAction::Archive),
        ] {
            for is_sent in [false, true] {
                let mut bench = Bench::new();
                bench.page(vec![mail("a", before, &[]), mail("b", before, &[])]);
                let names: &[&str] = if many { &["a", "b"] } else { &["a"] };
                let ids = names.iter().map(|name| bench.number(name));
                let ids = ids.map(|id| MessageId::from_raw(id).unwrap()).collect();
                bench.db(|db| act(db, &Chosen::Messages(ids), &action, NOW));
                assert_ne!(bench.places("a"), Some(places(before)), "{before:?}");
                if is_sent {
                    bench.send_all();
                }
                bench.db(|db| undo(db, None)).unwrap();
                assert_eq!(bench.places("a"), Some(places(before)), "{before:?}");
                if is_sent {
                    let Some(Work::Messages(work)) = bench.work() else {
                        panic!("nothing is sent");
                    };
                    assert_eq!(work.len(), names.len());
                    let is_exact = |send: &Send| {
                        matches!(send, Send::Move { places: Some(back), .. }
                        if places(before).without(places(&[drafts, sent])) == back.without(places(&[drafts, sent])))
                    };
                    assert!(is_exact(&work[0].sends[0]), "{work:?}");
                    let report: Vec<_> = work
                        .into_iter()
                        .map(|one| (one, vec![Sent::Done]))
                        .collect();
                    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
                }
                assert_eq!(bench.waits(), 0, "{before:?}");
                assert_eq!(bench.places("a"), Some(places(before)));
            }
        }
    }
}

/// One move takes the place of another that was not sent: what the server gets is the second alone, and that is what is shown.
#[test]
fn a_second_move_leaves_what_it_leaves_at_the_server() {
    let mut bench = Bench::new();
    let there = [Place::Bin, Place::Inbox, Place::Sent];
    bench.act("own", &MailAction::Archive);
    bench.act("own", &MailAction::Delete);
    assert_eq!(bench.places("own"), Some(places(&there)));
    let bin = bench.bin;
    assert!(matches!(&bench.sends()[..], [Send::Move { folder, .. }] if *folder == bin));
}

/// One label is gone and another has its name since: which messages have that one nobody can say, so the server is asked.
#[test]
fn a_name_that_went_to_another_label_is_asked_about() {
    let mut bench = Bench::new();
    bench.labels(&[label("1", "Trip")]);
    bench.labels(&[label("9", "Trip")]);
    assert_eq!(bench.categories("old"), ["Trip"]);
    let account = bench.account.to_string();
    let asked = bench.db(|db| {
        db.exists(
            "SELECT 1 FROM message_shadows AS s JOIN messages AS m ON m.id = s.message_id \
             WHERE m.account_id = ?1 AND m.server_id = 'old' AND s.unsure = 1",
            [&account],
        )
    });
    assert!(asked);
}

/// At Outlook a category is only a name: what becomes of the list is nothing to the messages.
#[test]
fn a_category_that_is_only_a_name_stays_on_the_messages() {
    let mut bench = Bench::new();
    let account = bench.account;
    bench.db(|db| providers::write_capabilities(db, account, &Capabilities::MICROSOFT));
    bench.labels(&[label("1", "Trip")]);
    bench.labels(&[label("1", "Journeys")]);
    bench.labels(&[]);
    assert_eq!(bench.categories("old"), ["Trip"]);
}

/// Snoozed mail waits under a label of our own, made with the first one, and comes back with the places it had.
#[test]
fn a_snoozed_message_keeps_being_sent_mail() {
    let mut bench = Bench::new();
    let until = Timestamp::from_unix_millis(NOW.unix_millis() + 1000);
    bench.act("own", &MailAction::Snooze(until));
    let waiting = places(&[Place::Sent, Place::Snoozed]);
    assert_eq!(bench.places("own"), Some(waiting));
    // There is no such label yet, and it lies in nothing.
    let Some(Work::Folder(work)) = bench.work() else {
        panic!("the label is made first");
    };
    let FolderTask::Create { parent, name } = work.task else {
        panic!("it is to be made");
    };
    assert_eq!((parent, name.as_str()), (None, SNOOZED));
    let made = RemoteFolder {
        name: FolderName::new(SNOOZED),
        ..remote_folder("Label_1", FolderRole::Regular)
    };
    bench.db(|db| {
        let touched = &mut Touched::default();
        organise::folder_done(db, work.folder, FolderResult::Made(made), NOW, touched)
    });
    bench.send_all();
    assert_eq!(bench.waits(), 0);
    assert_eq!(bench.places("own"), Some(waiting));
    assert_eq!(bench.folder("own"), work.folder);
    bench.db(|db| snooze::wake(db, until));
    bench.send_all();
    assert_eq!(bench.folder("own"), bench.inbox);
    let back = places(&[Place::Inbox, Place::Sent]);
    assert_eq!(bench.places("own"), Some(back));
}

impl Bench {
    /// "new" sleeps, here and at Gmail, whose label for that is made.
    fn asleep() -> Self {
        let mut bench = Self::new();
        let until = Timestamp::from_unix_millis(NOW.unix_millis() + 1000);
        bench.act("new", &MailAction::Snooze(until));
        let made = RemoteFolder {
            name: FolderName::new(SNOOZED),
            ..remote_folder("Label_1", FolderRole::Regular)
        };
        bench.folder_answer(FolderResult::Made(made));
        bench.send_all();
        assert_eq!(bench.waits(), 0);
        bench
    }

    /// What Gmail says to the folder that is asked for next.
    fn folder_answer(&mut self, result: FolderResult) {
        let Some(Work::Folder(work)) = self.work() else {
            panic!("no folder is asked for");
        };
        self.db(|db| organise::folder_done(db, work.folder, result, NOW, &mut Touched::default()));
    }

    /// Gmail, which has it in `there`, is told to put it into the Inbox.
    fn is_put_back(&mut self, server_id: &str, there: &[Place]) {
        if let Some(Work::Ask(ids) | Work::Check(ids)) = self.work() {
            assert_eq!(ids.len(), 1);
            let (account, message) = (self.account, Box::new(remote_message(server_id, 1)));
            let answer = Answer::There(message, Whereabouts::Places(places(there)));
            self.db(|db| queue::learn(db, account, &ids[0], &answer, NOW, &mut Touched::default()));
        }
        let Some(Work::Messages(mut work)) = self.work() else {
            panic!("it stays outside the Inbox at Gmail");
        };
        let one = work.remove(0);
        let is_back =
            |send: &Send| matches!(send, Send::Move { folder, .. } if *folder == self.inbox);
        assert!(one.sends.iter().any(is_back), "{:?}", one.sends);
        let report = [(one.clone(), vec![Sent::Done; one.sends.len()])];
        self.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
        self.send_all();
        assert_eq!(self.waits(), 0);
    }
}

/// Another folder that Gmail does not make has nothing to do with those that sleep.
#[test]
fn a_folder_that_is_refused_wakes_nobody() {
    let mut bench = Bench::asleep();
    let account = bench.account;
    let state = |bench: &mut Bench| {
        let message = bench.message("new");
        (message.folder, message.snoozed_until, bench.places("new"))
    };
    let before = state(&mut bench);
    assert!(before.1.is_some());
    bench
        .db(|db| create_folder(db, account, None, "Plans", None, NOW))
        .unwrap();
    bench.folder_answer(FolderResult::Refused(FailureReason::NotAllowed, None));
    assert_eq!(state(&mut bench), before);
    assert_eq!((bench.waits(), bench.work()), (0, None));
}

/// Gmail doesn't make the label for snoozed mail: nothing was snoozed, and it is in the Inbox here as it still is there.
#[test]
fn without_its_label_nothing_is_snoozed() {
    let mut bench = Bench::new();
    let was = bench.places("new");
    let until = Timestamp::from_unix_millis(NOW.unix_millis() + 1000);
    bench.act("new", &MailAction::Snooze(until));
    bench.folder_answer(FolderResult::Refused(FailureReason::NotAllowed, None));
    assert_eq!(bench.folder("new"), bench.inbox);
    assert_eq!(bench.places("new"), was);
    assert_eq!(bench.message("new").snoozed_until, None);
    assert_eq!((bench.waits(), bench.work()), (0, None));
}

/// Somebody deletes the label at Gmail. Its messages are in the mailbox still, and so they are here: awake, in the Inbox of both, but for what is in the bin.
#[test]
fn snoozed_messages_outlive_their_label() {
    let mut bench = Bench::new();
    let until = Timestamp::from_unix_millis(NOW.unix_millis() + 1000);
    for name in ["own", "old"] {
        bench.act(name, &MailAction::Snooze(until));
    }
    let Some(Work::Folder(work)) = bench.work() else {
        panic!("the label is made first");
    };
    let made = RemoteFolder {
        name: FolderName::new(SNOOZED),
        ..remote_folder("Label_1", FolderRole::Regular)
    };
    bench.db(|db| {
        let touched = &mut Touched::default();
        organise::folder_done(db, work.folder, FolderResult::Made(made), NOW, touched)
    });
    bench.send_all();
    // One of them is in the bin by now, and has the label there too.
    bench.act("old", &MailAction::Delete);
    bench.send_all();
    let binned = places(&[Place::Snoozed, Place::Bin]);
    assert_eq!(bench.places("old"), Some(binned));

    for _ in 0..2 {
        let page = crate::FolderPage {
            changes: vec![crate::FolderChange::Remove("Label_1".parse().unwrap())],
            cursor: my_mail_model::DeltaCursor::Done("folders".parse().unwrap()),
        };
        let account = bench.account;
        crate::folders::apply(
            &mut bench.connection,
            std::path::Path::new("mail.db"),
            account,
            page,
            NOW,
        )
        .unwrap();
    }
    // At Gmail it had left the Inbox, and is put back there.
    let back = places(&[Place::Inbox, Place::Sent]);
    assert_eq!(bench.folder("own"), bench.inbox);
    assert_eq!(bench.places("own"), Some(back));
    bench.is_put_back("own", &[Place::Sent]);
    assert_eq!(bench.places("own"), Some(back));
    assert_eq!(bench.folder("own"), bench.inbox);
    assert_eq!(bench.folder("old"), bench.bin);
    assert_eq!(bench.places("old"), Some(places(&[Place::Bin])));
    assert!(!bench.db(|db| db.exists("SELECT 1 FROM snoozes", [])));
    // Snoozed again, it gets a new label.
    bench.act("own", &MailAction::Snooze(until));
    assert!(matches!(bench.work(), Some(Work::Folder(_))));
}

/// Where the folders at the top lie in nothing, new ones are made there and others are moved there all the same (IMAP too).
#[test]
fn the_top_of_a_mailbox_need_not_be_a_folder() {
    let mut bench = Bench::new();
    let account = bench.account;
    let inner = RemoteFolder {
        parent: Some(id("Outer")),
        ..remote_folder("Inner", FolderRole::Regular)
    };
    let outer = remote_folder("Outer", FolderRole::Regular);
    let ids = add_folders(&mut bench.connection, account, vec![outer, inner]);
    let made = bench.db(|db| create_folder(db, account, None, "Plans", None, NOW));
    let (plans, _) = made.unwrap();
    let again = bench.db(|db| create_folder(db, account, None, "plans", None, NOW));
    assert!(matches!(again, Err(FolderProblem::NameTaken)));
    let Some(Work::Folder(work)) = bench.work() else {
        panic!("nothing to make");
    };
    assert_eq!(work.folder, plans);
    assert!(matches!(work.task, FolderTask::Create { parent: None, .. }));
    let made = FolderResult::Made(remote_folder("Plans", FolderRole::Regular));
    bench.db(|db| organise::folder_done(db, plans, made, NOW, &mut Touched::default()));

    bench
        .db(|db| change_folder(db, ids[1], Rearranged::Into(None)))
        .unwrap();
    let Some(Work::Folder(work)) = bench.work() else {
        panic!("nothing to move");
    };
    assert!(matches!(
        work.task,
        FolderTask::Change {
            name: None,
            parent: Some(NewParent::Top),
            ..
        }
    ));
    let now = FolderResult::Now(remote_folder("Inner", FolderRole::Regular));
    bench.db(|db| organise::folder_done(db, ids[1], now, NOW, &mut Touched::default()));
    assert_eq!(bench.db(steps::waiting), 0);
    // And back, where it is told which folder.
    bench.db(|db| undo(db, None)).unwrap();
    let Some(Work::Folder(work)) = bench.work() else {
        panic!("nothing to move back");
    };
    assert!(matches!(
        work.task,
        FolderTask::Change { parent: Some(NewParent::Folder(parent)), .. } if parent == id("Outer")
    ));
}

#[test]
fn chosen_folders_have_each_message_once() {
    let mut bench = Bench::new();
    bench.page(vec![
        mail("away", &[Place::Inbox, Place::Sent, Place::Bin], &[]),
        mail("note", &[Place::Drafts, Place::Inbox], &[]),
    ]);
    let (inbox, sent, all, bin) = (bench.inbox, bench.sent, bench.all, bench.bin);
    // "own" is shown in the inbox and "note" in Drafts; "away" is only in the bin.
    assert_eq!(bench.count(&[inbox]), [(inbox, 3)]);
    assert_eq!(bench.count(&[sent]), [(sent, 1)]);
    assert_eq!(bench.count(&[inbox, sent]), [(inbox, 3)]);
    assert_eq!(bench.count(&[all, bin]), [(all, 1), (bin, 1)]);
    assert_eq!(bench.count(&[]), Vec::new());
    let until = Timestamp::from_unix_millis(NOW.unix_millis() + 1000);
    bench.act("own", &MailAction::Snooze(until));
    let snoozed = bench.folder("own");
    assert_eq!(bench.count(&[inbox, sent]), [(inbox, 2), (sent, 1)]);
    assert_eq!(bench.count(&[sent, snoozed]), [(snoozed, 1)]);
}

/// Elsewhere a message is in its folder and nowhere else, and a draft of this computer alone is in none.
#[test]
fn chosen_folders_without_labels_are_what_they_show() {
    let mut connection = database();
    let account = add_account(&mut connection, 1).id;
    let folders = vec![
        remote_folder("in", FolderRole::Inbox),
        remote_folder("work", FolderRole::Regular),
    ];
    let ids = add_folders(&mut connection, account, folders);
    for (server_id, folder) in [("a", 0), ("b", 1), ("c", 1), ("my-mail:draft:7", 0)] {
        let messages = vec![remote_message(server_id, 1)];
        crate::testing::add_messages(&mut connection, ids[folder], messages);
    }
    transaction(&mut connection, path(), |db| {
        let count = |folders: &[FolderId]| super::chosen_folders::count(db, account, folders);
        assert_eq!(count(&ids)?, [(ids[0], 1), (ids[1], 2)]);
        assert_eq!(count(&ids[1..])?, [(ids[1], 2)]);
        Ok(())
    })
    .unwrap();
}

/// The bin hides that it was in the inbox. A move that takes both off and is refused puts both back, not only the one that was seen.
#[test]
fn a_refused_move_puts_every_place_back() {
    let mut bench = Bench::new();
    let there = places(&[Place::Inbox, Place::Bin]);
    bench.page(vec![mail("away", &[Place::Inbox, Place::Bin], &[])]);
    let all = bench.all;
    bench.act("away", &MailAction::MoveTo(all));
    assert_eq!(bench.places("away"), Some(Places::default()));
    let Some(Work::Messages(work)) = bench.work() else {
        panic!("no move");
    };
    let refused = Sent::Refused(FailureReason::NotAllowed, None);
    let report: Vec<_> = work
        .into_iter()
        .map(|one| (one, vec![refused.clone()]))
        .collect();
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    assert_eq!(bench.places("away"), Some(there));
    assert_eq!(bench.folder("away"), bench.bin);
}

/// Another device puts a label on while ours is on its way: when ours is done, both are there.
#[test]
fn what_another_device_put_on_meanwhile_stays() {
    let mut bench = Bench::new();
    let add = MailAction::Categories {
        add: vec![name("Trip")],
        remove: Vec::new(),
    };
    bench.act("new", &add);
    let Some(Work::Messages(work)) = bench.work() else {
        panic!("no label");
    };
    // Something else still waits when that is done, so what the server has is still kept beside it.
    bench.act("new", &MailAction::Read(false));
    bench.page(vec![mail("new", &[Place::Inbox], &["Family"])]);
    let report: Vec<_> = work
        .into_iter()
        .map(|one| (one, vec![Sent::Done]))
        .collect();
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    let unread = MailboxChange::Marked {
        server_id: id("new"),
        on: marks(&[], true, &[]),
        off: Marks::default(),
    };
    bench.page(vec![unread]);
    let mut all = bench.categories("new");
    all.sort();
    assert_eq!(all, ["Family", "Trip"]);
}

/// Nobody knows any more where a message is that left while the user was changing it: what was put on it since is not enough to say so.
#[test]
fn a_message_that_left_is_asked_for() {
    let mut bench = Bench::new();
    bench.act("own", &MailAction::Read(false));
    let number = bench.number("own");
    assert!(bench.db(|db| overlay::left_its_folder(db, number)));
    let state = bench.db(|db| overlay::shadow(db, number)).unwrap().state;
    assert!(state.folder.is_none() && state.labels.is_none());
    let read = MailboxChange::Marked {
        server_id: id("own"),
        on: Marks::default(),
        off: marks(&[], true, &[]),
    };
    assert!(bench.page(vec![read]).asks);
}

/// Out of the Inbox and under the label, in one step that Undo takes back whole. The message is counted once although two things of it
/// change, and where nothing leaves the Inbox it is only labelled.
#[test]
fn moving_to_a_label_labels_and_takes_out_of_the_inbox() {
    let mut bench = Bench::new();
    let to = || MailAction::MoveToLabel(name("Work"));
    let done = bench.act("new", &to());
    let step = done.done.expect("a step");
    assert_eq!(step.kind, out_of("Work", true, &[]));
    assert_eq!((step.messages, step.account), (1, Some(bench.account)));
    assert_eq!(bench.places("new"), Some(Places::default()));
    assert_eq!(bench.categories("new"), ["Work"]);

    let undone = bench.db(|db| undo(db, None)).unwrap();
    assert_eq!(undone.kind, out_of("Work", true, &[]));
    assert_eq!((undone.messages, undone.account), (1, Some(bench.account)));
    assert_eq!(bench.places("new"), Some(places(&[Place::Inbox])));
    assert_eq!(bench.categories("new"), [] as [&str; 0]);
    assert_eq!(bench.waits(), 0);

    let archived = bench.act("old", &to()).done.expect("a step");
    let added = ActionKind::Categories {
        added: vec![name("Work")],
        removed: Vec::new(),
    };
    assert_eq!(archived.kind, added);
    assert_eq!(bench.categories("old"), ["Trip", "Work"]);
}

/// What did not arrive says whose it was: the words differ between a label and a category.
#[test]
fn a_failure_says_its_account() {
    let mut bench = Bench::new();
    bench.act("new", &MailAction::MoveToLabel(name("Work")));
    let Some(Work::Messages(work)) = bench.work() else {
        panic!("nothing is sent");
    };
    let refused = Sent::Refused(FailureReason::NotAllowed, None);
    let report: Vec<_> = work
        .into_iter()
        .map(|one| {
            let answers = vec![refused.clone(); one.sends.len()];
            (one, answers)
        })
        .collect();
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    let failures = bench.db(steps::failures);
    let [failure] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert_eq!(failure.kind, out_of("Work", true, &[]));
    assert_eq!(
        (failure.failed, failure.messages, failure.account),
        (1, 1, Some(bench.account))
    );
    assert_eq!(bench.places("new"), Some(places(&[Place::Inbox])));
    assert_eq!(bench.categories("new"), [] as [&str; 0]);
}

/// A message leaves Spam, the bin and Snoozed for a label too, and what was done says so. Undo brings it back there.
#[test]
fn moving_to_a_label_says_what_the_message_came_out_of() {
    let to = || MailAction::MoveToLabel(name("Work"));
    let snooze = MailAction::Snooze(Timestamp::from_unix_millis(NOW.unix_millis() + 1000));
    for (before, folder) in [
        (Some(MailAction::Junk), "SPAM"),
        (Some(MailAction::Delete), "TRASH"),
        (Some(snooze), SNOOZED),
        (None, SNOOZED),
    ] {
        // The last time the label for snoozed mail is made at Gmail already.
        let mut bench = before.as_ref().map_or_else(Bench::asleep, |_| Bench::new());
        if let Some(before) = before {
            bench.act("new", &before);
        }
        let there = (bench.folder("new"), bench.places("new"));
        let done = bench.act("new", &to()).done.expect("a step");
        assert_eq!(done.kind, out_of("Work", false, &[folder]));
        assert_eq!(done.messages, 1, "{folder}");
        assert_eq!(bench.places("new"), Some(Places::default()), "{folder}");
        assert_eq!(bench.categories("new"), ["Work"]);
        assert_eq!(bench.message("new").snoozed_until, None);
        bench.db(|db| undo(db, None)).unwrap();
        assert_eq!((bench.folder("new"), bench.places("new")), there);
        assert_eq!(bench.categories("new"), [] as [&str; 0]);
    }

    // Several at once, from several places: each is told once, and one that leaves nothing is not.
    let mut bench = Bench::new();
    bench.page(vec![
        mail("spam", &[Place::Spam], &[]),
        mail("spam2", &[Place::Spam], &[]),
        mail("gone", &[Place::Bin], &[]),
    ]);
    let all = ["new", "spam", "spam2", "gone", "old"].map(|one| bench.number(one));
    let all = all.map(|id| MessageId::from_raw(id).unwrap()).to_vec();
    let done = bench.db(|db| act(db, &Chosen::Messages(all), &to(), NOW));
    let done = done.done.expect("a step");
    assert_eq!(done.kind, out_of("Work", true, &["SPAM", "TRASH"]));
    assert_eq!(done.messages, 5);
}

/// A label is no place for the mail of an account that has none: it stays as it is, without a category of that name, and the user hears why.
#[test]
fn messages_of_an_account_without_labels_are_refused() {
    let mut bench = Bench::new();
    let other = add_account(&mut bench.connection, 2).id;
    let folders = vec![
        remote_folder("in", FolderRole::Inbox),
        remote_folder("archive", FolderRole::Archive),
    ];
    let folders = add_folders(&mut bench.connection, other, folders);
    add_messages(
        &mut bench.connection,
        folders[0],
        vec![remote_message("theirs", 1)],
    );
    let theirs = bench.db(|db| overlay::find(db, &other.to_string(), "theirs"));
    let theirs = MessageId::from_raw(theirs.unwrap()).unwrap();
    let ours = MessageId::from_raw(bench.number("new")).unwrap();
    let to = MailAction::MoveToLabel(name("Work"));
    let untouched = |bench: &Bench| {
        let theirs = messages::summary(&bench.connection, path(), theirs);
        let theirs = theirs.unwrap().unwrap();
        assert_eq!(theirs.folder, folders[0]);
        assert_eq!(theirs.categories, [] as [my_mail_model::CategoryName; 0]);
    };

    let done = bench.db(|db| act(db, &Chosen::Messages(vec![ours, theirs]), &to, NOW));
    let done = done.done.expect("ours is moved");
    assert_eq!(done.kind, out_of("Work", true, &[]));
    assert_eq!(done.messages, 1);
    assert_eq!(bench.categories("new"), ["Work"]);
    assert_eq!(bench.places("new"), Some(Places::default()));
    untouched(&bench);
    bench.send_all();
    let failures = bench.db(steps::failures);
    let [failure] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert_eq!((failure.failed, failure.messages), (1, 2));
    assert_eq!(failure.reason, FailureReason::OtherAccount);
    assert_eq!(failure.kind, out_of("Work", true, &[]));
    assert_eq!(failure.account, Some(other));
    let back = failure.back_in.as_ref().map(FolderName::as_str);
    assert_eq!(back, Some("in"));
    assert_eq!(bench.waits(), 0);

    // Nothing else was chosen: nothing is done, and nothing can be undone.
    let acted = bench.db(|db| act(db, &Chosen::Messages(vec![theirs]), &to, NOW));
    assert_eq!(acted.done, None);
    untouched(&bench);
    let failures = bench.db(steps::failures);
    let [failure] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert_eq!((failure.failed, failure.messages), (1, 1));
    assert_eq!(failure.reason, FailureReason::OtherAccount);
    assert_eq!(failure.kind, out_of("Work", false, &[]));
    assert_eq!(failure.account, Some(other));
    assert_eq!(bench.waits(), 0);
}
