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
    CategoryName, Classification, FailureReason, FlagChange, Folder, FolderId, FolderRole,
    MailAction, MessageId, StepId, Timestamp,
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
    /// Another device puts what the user is asked about back where it was before it came to Deleted Items.
    BackWhereItWas,
    /// Another device takes the outer folder out of Deleted Items, or puts it back; or the user does.
    Outer(bool),
    OuterHere(bool),
    /// All that has happened in the mailbox is seen here.
    Seen,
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

/// The user is asked, much happens to the very thing, and only then they say yes. What is taken out comes back, by the user's hand or
/// another's, so that everything looks as when they were asked.
fn late() -> impl Strategy<Value = Vec<Event>> {
    let n = any::<u8>;
    (n(), n(), any::<[bool; 6]>()).prop_map(
        |(m, to, [folder, unsent, sent_since, again, here, settled])| {
            let mut scene = if folder {
                vec![
                    Event::Nest,
                    Event::Refresh,
                    Event::Arrived,
                    Event::DeleteInner,
                ]
            } else if unsent {
                // Where the server has it is not where the user sees it when they are asked.
                vec![Event::Act(7, m, m), Event::Act(7, m, m)]
            } else {
                vec![
                    Event::Act(7, m, m),
                    Event::Settle,
                    Event::Refresh,
                    Event::Act(7, m, m),
                ]
            };
            if sent_since {
                scene.extend([Event::Settle, Event::Refresh, Event::Arrived]);
            }
            scene.extend(match (folder, here) {
                (true, true) => [Event::OuterHere(true), Event::OuterHere(false)],
                (true, false) => [Event::Outer(true), Event::Outer(false)],
                (false, true) => [Event::Act(15, m, m), Event::Run(3)],
                (false, false) => [Event::BackWhereItWas, Event::RescueFolder(to)],
            });
            if again && !folder {
                // The first is seen before the second deletion.
                scene.insert(scene.len() - 1, Event::Seen);
                scene.push(Event::Act(7, m, m));
            } else if again {
                scene.insert(scene.len() - 1, Event::Seen);
                scene.push(Event::Seen);
            }
            if settled {
                scene.push(Event::Settle);
            }
            scene.extend([Event::Confirm, Event::Settle, Event::Refresh]);
            scene
        },
    )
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
        3 => late(),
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
    /// Where the server had the message when the user was asked, when it did not know yet that they had moved it.
    or_in: BTreeSet<String>,
    /// How much had been destroyed when it was moved by the user's hand after it had come back: the yes is over then.
    until: Option<usize>,
}

/// Where a message or a folder is shown, and the folders on the way up from there with the parent of each.
type Place = (FolderId, Vec<(FolderId, Option<FolderId>)>);

/// The user of this computer: what they were asked, and said.
#[derive(Debug, Default)]
struct User {
    question: Option<Deletion>,
    /// Where the server has had the messages it is about that the user had moved here, but not there yet.
    asked_about: HashMap<MessageId, BTreeSet<String>>,
    /// Where what the question is about was shown then, and what of it was seen anywhere else since, even if it is back.
    asked_at: BTreeMap<Result<MessageId, FolderId>, Place>,
    moved_since: BTreeSet<Result<MessageId, FolderId>>,
    confirmed: Vec<Confirmed>,
    failures: Vec<StepFailure>,
    /// Steps that did not delete everything they were to, of which the user has not heard yet.
    owed: Vec<StepId>,
    /// The server's ids of the folders, by ours, gone ones too.
    folders: HashMap<FolderId, String>,
    /// Messages the user moved, and how many changes the server had been asked for by then.
    moved: HashMap<String, usize>,
}

