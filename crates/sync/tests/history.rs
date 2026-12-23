//! Whatever happens in a mailbox and here, in whatever order the engine sees it, killed and started again
//! at any moment: the store ends up holding exactly what the mailbox holds, and nothing was deleted for
//! good but what the user confirmed, where they saw it.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use common::fake::{Addresses, Look, Mentions, Trouble, error};
use common::{Bench, messages_if_there};
use my_mail_model::{
    CategoryName, Classification, FlagChange, FolderId, FolderRole, MailAction, Timestamp,
};
use my_mail_store::{Acted, Chosen, Deletion, StepFailure, StoreError, can_try_again};
use proptest::prelude::*;
use proptest::test_runner::Config;

/// Something that happens. The numbers pick among what there is at that moment.
#[derive(Debug, Clone)]
enum Event {
    Arrive(u8),
    Read(u8, bool),
    Flag(u8, bool),
    Rename(u8),
    Move(u8, u8),
    Delete(u8),
    AddFolder(u8),
    RenameFolder(u8),
    MoveFolder(u8, u8),
    HideFolder(u8, bool),
    RemoveFolder(u8),
    ExpireMessages(u8),
    ExpireFolders,
    /// The user does something here to one or two messages.
    Act(u8, u8, u8),
    Undo,
    NewFolder(u8),
    /// The user does something here to a folder: another name, another place, away.
    ActOnFolder(u8, u8, u8),
    /// The user empties Deleted Items, Junk Email or another folder.
    Empty(u8),
    /// The user says yes to the question that is open.
    Confirm,
    /// The user tries everything again that failed.
    TryAgain,
    /// The snoozed messages whose time has come are back.
    Wake,
    /// Whatever was put off is due.
    TimePasses,
    /// The next request that changes something is done and its answer lost, refused, or the whole
    /// batch is turned away.
    Trouble(u8),
    /// The engine is told to check everything, and not waited for.
    Refresh,
    /// The engine gets this many milliseconds.
    Run(u8),
    /// The engine works until nothing waits to be sent, a third of a second at most.
    Settle,
    /// Another client takes a message out of Deleted Items or Junk Email, to another folder.
    Rescue(u8, u8),
    /// Another client takes a folder out of there.
    RescueFolder(u8),
    /// The server refuses to delete the next so many things for good.
    Refuse(u8),
    /// The server is too busy to delete the next so many things for good.
    Throttle(u8),
    /// The next answer to where a message is (or a folder) takes long.
    Slow(bool),
    /// Another device leaves a folder in a folder in Deleted Items; both are empty.
    Nest,
    /// Another device leaves two messages in Deleted Items.
    Pair,
    /// What is in Deleted Items there is here too, or a second has passed.
    Arrived,
    /// The user deletes such an inner folder for good, or is asked about it.
    DeleteInner,
    /// The next answer about such an outer folder takes [`SLOW`].
    SlowOuter,
    /// my-mail is killed, and started again.
    Restart,
}

/// What is in a request that deletes a message or a folder for good, and in no other.
const FOREVER: [&str; 2] = ["permanentDelete", "DELETE /mailFolders"];

/// How long a slow answer takes.
const SLOW: Duration = Duration::from_secs(1);
/// How long before something is deleted for good the mailbox may have said where it is: far more than two
/// requests that follow each other take here, and less than one slow answer about something else.
const JUST_NOW: Duration = Duration::from_millis(800);
/// The same for the folders above it, which are asked for first.
const A_MOMENT: Duration = Duration::from_secs(6);