impl User {
    /// Every message shown, and where.
    async fn look(&mut self, bench: &Bench) -> BTreeMap<String, (MessageId, FolderId)> {
        let mut shown = BTreeMap::new();
        let folders = bench.folders().await;
        for (server, folder) in &folders {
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
        let ids: BTreeMap<MessageId, FolderId> = shown.values().copied().collect();
        for (what, (folder, way)) in &self.asked_at {
            // What is not shown at this moment says nothing about where it is.
            let now = match what {
                Ok(message) => ids.get(message).copied(),
                Err(folder) => Some(*folder),
            };
            let Some(now) = now else { continue };
            let is_there = now == *folder
                && way_up(&folders, now).is_none_or(|now| in_a_bin(&folders, way, &now));
            if !is_there {
                self.moved_since.insert(*what);
            }
        }
        shown
    }

    /// Notes what moved here since `before`, by the user's hand.
    async fn note_moves(
        &mut self,
        bench: &Bench,
        before: &BTreeMap<String, (MessageId, FolderId)>,
    ) {
        let asked = bench.fake.mailbox().writes.len();
        for (id, (_, folder)) in self.look(bench).await {
            if before.get(&id).is_some_and(|(_, was)| *was != folder) {
                let destroyed = bench.fake.mailbox().destructions.len();
                for one in &mut self.confirmed {
                    if one.what.as_ref() == Ok(&id) {
                        one.until.get_or_insert(destroyed);
                    }
                }
                self.moved.insert(id, asked);
            }
        }
    }

    /// A step was done, or could not be because its folder has just gone.
    async fn heard(&mut self, bench: &Bench, acted: Result<Acted, StoreError>) {
        match acted {
            Ok(acted) => {
                if let Some(question) = acted.ask {
                    self.asked(bench, &question).await;
                    self.question = Some(question);
                }
            }
            Err(StoreError::FolderNotFound { id }) => assert_deleted(bench, &self.folders[&id]),
            Err(error) => panic!("{error}"),
        }
        bench.changed();
    }

    /// Notes where the messages were that the user is asked about. What somebody else does with them after that is no
    /// part of the question.
    async fn asked(&mut self, bench: &Bench, question: &Deletion) {
        self.asked_about.clear();
        self.asked_at.clear();
        self.moved_since.clear();
        let folders = bench.folders().await;
        let about = question.seen().map(|(id, folder, _)| (Ok(id), folder));
        for (what, folder) in about.chain(question.folders().map(|(id, _)| (Err(id), id))) {
            if let Some(way) = way_up(&folders, folder) {
                self.asked_at.insert(what, (folder, way));
            }
        }
        for (id, ..) in question.seen() {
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
            if let Some(been) = mailbox.been.get(&server).filter(|_| unsent) {
                self.asked_about.insert(id, been.clone());
            }
        }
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
        self.heard(bench, acted).await;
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
            self.heard(bench, acted).await;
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
            self.heard(bench, acted).await;
        }
    }

    async fn back_where_it_was(&mut self, bench: &Bench) {
        let mut about = Vec::new();
        for (id, ..) in self.question.iter().flat_map(Deletion::seen) {
            if let Some(message) = bench.store.message(id).await.unwrap() {
                about.push(message.server_id.to_string());
            }
        }
        let mut mailbox = bench.fake.mailbox();
        for id in about {
            let was = mailbox
                .been
                .get(&id)
                .and_then(|been| {
                    been.iter()
                        .find(|folder| !in_bin(&mailbox, folder))
                        .cloned()
                })
                .filter(|folder| mailbox.folders.contains_key(folder));
            if let Some(was) = was.filter(|_| mailbox.messages.contains_key(&id)) {
                mailbox.move_message(&id, &was);
            }
        }
    }

    async fn move_outer(&mut self, bench: &Bench, out: bool) {
        let folders = bench.folders().await;
        let bin = folders
            .values()
            .find(|folder| folder.role == FolderRole::DeletedItems)
            .map(|folder| folder.id);
        let outer = folders.iter().rev().find(|(id, _)| id.starts_with("outer"));
        if let (Some((_, outer)), Some(bin)) = (outer, bin) {
            let to = (!out).then_some(bin);
            let answer = bench.store.move_folder(outer.id, to).await;
            if let Some(acted) = answer.map(Result::ok).transpose() {
                self.heard(bench, acted).await;
            }
            self.look(bench).await;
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
            self.heard(bench, acted).await;
            self.note_moves(bench, &before).await;
        }
    }