fn event() -> impl Strategy<Value = Event> {
    let n = any::<u8>;
    prop_oneof![
        8 => n().prop_map(Event::Arrive),
        3 => (n(), any::<bool>()).prop_map(|(m, on)| Event::Read(m, on)),
        2 => (n(), any::<bool>()).prop_map(|(m, on)| Event::Flag(m, on)),
        1 => n().prop_map(Event::Rename),
        6 => (n(), n()).prop_map(|(m, f)| Event::Move(m, f)),
        3 => n().prop_map(Event::Delete),
        2 => n().prop_map(Event::AddFolder),
        1 => n().prop_map(Event::RenameFolder),
        1 => (n(), n()).prop_map(|(f, to)| Event::MoveFolder(f, to)),
        1 => (n(), any::<bool>()).prop_map(|(f, on)| Event::HideFolder(f, on)),
        1 => n().prop_map(Event::RemoveFolder),
        1 => n().prop_map(Event::ExpireMessages),
        1 => Just(Event::ExpireFolders),
        9 => (n(), n(), n()).prop_map(|(what, m, other)| Event::Act(what, m, other)),
        2 => Just(Event::Undo),
        1 => n().prop_map(Event::NewFolder),
        5 => (n(), n(), n()).prop_map(|(what, f, to)| Event::ActOnFolder(what, f, to)),
        2 => n().prop_map(Event::Empty),
        6 => Just(Event::Confirm),
        2 => Just(Event::TryAgain),
        1 => Just(Event::Wake),
        1 => Just(Event::TimePasses),
        2 => n().prop_map(Event::Trouble),
        1 => (n(), n()).prop_map(|(m, f)| Event::Rescue(m, f)),
        1 => n().prop_map(Event::RescueFolder),
        1 => (1_u8..4).prop_map(Event::Refuse),
        1 => (1_u8..4).prop_map(Event::Throttle),
        1 => any::<bool>().prop_map(Event::Slow),
        4 => Just(Event::Refresh),
        5 => (0_u8..12).prop_map(Event::Run),
        1 => Just(Event::Restart),
    ]
}

/// One event, or now and then several that belong together: events drawn one by one hardly ever ask about
/// a message, have it refused, rescue that very one, and try again.
fn scene() -> impl Strategy<Value = Vec<Event>> {
    let n = any::<u8>;
    let deletion = (n(), n(), n(), any::<[bool; 5]>()).prop_map(
        |(m, other, to, [folder, refused, rescued_first, throttled, slow])| {
            let mut scene = if folder {
                // Into Deleted Items, and once more there.
                vec![
                    Event::ActOnFolder(5, m, 0),
                    Event::Settle,
                    Event::ActOnFolder(5, m, 0),
                ]
            } else {
                vec![Event::Act(7, m, other), Event::Settle, Event::Empty(0)]
            };
            let rescue = [Event::Rescue(m, to), Event::RescueFolder(m)];
            if refused {
                scene.push(Event::Refuse(2));
            }
            if throttled {
                scene.push(Event::Throttle(1));
            }
            if slow {
                scene.push(Event::Slow(m % 2 == 0));
            }
            if rescued_first {
                scene.extend(rescue.clone());
            }
            scene.extend([Event::Confirm, Event::Settle]);
            if !rescued_first {
                scene.extend(rescue);
            }
            scene.extend([
                Event::Refresh,
                Event::TimePasses,
                Event::Settle,
                Event::TryAgain,
                Event::Settle,
            ]);
            scene
        },
    );
    // Only a folder in a folder has a way up to be asked for between two looks at it.
    let nested = (n(), any::<[bool; 2]>()).prop_map(|(f, [slow, rescued])| {
        let mut scene = vec![Event::Nest, Event::Refresh, Event::Arrived];
        scene.push(Event::DeleteInner);
        if slow {
            scene.push(Event::SlowOuter);
        }
        if rescued {
            scene.push(Event::RescueFolder(f));
        }
        scene.extend([Event::Confirm, Event::Settle]);
        scene
    });
    // Only with several messages at once can one wait for the look at another.
    let pair = (n(), n(), any::<[bool; 2]>()).prop_map(|(m, to, [slow, rescued])| {
        let mut scene = vec![Event::Pair, Event::Refresh, Event::Arrived, Event::Empty(0)];
        if slow {
            scene.push(Event::Slow(true));
        }
        if rescued {
            scene.push(Event::Rescue(m, to));
        }
        scene.extend([Event::Confirm, Event::Settle]);
        scene
    });
    prop_oneof![
        25 => event().prop_map(|event| vec![event]),
        2 => deletion,
        1 => nested,
        1 => pair,
    ]
}

fn pick(from: &[String], n: u8) -> Option<&String> {
    from.get(usize::from(n) % from.len().max(1))
}

/// The engine works while the user acts, so a folder deleted in the mailbox may leave the store between
/// two looks at it. One the mailbox still has must not.
fn assert_deleted(bench: &Bench, server: &str) {
    let there = bench.fake.mailbox().folders.contains_key(server);
    assert!(!there, "{server} left the store, but not the mailbox");
}