    /// Says yes.
    async fn confirm(&mut self, bench: &Bench) {
        let Some(question) = self.question.take() else {
            return;
        };
        let shown = self.look(bench).await;
        let name = |bin: Option<FolderId>| bin.map(|bin| self.folders[&bin].clone());
        let mut confirmed = Vec::new();
        for (id, seen_in, bin) in question.seen() {
            // It was moved since, so this is no answer about it any more.
            if self.moved_since.contains(&Ok(id)) {
                continue;
            }
            // One that is gone from here is not deleted.
            let Some(message) = bench.store.message(id).await.unwrap() else {
                continue;
            };
            confirmed.push(Confirmed {
                or_in: self.asked_about.get(&id).cloned().unwrap_or_default(),
                what: Ok(message.server_id.to_string()),
                seen_in,
                bin: name(bin),
                until: None,
            });
        }
        for (folder, bin) in question.folders() {
            if self.moved_since.contains(&Err(folder)) {
                continue;
            }
            confirmed.push(Confirmed {
                what: Err(folder),
                seen_in: folder,
                bin: name(bin),
                or_in: BTreeSet::new(),
                until: None,
            });
        }
        self.confirmed.extend(confirmed);
        let about: BTreeSet<MessageId> = question.seen().map(|(id, ..)| id).collect();
        self.asked_at.clear();
        let acted = bench.store.delete_forever(question).await;
        let step = acted
            .as_ref()
            .map(|acted| acted.done.as_ref().map(|done| done.step));
        let step = step.ok();
        self.heard(bench, acted).await;
        // Each is on its way out now, or the user hears that it is not: at once, or when the others are through.
        let mut stayed = false;
        for (id, _) in shown.values().filter(|(id, _)| about.contains(id)) {
            stayed |= bench.store.message(*id).await.unwrap().is_some();
        }
        self.failures
            .extend(bench.store.take_failures().await.unwrap());
        match step {
            Some(Some(step)) if stayed => self.owed.push(step),
            Some(None) if stayed => assert!(
                self.failures
                    .iter()
                    .any(|one| one.reason == FailureReason::MovedElsewhere),
                "nobody said that something stays"
            ),
            _ => {}
        }
    }

    async fn try_again(&mut self, bench: &Bench) {
        let before = self.look(bench).await;
        self.failures
            .extend(bench.store.take_failures().await.unwrap());
        for failure in std::mem::take(&mut self.failures) {
            self.owed.retain(|step| *step != failure.step);
            if can_try_again(failure.reason) {
                let acted = bench.store.try_again(failure.step).await;
                self.heard(bench, acted).await;
            }
        }
        self.note_moves(bench, &before).await;
    }