/// What the user said yes to.
#[derive(Debug)]
struct Confirmed {
    /// The message, by the server's id, or the folder.
    what: Result<String, FolderId>,
    /// The folder they saw the message in.
    seen_in: FolderId,
    /// The Deleted Items or Junk Email that lay in.
    bin: Option<String>,
    /// Where the server had the message, when it did not know yet that the user had moved it.
    or_in: BTreeSet<String>,
}

/// The user of this computer: what they were asked, and said.
#[derive(Debug, Default)]
struct User {
    question: Option<Deletion>,
    confirmed: Vec<Confirmed>,
    failures: Vec<StepFailure>,
    /// The server's ids of the folders, by ours, gone ones too.
    folders: HashMap<FolderId, String>,
    /// Messages the user moved, and how many changes the server had been asked for by then.
    moved: HashMap<String, usize>,
}

impl User {
    /// Every message shown, and where.
    async fn look(
        &mut self,
        bench: &Bench,
    ) -> BTreeMap<String, (my_mail_model::MessageId, FolderId)> {
        let mut shown = BTreeMap::new();
        for (server, folder) in &bench.folders().await {
            self.folders.insert(folder.id, server.clone());
            match messages_if_there(&bench.store, folder.id).await {
                Some(found) => shown.extend(
                    found
                        .iter()
                        .map(|one| (one.server_id.to_string(), (one.id, folder.id))),
                ),
                None => assert_deleted(bench, server),
            }
        }
        shown
    }

    /// Notes what moved here since `before`, by the user's hand.
    async fn note_moves(
        &mut self,
        bench: &Bench,
        before: &BTreeMap<String, (my_mail_model::MessageId, FolderId)>,
    ) {
        let asked = bench.fake.mailbox().writes.len();
        for (id, (_, folder)) in self.look(bench).await {
            if before.get(&id).is_some_and(|(_, was)| *was != folder) {
                self.moved.insert(id, asked);
            }
        }
    }

    /// A step was done, or could not be because its folder has just gone.
    fn heard(&mut self, bench: &Bench, acted: Result<Acted, StoreError>) {
        match acted {
            Ok(acted) => {
                if acted.ask.is_some() {
                    self.question = acted.ask;
                }
            }
            Err(StoreError::FolderNotFound { id }) => assert_deleted(bench, &self.folders[&id]),
            Err(error) => panic!("{error}"),
        }
        bench.changed();
    }

    /// Does something to messages.
    async fn act(&mut self, bench: &Bench, what: u8, numbers: [u8; 2]) {
        let before = self.look(bench).await;
        let mut ids: Vec<_> = before.values().map(|(id, _)| *id).collect();
        ids.sort();
        if ids.is_empty() {
            return;
        }
        let chosen = numbers.map(|n| ids[usize::from(n) % ids.len()]);
        let places: Vec<_> = bench.folders().await.values().map(|one| one.id).collect();
        let category = |name| CategoryName::new(name).unwrap();
        let action = match what % 18 {
            0 | 1 => MailAction::Read(what % 36 < 18),
            2 => MailAction::Flag(FlagChange::Set),
            3 => MailAction::Flag(FlagChange::Clear),
            4 => MailAction::Categories {
                add: vec![category("Red")],
                remove: vec![category("Blue")],
            },
            5 => MailAction::Focus(Classification::Other),
            6 => MailAction::Archive,
            7..=10 => MailAction::Delete,
            11 => MailAction::DeleteForever,
            12 => MailAction::Junk,
            13 => MailAction::NotJunk,
            14 => MailAction::Snooze(Timestamp::from_unix_millis(
                Timestamp::now().unix_millis() + 20,
            )),
            _ => MailAction::MoveTo(places[usize::from(what) % places.len()]),
        };
        let acted = bench
            .store
            .act(Chosen::Messages(chosen.to_vec()), action)
            .await;
        self.heard(bench, acted);
        self.note_moves(bench, &before).await;
    }

    /// Does something to a folder.
    async fn act_on_folder(&mut self, bench: &Bench, what: u8, f: u8, to: u8) {
        self.look(bench).await;
        let all = bench.folders().await;
        let own: Vec<FolderId> = all
            .values()
            .filter(|folder| folder.role == FolderRole::Regular && !folder.hidden)
            .map(|folder| folder.id)
            .collect();
        let all: Vec<FolderId> = all.values().map(|folder| folder.id).collect();
        if own.is_empty() || all.is_empty() {
            return;
        }
        let folder = own[usize::from(f) % own.len()];
        let to = all.get(usize::from(to) % (all.len() + 1)).copied();
        let store = &bench.store;
        // What is wrong with a name or a place is an answer like any other.
        let answer = match what % 6 {
            0 => store.rename_folder(folder, format!("Here {what}")).await,
            1 | 2 => store.move_folder(folder, to).await,
            _ => store.delete_folder(folder).await,
        };
        if let Some(acted) = answer.map(Result::ok).transpose() {
            self.heard(bench, acted);
        }
    }

    async fn arrived(&mut self, bench: &Bench) {
        for _ in 0..100 {
            let (messages, folders) = (self.look(bench).await, bench.folders().await);
            let all = {
                let mailbox = bench.fake.mailbox();
                let mut there = mailbox.messages.iter();
                let mut own = mailbox.folders.keys();
                there.all(|(id, one)| one.folder != "f-deleted" || messages.contains_key(id))
                    && own.all(|id| !id.starts_with("inner") || folders.contains_key(id))
            };
            if all {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn delete_inner(&mut self, bench: &Bench) {
        self.look(bench).await;
        let folders = bench.folders().await;
        let Some((_, folder)) = folders.iter().find(|(id, _)| id.starts_with("inner")) else {
            return;
        };
        let answer = bench.store.delete_folder(folder.id).await;
        if let Some(acted) = answer.map(Result::ok).transpose() {
            self.heard(bench, acted);
        }
    }

    async fn empty(&mut self, bench: &Bench, n: u8) {
        let before = self.look(bench).await;
        let all: Vec<_> = bench.folders().await.into_values().collect();
        let of = |role| all.iter().find(|folder| folder.role == role);
        let folder = match n % 5 {
            0..=2 => of(FolderRole::DeletedItems),
            3 => of(FolderRole::JunkEmail),
            _ => all.get(usize::from(n) % all.len().max(1)),
        };
        if let Some(folder) = folder {
            let acted = bench.store.empty_folder(folder.id).await;
            self.heard(bench, acted);
            self.note_moves(bench, &before).await;
        }
    }

    /// Says yes.
    async fn confirm(&mut self, bench: &Bench) {
        let Some(question) = self.question.take() else {
            return;
        };
        self.look(bench).await;
        let name = |bin: Option<FolderId>| bin.map(|bin| self.folders[&bin].clone());
        let mut confirmed = Vec::new();
        for (id, seen_in, bin) in question.seen() {
            // One that is gone from here is not deleted.
            let Some(message) = bench.store.message(id).await.unwrap() else {
                continue;
            };
            let server = message.server_id.to_string();
            let mailbox = bench.fake.mailbox();
            let part = format!("/messages/{server}/move");
            let unsent = self.moved.get(&server).is_some_and(|&since| {
                !mailbox.writes[since..]
                    .iter()
                    .any(|one| one.contains(&part))
            });
            let been = mailbox.been.get(&server).filter(|_| unsent);
            confirmed.push(Confirmed {
                or_in: been.cloned().unwrap_or_default(),
                what: Ok(server),
                seen_in,
                bin: name(bin),
            });
        }
        for (folder, bin) in question.folders() {
            confirmed.push(Confirmed {
                what: Err(folder),
                seen_in: folder,
                bin: name(bin),
                or_in: BTreeSet::new(),
            });
        }
        self.confirmed.extend(confirmed);
        let acted = bench.store.delete_forever(question).await;
        self.heard(bench, acted);
    }

    async fn try_again(&mut self, bench: &Bench) {
        let before = self.look(bench).await;
        self.failures
            .extend(bench.store.take_failures().await.unwrap());
        for failure in std::mem::take(&mut self.failures) {
            if can_try_again(failure.reason) {
                let acted = bench.store.try_again(failure.step).await;
                self.heard(bench, acted);
            }
        }
        self.note_moves(bench, &before).await;
    }

    /// Asserts that only what was confirmed is destroyed, and that the mailbox had just said that it was
    /// where the user had seen it: of the thing itself last, right before.
    async fn assert_wanted(&mut self, bench: &Bench) {
        self.look(bench).await;
        let mailbox = bench.fake.mailbox();
        for destruction in &mailbox.destructions {
            let said: Vec<&str> = destruction
                .way
                .iter()
                .map(|step| step.folder.as_str())
                .collect();
            let wanted = self
                .confirmed
                .iter()
                .find(|one| self.is_so(one, &destruction.id, &said));
            let Some(wanted) = wanted else {
                panic!("{destruction:?} was not confirmed so: {:?}", self.confirmed);
            };
            assert!(destruction.age <= JUST_NOW, "{destruction:?}");
            // Each folder on the way to Deleted Items had to say where it lies; that one not. (A message
            // found where the server had it before the user's own move is there whatever is above.)
            let above = destruction
                .way
                .iter()
                .take_while(|step| Some(&step.folder) != wanted.bin.as_ref());
            if wanted.bin.is_some() && !wanted.or_in.contains(said[0]) {
                for step in above {
                    assert!(
                        step.age.is_some_and(|age| age <= A_MOMENT),
                        "{destruction:?}"
                    );
                }
            }
            // Where an address through a folder finds only what is in it, nothing at all gets past.
            if mailbox.by_folder == Addresses::ByPlace {
                let really: Vec<&str> = destruction.really.iter().map(String::as_str).collect();
                assert!(
                    self.confirmed
                        .iter()
                        .any(|one| self.is_so(one, &destruction.id, &really)),
                    "{destruction:?} was somewhere else by then: {:?}",
                    self.confirmed
                );
            }
        }
    }

    /// Whether `one` is about deleting `id` where it lies, by `way`.
    fn is_so(&self, one: &Confirmed, id: &str, way: &[&str]) -> bool {
        // A folder made here has an id of ours until the server has it, and when it goes before
        // anybody looked that is all that is known of it.
        let is = |folder: &FolderId, server: &str| {
            let known = &self.folders[folder];
            known == server || (known.starts_with("my-mail:") && server.starts_with("made"))
        };
        let Some(place) = way.first() else {
            return false;
        };
        let in_bin = one
            .bin
            .as_ref()
            .is_none_or(|bin| way.contains(&bin.as_str()));
        match &one.what {
            Ok(message) => {
                message == id && ((is(&one.seen_in, place) && in_bin) || one.or_in.contains(*place))
            }
            Err(folder) => is(folder, id) && one.bin.is_some() && in_bin,
        }
    }
}

/// Whatever was put off, for half a minute or longer, is due.
fn time_passes(bench: &Bench) {
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database.busy_timeout(Duration::from_secs(20)).unwrap();
    for table in [
        "message_shadows",
        "message_deletions",
        "folder_changes",
        "categories",
        "sender_rules",
    ] {
        let sql = format!("UPDATE {table} SET retry_at = 0 WHERE retry_at IS NOT NULL");
        database.execute(&sql, []).unwrap();
    }
}

/// What happens on this computer, or to the requests. Answers `false` for an event of the mailbox.
async fn happen_here(bench: &mut Bench, user: &mut User, event: &Event) -> bool {
    match *event {
        Event::Refresh => bench.engine().refresh(),
        Event::Run(millis) => tokio::time::sleep(Duration::from_millis(millis.into())).await,
        Event::Settle => {
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(10)).await;
                if bench.store.waiting_steps().await.unwrap() == 0 {
                    break;
                }
            }
        }
        Event::Restart => {
            bench.kill().await;
            bench.start();
        }
        Event::Act(what, m, other) => user.act(bench, what, [m, other]).await,
        Event::ActOnFolder(what, f, to) => user.act_on_folder(bench, what, f, to).await,
        Event::Empty(n) => user.empty(bench, n).await,
        Event::DeleteInner => user.delete_inner(bench).await,
        Event::Arrived => user.arrived(bench).await,
        Event::SlowOuter => bench.fake.mailbox().slow(Look::Folder, "outer", 1, SLOW),
        Event::Confirm => user.confirm(bench).await,
        Event::TryAgain => user.try_again(bench).await,
        Event::Wake => {
            let before = user.look(bench).await;
            bench.store.wake(Timestamp::now()).await.unwrap();
            bench.changed();
            user.note_moves(bench, &before).await;
        }
        Event::TimePasses => {
            time_passes(bench);
            bench.changed();
        }
        Event::Undo => {
            let before = user.look(bench).await;
            bench.store.undo(None).await.unwrap();
            bench.changed();
            user.note_moves(bench, &before).await;
        }
        Event::NewFolder(n) => {
            let name = format!("Made {}", n % 3);
            // The same name again is refused; an account without a folder list has no place for one.
            let _ = bench
                .store
                .create_folder(bench.account, None, name, None)
                .await;
            bench.changed();
        }
        Event::Refuse(times) => {
            for deletion in FOREVER {
                let trouble = Trouble::Refused(403, "ErrorAccessDenied");
                let mut mailbox = bench.fake.mailbox();
                mailbox.write_fails(deletion, times.into(), trouble);
            }
        }
        Event::Throttle(times) => {
            for deletion in FOREVER {
                let trouble = Trouble::Refused(503, "ErrorServerBusy");
                let mut mailbox = bench.fake.mailbox();
                mailbox.write_fails(deletion, times.into(), trouble);
            }
        }
        Event::Slow(message) => {
            let look = if message { Look::Message } else { Look::Folder };
            bench.fake.mailbox().slow(look, "", 1, SLOW);
        }
        Event::Trouble(kind) => {
            let mut mailbox = bench.fake.mailbox();
            match kind % 4 {
                0 => mailbox.write_fails("", 1, Trouble::DoneButFailed),
                1 => mailbox.write_fails("", 1, Trouble::Refused(403, "ErrorAccessDenied")),
                2 => mailbox.fail("$batch", 1, error(503, "ErrorServerBusy")),
                _ => mailbox.fail("$batch", 3, error(504, "ErrorTimeout")),
            }
        }
        _ => return false,
    }
    true
}

/// Whether the folder is Deleted Items or Junk Email, or in one of them.
fn in_bin(mailbox: &common::fake::State, folder: &str) -> bool {
    ["f-deleted", "f-junk"]
        .iter()
        .any(|bin| mailbox.is_under(folder, bin))
}

fn rescue(mailbox: &mut common::fake::State, m: u8, f: u8) {
    let (binned, others): (Vec<String>, Vec<String>) = mailbox
        .folders
        .keys()
        .cloned()
        .partition(|id| in_bin(mailbox, id));
    let there: Vec<String> = mailbox
        .messages
        .iter()
        .filter(|(_, message)| binned.contains(&message.folder))
        .map(|(id, _)| id.clone())
        .collect();
    if let (Some(id), Some(folder)) = (pick(&there, m), pick(&others, f)) {
        mailbox.move_message(id, folder);
    }
}

/// Two messages in Deleted Items.
fn pair(mailbox: &mut common::fake::State, serial: u32) {
    for one in ["a", "b"] {
        mailbox.add_message(&format!("pair{serial}{one}"), "f-deleted", serial);
    }
}

/// An empty folder in an empty folder in Deleted Items.
fn nest(mailbox: &mut common::fake::State, serial: u32) {
    let outer = format!("outer{serial}");
    mailbox.add_folder(&outer, "f-deleted");
    mailbox.add_folder(&format!("inner{serial}"), &outer);
}

fn rescue_folder(mailbox: &mut common::fake::State, f: u8) {
    let binned: Vec<String> = mailbox
        .folders
        .keys()
        .filter(|id| (id.starts_with("own") || id.starts_with("made")) && in_bin(mailbox, id))
        .cloned()
        .collect();
    if let Some(id) = pick(&binned, f) {
        mailbox.change_folder(id, |folder| "root".clone_into(&mut folder.parent));
    }
}

async fn happen(bench: &mut Bench, user: &mut User, event: Event, serial: &mut u32) {
    if happen_here(bench, user, &event).await {
        return;
    }
    *serial += 1;
    let mut mailbox = bench.fake.mailbox();
    let messages: Vec<String> = mailbox.messages.keys().cloned().collect();
    let folders: Vec<String> = mailbox.folders.keys().cloned().collect();
    // The folders a user can do something to.
    let own: Vec<String> = folders
        .iter()
        .filter(|id| id.starts_with("own"))
        .cloned()
        .collect();
    match event {
        Event::Arrive(f) => {
            let folder = pick(&folders, f).unwrap();
            mailbox.add_message(&format!("m{serial}"), folder, *serial);
        }
        Event::Read(m, on) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.read(id, on);
            }
        }
        Event::Flag(m, on) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.flag(id, on);
            }
        }
        Event::Rename(m) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.rename(id, &format!("Changed {serial}"));
            }
        }
        Event::Move(m, f) => {
            if let (Some(id), Some(folder)) = (pick(&messages, m), pick(&folders, f)) {
                mailbox.move_message(id, folder);
            }
        }
        Event::Rescue(m, f) => rescue(&mut mailbox, m, f),
        Event::RescueFolder(f) => rescue_folder(&mut mailbox, f),
        Event::Delete(m) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.delete(id);
            }
        }
        Event::Nest => nest(&mut mailbox, *serial),
        Event::Pair => pair(&mut mailbox, *serial),
        Event::AddFolder(f) => {
            let parent = pick(&folders, f).unwrap();
            mailbox.add_folder(&format!("own{serial}"), parent);
        }
        Event::RenameFolder(f) => {
            if let Some(id) = pick(&own, f) {
                mailbox.change_folder(id, |folder| folder.name = format!("Name {serial}"));
            }
        }
        Event::MoveFolder(f, to) => {
            if let (Some(id), Some(to)) = (pick(&own, f), pick(&folders, to))
                && !mailbox.is_under(to, id)
            {
                mailbox.change_folder(id, |folder| to.clone_into(&mut folder.parent));
            }
        }
        Event::HideFolder(f, on) => {
            if let Some(id) = pick(&own, f) {
                mailbox.change_folder(id, |folder| folder.hidden = on);
            }
        }
        Event::RemoveFolder(f) => {
            if let Some(id) = pick(&own, f) {
                mailbox.remove_folder(id);
            }
        }
        Event::ExpireMessages(f) => {
            let folder = pick(&folders, f).unwrap();
            mailbox.expire(Some(folder));
        }
        Event::ExpireFolders => mailbox.expire(None),
        // Done above.
        Event::Refresh
        | Event::Run(_)
        | Event::Settle
        | Event::Refuse(_)
        | Event::Throttle(_)
        | Event::Slow(_)
        | Event::DeleteInner
        | Event::Arrived
        | Event::SlowOuter
        | Event::Restart
        | Event::Act(..)
        | Event::Undo
        | Event::NewFolder(_)
        | Event::ActOnFolder(..)
        | Event::Empty(_)
        | Event::Confirm
        | Event::TryAgain
        | Event::Wake
        | Event::TimePasses
        | Event::Trouble(_) => {}
    }
}