    /// Asserts that only what was confirmed is destroyed, and that the mailbox had just said that it was
    /// where the user had seen it: of the thing itself last, right before.
    async fn assert_wanted(&mut self, bench: &Bench) {
        self.failures
            .extend(bench.store.take_failures().await.unwrap());
        for step in &self.owed {
            assert!(
                self.failures.iter().any(|one| one.step == *step),
                "nobody said that something stays: {step:?}"
            );
        }
        self.look(bench).await;
        let mailbox = bench.fake.mailbox();
        for (nth, destruction) in mailbox.destructions.iter().enumerate() {
            let said: Vec<&str> = destruction
                .way
                .iter()
                .map(|step| step.folder.as_str())
                .collect();
            let wanted = self
                .confirmed
                .iter()
                .find(|one| self.is_so(one, nth, &destruction.id, &said));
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
                        .any(|one| self.is_so(one, nth, &destruction.id, &really)),
                    "{destruction:?} was somewhere else by then: {:?}",
                    self.confirmed
                );
            }
        }
    }

    /// Whether `one` is about deleting `id` where it lies, by `way`, as the `nth` that is destroyed.
    fn is_so(&self, one: &Confirmed, nth: usize, id: &str, way: &[&str]) -> bool {
        if one.until.is_some_and(|until| until <= nth) {
            return false;
        }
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

/// The folders from `folder` up, each with its parent; `None` when one of them is not here.
fn way_up(
    folders: &BTreeMap<String, Folder>,
    folder: FolderId,
) -> Option<Vec<(FolderId, Option<FolderId>)>> {
    let mut way = Vec::new();
    let mut next = Some(folder);
    while let Some(id) = next {
        let one = folders.values().find(|one| one.id == id)?;
        let above = one.parent.as_ref().and_then(|id| folders.get(id.as_str()));
        next = above.map(|above| above.id);
        way.push((id, next));
    }
    Some(way)
}

/// Whether what lay in a bin by the way `then` still does so by the way `now`; what was in none can be anywhere.
fn in_a_bin(
    folders: &BTreeMap<String, Folder>,
    then: &[(FolderId, Option<FolderId>)],
    now: &[(FolderId, Option<FolderId>)],
) -> bool {
    let bin = then.iter().position(|(id, _)| {
        folders.values().any(|one| {
            one.id == *id && matches!(one.role, FolderRole::DeletedItems | FolderRole::JunkEmail)
        })
    });
    bin.is_none_or(|bin| now.get(..=bin) == Some(&then[..=bin]))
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
        Event::BackWhereItWas => user.back_where_it_was(bench).await,
        Event::OuterHere(out) => user.move_outer(bench, out).await,
        Event::Seen => {
            bench.engine().refresh();
            for _ in 0..10 {
                tokio::time::sleep(Duration::from_millis(10)).await;
                user.look(bench).await;
            }
        }
        Event::TryAgain => user.try_again(bench).await,
        Event::Wake => {
            let before = user.look(bench).await;
            bench.store.wake(Timestamp::now()).await.unwrap();
            bench.changed();
            user.note_moves(bench, &before).await;
        }
        Event::TimePasses => {
            bench.time_passes();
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

/// Takes the last outer folder out of Deleted Items, or puts it back.
fn move_outer(mailbox: &mut common::fake::State, out: bool) {
    let mut last_first = mailbox.folders.keys().rev();
    let outer = last_first.find(|id| id.starts_with("outer")).cloned();
    if let Some(id) = outer {
        let parent = if out { "root" } else { "f-deleted" };
        mailbox.change_folder(&id, |folder| parent.clone_into(&mut folder.parent));
    }
}

fn move_folder(mailbox: &mut common::fake::State, id: Option<&String>, to: Option<&String>) {
    if let (Some(id), Some(to)) = (id, to)
        && !mailbox.is_under(to, id)
    {
        mailbox.change_folder(id, |folder| to.clone_into(&mut folder.parent));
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
        Event::Outer(out) => move_outer(&mut mailbox, out),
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
        Event::MoveFolder(f, to) => move_folder(&mut mailbox, pick(&own, f), pick(&folders, to)),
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
        | Event::BackWhereItWas
        | Event::OuterHere(_)
        | Event::Seen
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

/// How the server of a history answers.
#[derive(Debug, Clone, Copy)]
struct Server {
    page: usize,
    partial: bool,
    bare_arrivals: bool,
    mentions: Mentions,
    addresses: Addresses,
}

/// Lets it all happen, `before` the engine starts and `after`, and looks at what is left of it.
async fn play(server: Server, before: Vec<Event>, after: Vec<Event>) {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.page = server.page;
        mailbox.partial = server.partial;
        mailbox.bare_arrivals = server.bare_arrivals;
        mailbox.by_folder = server.addresses;
        mailbox.mentions = server.mentions;
    }
    let mut serial = 0;
    let mut user = User::default();
    let is_change = |event: &Event| {
        !matches!(
            event,
            Event::Refresh | Event::Run(_) | Event::Settle | Event::Restart
        )
    };
    for event in before.into_iter().filter(is_change) {
        happen(&mut bench, &mut user, event, &mut serial).await;
    }
    bench.start();
    for event in after {
        happen(&mut bench, &mut user, event, &mut serial).await;
    }
    // One last look at everything, by an engine with nothing left to do before.
    bench.stop().await;
    bench.fake.mailbox().heal();
    bench.time_passes();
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
}

/// Prints what it holds when the test fails.
struct Steps(String);

impl Drop for Steps {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}", self.0);
        }
    }
}

/// Runs [`play`] as the engine runs in the app: on more threads than one.
/// When it fails, it says all that happened: the engine works beside it, so that the same steps can go well the next time, and what
/// `proptest` makes shorter need not be what failed.
fn run(server: Server, before: Vec<Event>, after: Vec<Event>) {
    let _steps = Steps(format!(
        "failed with {server:?}\nbefore: {before:?}\nafter: {after:?}"
    ));
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(play(server, before, after));
}

/// What happened before the engine starts when a flag was lost by a deletion.
const DELETED_BEFORE: [Event; 3] = [
    Event::Flag(89, true),
    Event::NewFolder(37),
    Event::Rescue(140, 122),
];

/// What happened with the engine running when a flag was lost by a deletion.
const DELETED_AFTER: [Event; 62] = [
    Event::Flag(180, false),
    Event::Slow(true),
    Event::Read(232, false),
    Event::ExpireMessages(22),
    Event::RenameFolder(11),
    Event::Move(81, 237),
    Event::Rename(185),
    Event::Delete(70),
    Event::Act(198, 45, 92),
    Event::Arrive(88),
    Event::Pair,
    Event::Refresh,
    Event::Arrived,
    Event::Empty(0),
    Event::Confirm,
    Event::Settle,
    Event::Run(11),
    Event::Act(76, 16, 177),
    Event::Act(10, 96, 99),
    Event::Arrive(232),
    Event::Confirm,
    Event::Rename(113),
    Event::Trouble(252),
    Event::Slow(false),
    Event::AddFolder(33),
    Event::Act(7, 151, 141),
    Event::Settle,
    Event::Empty(0),
    Event::Refuse(2),
    Event::Slow(false),
    Event::Confirm,
    Event::Settle,
    Event::Rescue(151, 105),
    Event::RescueFolder(151),
    Event::Refresh,
    Event::TimePasses,
    Event::Settle,
    Event::TryAgain,
    Event::Settle,
    Event::NewFolder(75),
    Event::Arrive(12),
    Event::Flag(85, true),
    Event::Refresh,
    Event::Refuse(3),
    Event::Run(5),
    Event::Confirm,
    Event::Act(199, 71, 254),
    Event::ActOnFolder(236, 174, 237),
    Event::Confirm,
    Event::Act(15, 173, 76),
    Event::ActOnFolder(168, 194, 215),
    Event::Flag(206, true),
    Event::Read(27, true),
    Event::Act(154, 96, 105),
    Event::AddFolder(226),
    Event::Act(161, 106, 123),
    Event::Move(226, 161),
    Event::Empty(104),
    Event::AddFolder(83),
    Event::Arrive(4),
    Event::Refresh,
    Event::Slow(true),
];

/// Found on 2026-12-23: a message was flagged on the phone and then deleted here, and Deleted Items named it without the
/// flag. It has to be asked for, or the flag is never heard of.
#[test]
fn a_flag_from_the_phone_outlives_our_deletion() {
    let server = Server {
        page: 3,
        partial: true,
        bare_arrivals: true,
        mentions: Mentions::EachTime,
        addresses: Addresses::ByPlace,
    };
    run(server, DELETED_BEFORE.into(), DELETED_AFTER.into());
}

/// What happened before the engine starts when a flag was lost by a move.
const MOVED_BEFORE: [Event; 24] = [
    Event::Undo,
    Event::Rescue(246, 58),
    Event::ActOnFolder(175, 127, 104),
    Event::Run(11),
    Event::Delete(165),
    Event::ActOnFolder(14, 242, 251),
    Event::Refresh,
    Event::Act(194, 186, 17),
    Event::Arrive(12),
    Event::Refuse(2),
    Event::Arrive(247),
    Event::NewFolder(227),
    Event::RenameFolder(110),
    Event::Read(159, false),
    Event::TimePasses,
    Event::MoveFolder(247, 249),
    Event::AddFolder(72),
    Event::Undo,
    Event::Empty(164),
    Event::RenameFolder(36),
    Event::RescueFolder(79),
    Event::Arrive(235),
    Event::Empty(183),
    Event::Read(159, false),
];

/// What happened with the engine running when a flag was lost by a move.
const MOVED_AFTER: [Event; 83] = [
    Event::Confirm,
    Event::Slow(true),
    Event::Nest,
    Event::Refresh,
    Event::Arrived,
    Event::DeleteInner,
    Event::SlowOuter,
    Event::Confirm,
    Event::Settle,
    Event::Throttle(3),
    Event::ActOnFolder(97, 178, 81),
    Event::Trouble(244),
    Event::Arrive(76),
    Event::ActOnFolder(5, 163, 0),
    Event::Settle,
    Event::ActOnFolder(5, 163, 0),
    Event::Refuse(2),
    Event::Rescue(163, 16),
    Event::RescueFolder(163),
    Event::Confirm,
    Event::Settle,
    Event::Refresh,
    Event::TimePasses,
    Event::Settle,
    Event::TryAgain,
    Event::Settle,
    Event::Confirm,
    Event::Arrive(86),
    Event::Arrive(38),
    Event::Trouble(118),
    Event::Slow(true),
    Event::Nest,
    Event::Refresh,
    Event::Arrived,
    Event::DeleteInner,
    Event::RescueFolder(188),
    Event::Confirm,
    Event::Settle,
    Event::ActOnFolder(224, 141, 133),
    Event::Read(142, false),
    Event::Nest,
    Event::Refresh,
    Event::Arrived,
    Event::DeleteInner,
    Event::Confirm,
    Event::Settle,
    Event::Restart,
    Event::Refresh,
    Event::Rescue(254, 105),
    Event::Read(229, true),
    Event::Run(5),
    Event::Rename(46),
    Event::ActOnFolder(50, 240, 94),
    Event::ExpireFolders,
    Event::RescueFolder(97),
    Event::ActOnFolder(71, 235, 227),
    Event::Run(5),
    Event::Pair,
    Event::Refresh,
    Event::Arrived,
    Event::Empty(0),
    Event::Slow(true),
    Event::Rescue(159, 159),
    Event::Confirm,
    Event::Settle,
    Event::Act(78, 250, 177),
    Event::Act(50, 72, 5),
    Event::RemoveFolder(240),
    Event::Arrive(85),
    Event::Move(148, 75),
    Event::Confirm,
    Event::Flag(141, false),
    Event::Confirm,
    Event::ActOnFolder(221, 153, 3),
    Event::ExpireMessages(77),
    Event::Trouble(30),
    Event::Act(39, 29, 16),
    Event::Flag(100, true),
    Event::Arrive(240),
    Event::Arrive(40),
    Event::ActOnFolder(25, 106, 68),
    Event::Wake,
    Event::Confirm,
];

/// Found on 2026-12-23: the same with a move into a folder that had been read after the message was flagged.
#[test]
fn a_flag_from_the_phone_outlives_our_move() {
    let server = Server {
        page: 4,
        partial: true,
        bare_arrivals: true,
        mentions: Mentions::EachTime,
        addresses: Addresses::ByPlace,
    };
    run(server, MOVED_BEFORE.into(), MOVED_AFTER.into());
}

/// What happened when an old answer destroyed a draft.
const RESCUED_AFTER: [Event; 35] = [
    Event::Act(7, 0, 0),
    Event::Settle,
    Event::Empty(0),
    Event::Refuse(2),
    Event::Confirm,
    Event::Settle,
    Event::Rescue(0, 0),
    Event::RescueFolder(0),
    Event::Refresh,
    Event::TimePasses,
    Event::Settle,
    Event::TryAgain,
    Event::Settle,
    Event::Pair,
    Event::Refresh,
    Event::Arrived,
    Event::Empty(0),
    Event::Confirm,
    Event::Settle,
    Event::Move(28, 8),
    Event::Pair,
    Event::Refresh,
    Event::Arrived,
    Event::Empty(0),
    Event::Slow(true),
    Event::Confirm,
    Event::Settle,
    Event::Act(7, 0, 103),
    Event::TryAgain,
    Event::Nest,
    Event::Refresh,
    Event::Arrived,
    Event::DeleteInner,
    Event::Confirm,
    Event::Settle,
];

/// Found on 2026-12-24: the server refused to delete a message for good, another device moved it from Deleted Items to
/// Drafts, and it was deleted here again. "Try again" then destroyed it in Drafts, before that move was sent: the user had
/// said yes to it in Deleted Items, and could have undone the second deletion. The slow look keeps the move waiting.
#[test]
fn a_draft_rescued_elsewhere_outlives_the_old_yes() {
    let server = Server {
        page: 3,
        partial: true,
        bare_arrivals: true,
        mentions: Mentions::Once,
        addresses: Addresses::ById,
    };
    run(server, vec![Event::Arrive(166)], RESCUED_AFTER.into());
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
        let server = Server {
            page,
            partial,
            bare_arrivals,
            mentions: if repeats { Mentions::EachTime } else { Mentions::Once },
            addresses: if by_id { Addresses::ById } else { Addresses::ByPlace },
        };
        run(server, before, after.into_iter().flatten().collect());
    }
}