/// Each case is a whole mailbox and several engines, so there are fewer than elsewhere, unless
/// `PROPTEST_CASES` asks for more.
fn config() -> Config {
    let asked = std::env::var_os("PROPTEST_CASES").is_some();
    let default = Config::default();
    Config {
        cases: if asked { default.cases } else { 32 },
        max_shrink_iters: 200,
        ..default
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn the_store_ends_up_like_the_mailbox(
        before in proptest::collection::vec(event(), 0..25),
        after in proptest::collection::vec(scene(), 0..50),
        page in 1_usize..6,
        partial: bool,
        bare_arrivals: bool,
        repeats: bool,
        by_id: bool,
    ) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut bench = Bench::new().await;
                {
                    let mut mailbox = bench.fake.mailbox();
                    mailbox.page = page;
                    mailbox.partial = partial;
                    mailbox.bare_arrivals = bare_arrivals;
                    if by_id {
                        mailbox.by_folder = Addresses::ById;
                    }
                    mailbox.mentions = if repeats {
                        Mentions::EachTime
                    } else {
                        Mentions::Once
                    };
                }
                let mut serial = 0;
                let mut user = User::default();
                let is_change = |event: &Event| {
                    !matches!(event, Event::Refresh | Event::Run(_) | Event::Settle | Event::Restart)
                };
                for event in before.into_iter().filter(is_change) {
                    happen(&mut bench, &mut user, event, &mut serial).await;
                }
                bench.start();
                for event in after.into_iter().flatten() {
                    happen(&mut bench, &mut user, event, &mut serial).await;
                }
                // One last look at everything, by an engine with nothing left to do before.
                bench.stop().await;
                bench.fake.mailbox().heal();
                time_passes(&bench);
                bench.start();
                bench.up_to_date().await;
                bench.sent().await;
                bench.refresh().await;
                // What was moved from here is asked for when no page speaks of it.
                bench.refresh().await;
                bench.refresh().await;
                bench.assert_same().await;
                user.assert_wanted(&bench).await;
                bench.stop().await;
            });
    }
}
