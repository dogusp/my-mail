//! The hub: commands, what is told, and what is done without anybody asking.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::Ask;
use my_mail_model::{AccountId, DraftId};
use my_mail_store::StoreError;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::bench::{DAY, ME, Made, Step, WORDS, World, file, today};
use crate::Event;
use crate::accounts::tests::support::{Door, Op, failed};
use crate::accounts::{Bus, ParentWindow, TypedPassword};
use crate::event::EventSink;
use crate::keys::hub::{Hub, reminder, without_keys};
use crate::keys::view::{
    AskPassphrase, FileTrouble, KeyKind, KeyReminder, KeyState, KeyTrouble, KeysCommand, KeysDone,
    KeysEvent, KeysPage, KeysTask, KeysWork, OwnKeyId, PeoplePage, PersonState,
};
use crate::keys::workshop::{Fault, LeftOut};
use crate::keys::{ForDrafts, Holder, Holders, Input};

const SECOND_WORDS: &str = "nine large quiet trees";

/// The accounts, which a test can change, and the words that are kept of their encrypted messages.
#[derive(Clone, Default)]
struct People(Arc<Mutex<Vec<Holder>>>, Arc<Mutex<Words>>);

#[derive(Default)]
struct Words {
    /// The keys whose words were forgotten.
    forgotten: Vec<Vec<u8>>,
    /// They can't be: the disk is full. Nothing can be counted then either.
    is_full: bool,
    /// How many messages the keys of these names opened.
    opened: Vec<(Vec<u8>, u32)>,
}

#[allow(clippy::unused_async_trait_impl)] // The real one asks the accounts.
impl Holders for People {
    async fn all(&self) -> Vec<Holder> {
        self.0.lock().unwrap().clone()
    }

    async fn forget_words_of(&self, key: Vec<u8>) -> Result<(), StoreError> {
        let mut words = self.1.lock().unwrap();
        if words.is_full {
            return Err(StoreError::DiskFull {
                path: "mail.db".into(),
                source: Box::new(std::io::Error::other("synthetic")),
            });
        }
        words.forgotten.push(key);
        Ok(())
    }

    async fn count_opened_with(&self, key: Vec<u8>) -> Result<u32, StoreError> {
        let words = self.1.lock().unwrap();
        if words.is_full {
            return Err(StoreError::KeyNotFound);
        }
        let found = words.opened.iter().find(|(name, _)| *name == key);
        Ok(found.map_or(0, |(_, count)| *count))
    }
}

/// Whoever keeps the drafts.
struct Drafts {
    /// These would be lost with the key. `None`: nobody answers.
    lost: Option<BTreeSet<DraftId>>,
    /// What it heard: the key that is to go, or `None` for one that stays.
    heard: Vec<Option<OwnKeyId>>,
}

/// A hub that runs, and what it told.
struct Running {
    inputs: mpsc::UnboundedSender<Input>,
    events: mpsc::UnboundedReceiver<Event>,
    task: JoinHandle<()>,
    me: AccountId,
    people: People,
    drafts: Arc<Mutex<Drafts>>,
    /// The number of what was asked for last: the answer has it too.
    asked: Cell<KeysTask>,
}

fn typed(words: &str) -> TypedPassword {
    TypedPassword::new(words.to_owned())
}

impl Running {
    fn start(world: &World) -> Self {
        // No bus: nothing opens on the screen of whoever runs the tests.
        Self::on(world, Bus::Address("unix:path=/nowhere".to_owned()))
    }

    fn on(world: &World, bus: Bus) -> Self {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let (sink, events) = mpsc::unbounded_channel();
        let (me, people) = (AccountId::random(), People::default());
        people.0.lock().unwrap().push(Holder {
            account: me,
            name: "Alex".to_owned(),
            address: ME.to_owned(),
        });
        let drafts = Arc::new(Mutex::new(Drafts {
            lost: Some(BTreeSet::new()),
            heard: Vec::new(),
        }));
        let (say, mut said) = mpsc::unbounded_channel();
        let keeper = Arc::clone(&drafts);
        tokio::spawn(async move {
            while let Some(what) = said.recv().await {
                let mut keeper = keeper.lock().unwrap();
                match what {
                    ForDrafts::Leave { key, reply } => {
                        keeper.heard.push(Some(key));
                        if let Some(lost) = keeper.lost.clone() {
                            reply.send(lost).unwrap();
                        }
                    }
                    ForDrafts::Stays => keeper.heard.push(None),
                }
            }
        });
        let hub = Hub::new(
            world.keys.clone(),
            people.clone(),
            say,
            bus,
            EventSink::new(sink),
        );
        Self {
            inputs,
            events,
            task: tokio::spawn(hub.run(receiver)),
            me,
            people,
            drafts,
            asked: Cell::new(KeysTask::next()),
        }
    }

    fn send(&self, command: KeysCommand) {
        self.asked.set(KeysTask::next());
        self.inputs
            .send(Input::Command(self.asked.get(), command))
            .unwrap();
    }

    /// The next event about keys that is this.
    async fn next<T>(&mut self, mut wanted: impl FnMut(KeysEvent) -> Option<T>) -> T {
        let found = async {
            loop {
                match self.events.recv().await.expect("the hub runs") {
                    Event::Keys(event) => {
                        if let Some(found) = wanted(event) {
                            return found;
                        }
                    }
                    other => panic!("{other:?}"),
                }
            }
        };
        let found = tokio::time::timeout(Duration::from_secs(20), found);
        found.await.expect("it is told")
    }

    async fn done(&mut self) -> KeysDone {
        let asked = self.asked.get();
        let done = self.next(|event| match event {
            KeysEvent::Done { task, done } => {
                assert_eq!(task, asked, "{done:?}");
                Some(done)
            }
            KeysEvent::NotDone { what, why, .. } => panic!("{what:?}: {why:?}"),
            _ => None,
        });
        done.await
    }

    async fn not_done(&mut self) -> (KeysWork, KeyTrouble) {
        let asked = self.asked.get();
        let not = self.next(|event| match event {
            KeysEvent::NotDone { task, what, why } => {
                // Nobody asked for the upkeep.
                assert_eq!(task == asked, what != KeysWork::Upkeep, "{what:?}");
                Some((what, why))
            }
            KeysEvent::Done { done, .. } => panic!("{done:?}"),
            _ => None,
        });
        not.await
    }

    /// The next page that is like this.
    async fn page(&mut self, wanted: impl Fn(&KeysPage) -> bool) -> KeysPage {
        let page = self.next(|event| match event {
            KeysEvent::Page(page) => wanted(&page).then_some(page),
            _ => None,
        });
        page.await
    }

    async fn reminder(&mut self) -> Option<KeyReminder> {
        let told = self.next(|event| match event {
            KeysEvent::Reminder(reminder) => Some(reminder),
            _ => None,
        });
        told.await
    }

    async fn make(&mut self) -> OwnKeyId {
        self.send(KeysCommand::Make {
            account: self.me,
            passphrase: None,
        });
        match self.done().await {
            KeysDone::Made { account, key } => {
                assert_eq!(account, self.me);
                key
            }
            other => panic!("{other:?}"),
        }
    }

    async fn stop(self) {
        let (reply, stopped) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        stopped.await.unwrap();
        self.task.await.unwrap();
    }
}

#[tokio::test]
async fn a_key_is_made_backed_up_and_removed() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    hub.send(KeysCommand::Open);
    let empty = hub.page(|_| true).await;
    assert_eq!(empty, KeysPage::default());
    let key = hub.make().await;
    let page = hub.page(|page| !page.keys.is_empty()).await;
    let row = &page.keys[0];
    assert_eq!((row.key, &row.accounts[..]), (key, &[hub.me][..]));
    assert_eq!((row.state, row.is_made_here), (KeyState::Good, true));
    assert!(row.backed_up_at.is_none() && row.facts.is_some());

    let to = world.folder.path().join("backup.asc");
    let back_up = |words| KeysCommand::BackUp {
        key,
        password: typed(words),
        to: to.clone(),
    };
    hub.send(back_up("short"));
    let short = (KeysWork::BackUp(key), KeyTrouble::TooShort);
    assert_eq!(hub.not_done().await, short);
    assert!(!to.exists());
    hub.send(back_up(WORDS));
    assert_eq!(hub.done().await, KeysDone::BackedUp(key));
    assert!(to.exists());
    hub.page(|page| page.keys[0].backed_up_at.is_some()).await;

    hub.send(KeysCommand::SendAlong {
        key,
        goes_along: false,
    });
    hub.page(|page| !page.keys[0].goes_along).await;
    hub.send(KeysCommand::SendAlong {
        key,
        goes_along: true,
    });
    hub.page(|page| page.keys[0].goes_along).await;

    hub.send(KeysCommand::Renew { key });
    assert_eq!(hub.done().await, KeysDone::Renewed(key));
    hub.send(KeysCommand::Remove {
        key,
        with_drafts: BTreeSet::new(),
    });
    assert_eq!(hub.done().await, KeysDone::Removed(key));
    hub.page(|page| page.keys.is_empty()).await;
    // Whatever is pressed on a row that is gone meanwhile is answered.
    hub.send(KeysCommand::Remove {
        key,
        with_drafts: BTreeSet::new(),
    });
    assert_eq!(
        hub.not_done().await,
        (KeysWork::Remove(key), KeyTrouble::Changed)
    );
    hub.send(KeysCommand::SendAlong {
        key,
        goes_along: true,
    });
    assert_eq!(
        hub.not_done().await,
        (KeysWork::Choose(key), KeyTrouble::Changed)
    );
    hub.stop().await;
}

#[tokio::test]
async fn files_are_read_and_what_is_wrong_with_them_is_told() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let folder = world.folder.path().to_owned();
    let bring = |name: &str, words: &str| KeysCommand::BringIn {
        file: folder.join(name),
        password: typed(words),
        passphrase: None,
    };
    let write = |name: &str, bytes: &[u8]| std::fs::write(folder.join(name), bytes).unwrap();
    write("mine.p12", &file(WORDS, &[Made::pgp(1), Made::smime(2)]));
    write("text", b"nothing of the kind");
    // The largest that is looked into, and is nothing of the kind.
    let largest = 5 * 1024 * 1024;
    for (name, size) in [
        ("the largest", largest),
        ("one more", largest + 1),
        ("huge", 6 * largest),
    ] {
        let file = std::fs::File::create(folder.join(name)).unwrap();
        file.set_len(size).unwrap();
    }
    for (name, words, why) in [
        ("not there", "", KeyTrouble::File(FileTrouble::NotFound)),
        ("mine.p12/x", "", KeyTrouble::File(FileTrouble::NotFound)),
        (".", "", KeyTrouble::File(FileTrouble::Other)),
        ("huge", "", KeyTrouble::TooLarge),
        ("one more", "", KeyTrouble::TooLarge),
        ("the largest", "", KeyTrouble::BadFile),
        ("text", "", KeyTrouble::BadFile),
        ("mine.p12", "", KeyTrouble::WrongPassphrase),
    ] {
        hub.send(bring(name, words));
        assert_eq!(hub.not_done().await, (KeysWork::BringIn, why), "{name}");
    }
    world.work.will_leave_out(LeftOut::Damaged);
    hub.send(bring("mine.p12", WORDS));
    let KeysDone::BroughtIn {
        keys,
        before,
        not_taken,
        left_out,
    } = hub.done().await
    else {
        panic!("it is brought in");
    };
    assert_eq!((keys.len(), before.len(), not_taken.len()), (2, 0, 0));
    assert_eq!(left_out, [LeftOut::Damaged]);
    hub.send(bring("mine.p12", WORDS));
    let again = hub.done().await;
    assert!(
        matches!(again, KeysDone::BroughtIn { keys, before, .. } if keys.is_empty() && before.len() == 2)
    );
    hub.stop().await;
}

/// Opening a pipe waits for its other end, which may never come.
#[cfg(unix)]
#[tokio::test]
async fn a_pipe_is_not_waited_for() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let pipe = world.folder.path().join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    // The other end is there, so that this fails and does not wait if the pipe is opened.
    let _other_end = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&pipe)
        .unwrap();
    hub.send(KeysCommand::BringIn {
        file: pipe,
        password: typed(""),
        passphrase: None,
    });
    let why = KeyTrouble::File(FileTrouble::Other);
    assert_eq!(hub.not_done().await, (KeysWork::BringIn, why));
    hub.stop().await;
}

#[tokio::test]
async fn the_passphrase_is_asked_for_and_given() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let key = hub.make().await;
    let ask = |asks, words: Option<&str>| KeysCommand::AskWhen {
        asks,
        passphrase: words.map(typed),
    };
    hub.send(ask(AskPassphrase::EveryTime, None));
    let asks = |left| KeysDone::Asks {
        asks: AskPassphrase::EveryTime,
        left,
    };
    // The next key will be asked for; this one couldn't follow.
    let stays = asks(vec![(key, KeyTrouble::NoPassphrase)]);
    assert_eq!(hub.done().await, stays);
    hub.send(ask(AskPassphrase::EveryTime, Some(WORDS)));
    assert_eq!(hub.done().await, asks(Vec::new()));
    hub.send(KeysCommand::Open);
    hub.page(|page| page.asks == AskPassphrase::EveryTime).await;
    let to = world.folder.path().join("backup.asc");
    let back_up = || KeysCommand::BackUp {
        key,
        password: typed(SECOND_WORDS),
        to: to.clone(),
    };
    let unlock = |words| KeysCommand::Unlock {
        key,
        passphrase: typed(words),
        until_closed: false,
    };
    world.keys.smith.forget(key);
    hub.send(back_up());
    assert_eq!(
        hub.not_done().await,
        (KeysWork::BackUp(key), KeyTrouble::Ask)
    );
    hub.send(unlock(SECOND_WORDS));
    let wrong = (KeysWork::Unlock(key), KeyTrouble::WrongPassphrase);
    assert_eq!(hub.not_done().await, wrong);
    hub.send(unlock(WORDS));
    assert_eq!(hub.done().await, KeysDone::Unlocked(key));
    hub.send(back_up());
    assert_eq!(hub.done().await, KeysDone::BackedUp(key));
    hub.stop().await;
}

#[tokio::test]
async fn an_account_that_is_gone_gets_no_key() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let key = hub.make().await;
    hub.people.0.lock().unwrap().clear();
    hub.send(KeysCommand::Make {
        account: hub.me,
        passphrase: None,
    });
    assert_eq!(
        hub.not_done().await,
        (KeysWork::Make(hub.me), KeyTrouble::Changed)
    );
    // The key stays for old mail, and is nobody's.
    hub.send(KeysCommand::Open);
    let page = hub.page(|page| page.keys[0].accounts.is_empty()).await;
    assert_eq!(page.keys[0].key, key);
    hub.stop().await;
}

#[tokio::test]
async fn a_missing_helper_and_a_lost_passphrase_are_on_the_page() {
    let world = World::new().await;
    let key = world.make().await;
    let entry = super::bench::named(&world.stored(key).await.0);
    world.vault.lose(&entry);
    let mut hub = Running::start(&world);
    world
        .work
        .fail(Step::Probe, Fault::NotHere("no user namespaces".to_owned()));
    hub.send(KeysCommand::Open);
    let page = hub.page(|page| page.problem.is_some()).await;
    let why = KeyTrouble::NotHere("no user namespaces".to_owned());
    assert_eq!(page.problem, Some(why));
    hub.page(|page| page.keys[0].state == KeyState::PassphraseGone)
        .await;
    hub.stop().await;
}

/// Nothing is done with a locked store, and nobody is asked to open it. As soon as it is open, what was left is done.
#[tokio::test]
async fn what_was_left_waits_for_the_credential_store() {
    let mut world = World::new().await;
    world.vault.fail(Op::Delete, failed());
    let key = world.make().await;
    world.keys.remove(key).await.unwrap();
    assert_eq!(world.vault.passphrases(), 1);
    world.start_again().await;
    world.vault.set_door(Door::Locked);
    let hub = Running::start(&world);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((world.vault.passphrases(), world.vault.windows()), (1, 0));
    world.vault.set_door(Door::Open);
    for _ in 0..200 {
        if world.vault.passphrases() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((world.vault.passphrases(), world.vault.windows()), (0, 0));
    hub.stop().await;
}

/// A helper that breaks each time is asked less and less often, the other key is renewed, and the user hears of it once.
#[tokio::test]
async fn what_fails_is_tried_less_and_less_and_holds_up_nothing() {
    let mut world = World::new().await;
    let ending = Made {
        until: Some(today() + 10 * DAY),
        ..Made::pgp(1)
    };
    world.bring(&[ending]).await;
    // For an address of its own: the other one still writes for its own, too, and is renewed for that.
    let other = world.keys.make("Alex", "work@example.org", None).await;
    let key = other.unwrap();
    world.keys.renew(key, Ask::User).await.unwrap();
    world.start_again().await;
    for _ in 0..100 {
        world.work.fail(Step::Open, Fault::Broken);
    }
    let (opened, renewed) = (world.work.count(Step::Open), world.work.count(Step::Renew));
    let mut hub = Running::start(&world);
    let told = hub.not_done().await;
    assert_eq!(told, (KeysWork::Upkeep, KeyTrouble::Failed));
    assert_eq!(world.work.count(Step::Renew), renewed + 1);
    // From 50 ms on, each pause is twice as long as the one before.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let tried = world.work.count(Step::Open) - opened;
    assert!((3..=7).contains(&tried), "{tried}");
    while let Ok(event) = hub.events.try_recv() {
        let is_again = matches!(event, Event::Keys(KeysEvent::NotDone { .. }));
        assert!(!is_again, "{event:?}");
    }
    assert_eq!(world.work.count(Step::Renew), renewed + 1);
    hub.stop().await;
}

#[tokio::test]
async fn a_key_that_ends_is_renewed_and_a_certificate_is_told_of() {
    let world = World::new().await;
    let soon = today() + 10 * DAY;
    let ending = |made: Made| Made {
        until: Some(soon),
        ..made
    };
    world
        .bring(&[ending(Made::pgp(1)), ending(Made::smime(2))])
        .await;
    let certificate = world.all().await;
    let certificate = certificate
        .iter()
        .find(|one| one.key.kind() == my_mail_store::KeyKind::Smime)
        .unwrap()
        .id;
    let mut hub = Running::start(&world);
    let reminder = hub.reminder().await;
    let ends = KeyReminder::Ends {
        key: certificate,
        account: Some(hub.me),
        until: soon,
        kind: KeyKind::Smime,
        can_be_renewed: false,
    };
    assert_eq!(reminder, Some(ends));
    assert_eq!(world.work.count(Step::Renew), 1);
    // A backup can be put off, an end can't.
    hub.send(KeysCommand::RemindLater { key: certificate });
    put_off(&world).await;
    hub.send(KeysCommand::AskReminder);
    assert_eq!(hub.reminder().await, Some(ends));
    hub.stop().await;
}

/// Until it is stored that a key's reminder was put off.
async fn put_off(world: &World) {
    let stored = async {
        while world
            .all()
            .await
            .iter()
            .all(|one| one.choices.remind_at.is_none())
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let patience = Duration::from_secs(10);
    tokio::time::timeout(patience, stored)
        .await
        .expect("it is stored");
}

/// After a week, and then every month until there is a backup.
#[tokio::test]
async fn a_key_without_a_backup_is_told_of_after_a_week_and_then_every_month() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let key = hub.make().await;
    let holders = [Holder {
        account: hub.me,
        name: "Alex".to_owned(),
        address: ME.to_owned(),
    }];
    let missing = KeyReminder::NoBackup {
        key,
        account: Some(hub.me),
    };
    let told = async |days: u64| {
        let listed = world.keys.list().await.unwrap();
        let day = std::time::SystemTime::now() + Duration::from_secs(days * 24 * 60 * 60);
        reminder(&listed, &holders, day)
    };
    assert_eq!(told(6).await, None);
    assert_eq!(told(8).await, Some(missing));
    // "In a month."
    hub.send(KeysCommand::RemindLater { key });
    put_off(&world).await;
    assert_eq!(told(8).await, None);
    assert_eq!(told(29).await, None);
    assert_eq!(told(31).await, Some(missing));
    hub.stop().await;
}

/// Of two keys that end soon, only the one mail is written with is renewed.
#[tokio::test]
async fn a_key_nobody_writes_with_or_that_was_taken_back_is_not_renewed() {
    const OTHER: &str = "alex@example.org";
    for is_withdrawn in [false, true] {
        let world = World::new().await;
        let soon = today() + 10 * DAY;
        let ending = |no| Made {
            until: Some(soon),
            addresses: vec![ME.to_owned(), OTHER.to_owned()],
            ..Made::pgp(no)
        };
        // The older one, so it is looked at before the one that is renewed.
        world.bring(&[ending(1), ending(2)]).await;
        let (old, used) = (world.all().await[0].id, world.all().await[1].id);
        let store = &world.keys.store;
        store.use_own_key(used, ME.parse().unwrap()).await.unwrap();
        if is_withdrawn {
            store
                .use_own_key(old, OTHER.parse().unwrap())
                .await
                .unwrap();
            world.take_back(old).await;
        }
        let mut hub = Running::start(&world);
        hub.send(KeysCommand::Open);
        let until = |page: &KeysPage, no: usize| page.keys[no].facts.as_ref().unwrap().until;
        let page = hub.page(|page| until(page, 1) > Some(soon)).await;
        assert_eq!(until(&page, 0), Some(soon), "{is_withdrawn}");
        assert_eq!(world.work.count(Step::Renew), 1);
        let state = page.keys[0].state;
        assert_eq!(state == KeyState::Withdrawn, is_withdrawn);
        hub.stop().await;
    }
}

/// It ends for nobody any more. That it has no backup still matters: it opens old mail.
#[tokio::test]
async fn the_end_of_a_withdrawn_key_reminds_nobody() {
    let world = World::new().await;
    let over = Made {
        until: Some(today() - DAY),
        ..Made::smime(1)
    };
    world.bring(&[over]).await;
    let (key, store) = (world.all().await[0].id, &world.keys.store);
    store.use_own_key(key, ME.parse().unwrap()).await.unwrap();
    let holders = [Holder {
        account: AccountId::random(),
        name: "Alex".to_owned(),
        address: ME.to_owned(),
    }];
    let told = async || {
        let listed = world.keys.list().await.unwrap();
        reminder(&listed, &holders, std::time::SystemTime::now())
    };
    assert!(matches!(told().await, Some(KeyReminder::Ends { .. })));
    world.take_back(key).await;
    assert_eq!(told().await, None);
}

/// What can be asked for, and what of it could not be done.
fn commands(key: OwnKeyId) -> Vec<(KeysCommand, KeysWork)> {
    let to = std::path::PathBuf::from("x");
    let account = AccountId::random();
    vec![
        (
            KeysCommand::Make {
                account,
                passphrase: None,
            },
            KeysWork::Make(account),
        ),
        (
            KeysCommand::BringIn {
                file: to.clone(),
                password: typed(""),
                passphrase: None,
            },
            KeysWork::BringIn,
        ),
        (
            KeysCommand::BackUp {
                key,
                password: typed(""),
                to,
            },
            KeysWork::BackUp(key),
        ),
        (
            KeysCommand::Unlock {
                key,
                passphrase: typed(""),
                until_closed: false,
            },
            KeysWork::Unlock(key),
        ),
        (
            KeysCommand::AskWhen {
                asks: AskPassphrase::Never,
                passphrase: None,
            },
            KeysWork::AskWhen,
        ),
        (KeysCommand::Renew { key }, KeysWork::Renew(key)),
        (
            KeysCommand::Remove {
                key,
                with_drafts: BTreeSet::new(),
            },
            KeysWork::Remove(key),
        ),
        (
            KeysCommand::SendAlong {
                key,
                goes_along: true,
            },
            KeysWork::Choose(key),
        ),
        (KeysCommand::RemindLater { key }, KeysWork::Choose(key)),
        (
            KeysCommand::AddPeople { file: "x".into() },
            KeysWork::AddPeople,
        ),
        (
            KeysCommand::RemovePerson {
                address: ME.to_owned(),
            },
            KeysWork::RemovePerson,
        ),
        (
            KeysCommand::DeleteDamaged { files: Vec::new() },
            KeysWork::DeleteDamaged,
        ),
        (
            KeysCommand::ShowDamaged {
                window: ParentWindow::none(),
            },
            KeysWork::ShowDamaged,
        ),
        (
            KeysCommand::UndoRemoval {
                removal: KeysTask::next(),
            },
            KeysWork::UndoRemoval,
        ),
    ]
}

/// Without the file of the keys mail goes on, and whoever asks is told why.
#[tokio::test]
async fn without_a_file_of_keys_every_command_is_answered() {
    let world = World::new().await;
    let key = world.make().await;
    let (inputs, receiver) = mpsc::unbounded_channel();
    let (sink, mut events) = mpsc::unbounded_channel();
    let path = world.folder.path().join("keys.db");
    let task = tokio::spawn(without_keys(
        StoreError::NotOwned { path },
        receiver,
        EventSink::new(sink),
    ));
    for (command, what) in commands(key) {
        inputs
            .send(Input::Command(KeysTask::next(), KeysCommand::Close))
            .unwrap();
        let asked = KeysTask::next();
        inputs.send(Input::Command(asked, command)).unwrap();
        let Some(Event::Keys(KeysEvent::NotDone {
            task,
            what: told,
            why,
        })) = events.recv().await
        else {
            panic!("{what:?}");
        };
        assert_eq!(task, asked, "{what:?}");
        assert_eq!((told, why), (what, KeyTrouble::Failed));
    }
    inputs
        .send(Input::Command(KeysTask::next(), KeysCommand::Open))
        .unwrap();
    let Some(Event::Keys(KeysEvent::Page(page))) = events.recv().await else {
        panic!("a page");
    };
    assert_eq!(page.problem, Some(KeyTrouble::Failed));
    inputs
        .send(Input::Command(KeysTask::next(), KeysCommand::OpenPeople))
        .unwrap();
    let Some(Event::Keys(KeysEvent::People(page))) = events.recv().await else {
        panic!("a page of people");
    };
    assert_eq!(page.problem, Some(KeyTrouble::Failed));
    let (reply, stopped) = oneshot::channel();
    inputs.send(Input::Shutdown(reply)).unwrap();
    stopped.await.unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn looking_and_using_go_through_the_hub() {
    use crate::keys::workshop::{Found, FoundKey, KeyPlace, PlaceTrouble};

    const PAUL: &str = "paul@example.org";
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let made = Made::pgp(7);
    world.work.will_find(Found {
        offers: vec![FoundKey {
            key: made.key(),
            public: made.form(WORDS).public,
            above: Vec::new(),
            place: KeyPlace::Domain,
            until: None,
            over: None,
        }],
        ..Found::default()
    });
    hub.send(KeysCommand::Look {
        address: PAUL.to_owned(),
    });
    let looked = hub.next(|event| match event {
        KeysEvent::Looked { looked, .. } => Some(looked),
        _ => None,
    });
    let looked = looked.await;
    assert_eq!(looked.address, PAUL);
    assert!(looked.offer.is_some());
    hub.send(KeysCommand::UseFound {
        address: PAUL.to_owned(),
    });
    let kept = hub.next(|event| match event {
        KeysEvent::Done {
            done: KeysDone::Kept { address },
            ..
        } => Some(address),
        _ => None,
    });
    assert_eq!(kept.await, PAUL);

    // It is used already, the file isn't there, and the search fails.
    hub.send(KeysCommand::UseFound {
        address: PAUL.to_owned(),
    });
    let not_done = async |hub: &mut Running| {
        hub.next(|event| match event {
            KeysEvent::NotDone { what, why, .. } => Some((what, why)),
            _ => None,
        })
        .await
    };
    let again = not_done(&mut hub).await;
    assert_eq!(again, (KeysWork::UseFound, KeyTrouble::Changed));
    hub.send(KeysCommand::AddFromFile {
        address: PAUL.to_owned(),
        file: world.folder.path().join("nothing.asc"),
    });
    let missing = KeyTrouble::File(FileTrouble::NotFound);
    assert_eq!(not_done(&mut hub).await, (KeysWork::AddFromFile, missing));
    world.work.fail(Step::Find, Fault::Broken);
    hub.send(KeysCommand::Look {
        address: PAUL.to_owned(),
    });
    let failed = not_done(&mut hub).await;
    assert_eq!(failed, (KeysWork::Look, KeyTrouble::Failed));

    let key = world.make().await;
    world.work.list_fails(PlaceTrouble::Busy);
    let account = hub.me;
    hub.send(KeysCommand::Publish { key, account });
    let busy = KeyTrouble::List(PlaceTrouble::Busy);
    assert_eq!(not_done(&mut hub).await, (KeysWork::Publish(key), busy));
    let account = AccountId::random();
    hub.send(KeysCommand::Publish { key, account });
    let gone = not_done(&mut hub).await;
    assert_eq!(gone, (KeysWork::Publish(key), KeyTrouble::Changed));
}

#[tokio::test]
async fn the_reminder_is_told_again_to_who_asks() {
    let world = World::new().await;
    let mut hub = Running::start(&world);
    for _ in 0..2 {
        hub.send(KeysCommand::AskReminder);
        let told = hub.next(|event| match event {
            KeysEvent::Reminder(reminder) => Some(reminder),
            _ => None,
        });
        assert_eq!(told.await, None);
    }
}

/// The keys of others: the page is told while it is open, each answer has the number of what was asked, and no server is.
#[tokio::test]
async fn the_page_of_people_goes_through_the_hub() {
    use crate::keys::view::KeyWord;
    use crate::keys::workshop::{Found, FoundKey, KeyPlace, Whose};

    const PAUL: &str = "paul@example.org";
    let world = World::new().await;
    let mut hub = Running::start(&world);
    let people = async |hub: &mut Running, is_it: &dyn Fn(&PeoplePage) -> bool| {
        hub.next(|event| match event {
            KeysEvent::People(page) if is_it(&page) => Some(page),
            _ => None,
        })
        .await
    };
    hub.send(KeysCommand::OpenPeople);
    let nobody = people(&mut hub, &|_| true).await;
    assert_eq!(nobody, PeoplePage::default());

    let file = world.folder.path().join("paul.asc");
    std::fs::write(&file, b"a key").unwrap();
    let made = Made::pgp(7);
    world.work.will_have(Whose {
        people: vec![crate::keys::locksmith::key_address(PAUL).unwrap()],
        ..Whose::default()
    });
    world.work.will_find(Found {
        offers: vec![FoundKey {
            key: made.key(),
            public: made.form(WORDS).public,
            above: Vec::new(),
            place: KeyPlace::File,
            until: None,
            over: None,
        }],
        ..Found::default()
    });
    hub.send(KeysCommand::AddPeople { file });
    let added = KeysDone::PeopleAdded {
        kept: vec![PAUL.to_owned()],
        not_kept: Vec::new(),
    };
    assert_eq!(hub.done().await, added);
    let page = people(&mut hub, &|page| !page.people.is_empty()).await;
    assert_eq!(page.people[0].address, PAUL);

    hub.send(KeysCommand::SayOfKey {
        address: PAUL.to_owned(),
        key: made.key(),
        word: KeyWord::Same,
    });
    let said = KeysDone::Said {
        address: PAUL.to_owned(),
        key: made.key(),
        word: KeyWord::Same,
    };
    assert_eq!(hub.done().await, said);
    let is_compared = |page: &PeoplePage| {
        let state = page.people.first().map(|person| &person.state);
        matches!(state, Some(PersonState::Compared(_)))
    };
    people(&mut hub, &is_compared).await;

    hub.send(KeysCommand::RemovePerson {
        address: PAUL.to_owned(),
    });
    let removal = hub.asked.get();
    let removed = KeysDone::PersonRemoved {
        address: PAUL.to_owned(),
    };
    assert_eq!(hub.done().await, removed);
    people(&mut hub, &|page| page.people.is_empty()).await;
    hub.send(KeysCommand::UndoRemoval { removal });
    assert_eq!(hub.done().await, KeysDone::Restored);
    people(&mut hub, &is_compared).await;
    hub.send(KeysCommand::UndoRemoval { removal });
    let twice = hub.not_done().await;
    assert_eq!(twice.0, KeysWork::UndoRemoval);
    assert_eq!(world.work.count(Step::Find), 0);

    // Closed, nobody is told any more; the page of one's own keys says how many there are.
    hub.send(KeysCommand::ClosePeople);
    hub.send(KeysCommand::Open);
    assert_eq!(hub.page(|_| true).await.people, 1);
    hub.stop().await;
}

/// While my-mail is closed, something writes zeros over a part of the file with the keys, as after a file system was repaired.
async fn damaged(world: &mut World) {
    let damage = |folder: &std::path::Path| {
        let file = folder.join("keys").join("keys.db");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes[4096..8192].fill(0);
        std::fs::write(file, bytes).unwrap();
    };
    world.start_again_after(damage).await;
}

fn drafts(ids: &[i64]) -> BTreeSet<DraftId> {
    let ids = ids.iter().copied();
    ids.map(|id| DraftId::from_raw(id).unwrap()).collect()
}

fn needed_by(ids: &[i64]) -> KeyTrouble {
    KeyTrouble::NeededByDrafts(drafts(ids))
}

/// What is encrypted for a key can be opened by nothing else: with drafts that need it, or when nobody knows of them, it stays.
#[tokio::test]
async fn a_key_that_drafts_need_is_not_removed() {
    let world = World::new().await;
    let key = world.keys.make("Alex", ME, None).await.unwrap();
    let mut hub = Running::start(&world);
    #[allow(clippy::type_complexity, reason = "a table of cases")]
    let cases: [(Option<&[i64]>, &[i64], KeyTrouble); 6] = [
        (Some(&[1, 2]), &[], needed_by(&[1, 2])),
        // There are more by now than the user agreed to, or as many and another one among them, or only that one.
        (Some(&[1, 2, 3]), &[1, 2], needed_by(&[1, 2, 3])),
        (Some(&[2, 3]), &[1, 2], needed_by(&[2, 3])),
        (Some(&[3]), &[1, 2], needed_by(&[3])),
        (None, &[], KeyTrouble::Failed),
        (None, &[1, 2], KeyTrouble::Failed),
    ];
    for (lost, with_drafts, why) in cases {
        hub.drafts.lock().unwrap().lost = lost.map(drafts);
        hub.send(KeysCommand::Remove {
            key,
            with_drafts: drafts(with_drafts),
        });
        assert_eq!(hub.not_done().await, (KeysWork::Remove(key), why));
        assert!(!world.keys.is_going(key), "it is used again");
        assert_eq!(world.keys.store.own_keys().await.unwrap().len(), 1);
    }
    hub.drafts.lock().unwrap().lost = Some(BTreeSet::new());
    hub.send(KeysCommand::Remove {
        key,
        with_drafts: BTreeSet::new(),
    });
    assert_eq!(hub.done().await, KeysDone::Removed(key));
    assert_eq!(
        world.keys.store.own_keys().await.unwrap(),
        [] as [my_mail_store::OwnKey; 0]
    );
    let heard = std::mem::take(&mut hub.drafts.lock().unwrap().heard);
    let stayed = [Some(key), None].repeat(6);
    assert_eq!(heard, [stayed, vec![Some(key)]].concat());
}

/// Each key for itself, by the name that opening a message notes. Where nobody can say, nobody is told, and the hub goes on.
#[tokio::test]
async fn how_many_messages_need_a_key_is_counted_for_each() {
    let world = World::new().await;
    let first = world.keys.make("Alex", ME, None).await.unwrap();
    let older = world.keys.make("Alex", ME, None).await.unwrap();
    let mut hub = Running::start(&world);
    let name = async |key| {
        let name = world.keys.store.own_key_ref(key).await.unwrap();
        name.name().as_bytes().to_vec()
    };
    let opened = vec![(name(first).await, 214), (name(older).await, 1)];
    hub.people.1.lock().unwrap().opened = opened;
    let unknown = OwnKeyId::from_bytes([9; 16]);
    for (key, count) in [(first, 214), (older, 1)] {
        // What nobody can say isn't answered: the next answer is that to the next question.
        hub.send(KeysCommand::CountMessages { key: unknown });
        hub.send(KeysCommand::CountMessages { key });
        let asked = hub.asked.get();
        let counted = hub.next(|event| match event {
            KeysEvent::Counted { task, messages } => Some((task, messages)),
            KeysEvent::Done { .. } | KeysEvent::NotDone { .. } => panic!("{event:?}"),
            _ => None,
        });
        assert_eq!(counted.await, (asked, count));
    }
    hub.people.1.lock().unwrap().is_full = true;
    hub.send(KeysCommand::CountMessages { key: first });
    let nothing = tokio::time::timeout(
        Duration::from_millis(300),
        hub.next(|event| matches!(event, KeysEvent::Counted { .. }).then_some(())),
    );
    assert!(nothing.await.is_err());
    hub.stop().await;
}

/// The real store of the mail: only what this key opened counts.
#[tokio::test]
async fn the_mail_says_how_many_messages_a_key_opened() {
    let folder = tempfile::tempdir().unwrap();
    let store = my_mail_store::Store::open(folder.path().join("data"))
        .await
        .unwrap();
    assert_eq!(store.count_opened_with(vec![7; 20]).await.unwrap(), 0);
    let database = rusqlite::Connection::open(folder.path().join("data").join("mail.db")).unwrap();
    // The messages themselves don't matter here.
    database
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO opened_messages (message_id, key_name) VALUES
                 (1, x'0707070707070707070707070707070707070707'),
                 (2, x'0707070707070707070707070707070707070707'),
                 (3, x'0808080808080808080808080808080808080808'),
                 (4, NULL);",
        )
        .unwrap();
    assert_eq!(store.count_opened_with(vec![7; 20]).await.unwrap(), 2);
    assert_eq!(store.count_opened_with(vec![8; 20]).await.unwrap(), 1);
    assert_eq!(store.count_opened_with(vec![9; 20]).await.unwrap(), 0);
}

/// What a key opened isn't found by its words any more once the key is gone; when those can't be deleted, it is said, and the key stays.
#[tokio::test]
async fn the_words_of_what_a_key_opened_go_with_it() {
    let world = World::new().await;
    let key = world.keys.make("Alex", ME, None).await.unwrap();
    let name = world.keys.store.own_key_ref(key).await.unwrap();
    let name = name.name().as_bytes().to_vec();
    let mut hub = Running::start(&world);
    let remove = || KeysCommand::Remove {
        key,
        with_drafts: BTreeSet::new(),
    };
    hub.people.1.lock().unwrap().is_full = true;
    hub.send(remove());
    assert_eq!(
        hub.not_done().await,
        (KeysWork::Remove(key), KeyTrouble::DiskFull)
    );
    assert!(!world.keys.is_going(key), "it is used again");
    assert_eq!(world.keys.store.own_keys().await.unwrap().len(), 1);

    hub.people.1.lock().unwrap().is_full = false;
    hub.send(remove());
    assert_eq!(hub.done().await, KeysDone::Removed(key));
    let forgotten = std::mem::take(&mut hub.people.1.lock().unwrap().forgotten);
    assert_ne!(forgotten, [] as [Vec<u8>; 0]);
    assert!(forgotten.iter().all(|one| *one == name), "{forgotten:?}");
}

/// "Remove anyway": with those the user was asked about, or some of them.
#[tokio::test]
async fn a_key_goes_with_the_drafts_the_user_agreed_to_lose() {
    for lost in [&[1, 2, 3][..], &[2]] {
        let world = World::new().await;
        let key = world.keys.make("Alex", ME, None).await.unwrap();
        let mut hub = Running::start(&world);
        hub.drafts.lock().unwrap().lost = Some(drafts(lost));
        hub.send(KeysCommand::Remove {
            key,
            with_drafts: drafts(&[1, 2, 3]),
        });
        assert_eq!(hub.done().await, KeysDone::Removed(key), "{lost:?}");
        assert_eq!(
            world.keys.store.own_keys().await.unwrap(),
            [] as [my_mail_store::OwnKey; 0]
        );
        let heard = std::mem::take(&mut hub.drafts.lock().unwrap().heard);
        assert_eq!(heard, [Some(key)], "nobody is told that it stays");
    }
}

#[tokio::test]
async fn a_damaged_file_is_told_and_goes_only_when_the_user_says_so() {
    let mut world = World::new().await;
    let key = world.make().await;
    damaged(&mut world).await;
    let mut hub = Running::start(&world);
    hub.send(KeysCommand::Open);
    let page = hub.page(|_| true).await;
    assert_eq!((page.damaged_files.len(), page.keys.len()), (1, 1));
    let asked = page.damaged_files;

    hub.send(KeysCommand::Remove {
        key,
        with_drafts: BTreeSet::new(),
    });
    let blocked = (KeysWork::Remove(key), KeyTrouble::InDamagedFile);
    assert_eq!(hub.not_done().await, blocked);

    // It was replaced since the user was asked, or another came: it stays, and the page has what is there now.
    let kept = world.keys.store.damaged_files().await.unwrap().remove(0);
    let changed = (KeysWork::DeleteDamaged, KeyTrouble::Changed);
    let whole = std::fs::read(&kept).unwrap();
    std::fs::write(&kept, "repaired").unwrap();
    hub.send(KeysCommand::DeleteDamaged {
        files: asked.clone(),
    });
    assert_eq!(hub.not_done().await, changed);
    assert_eq!(std::fs::read(&kept).unwrap(), b"repaired");
    // One that was read while it was being replaced may come first.
    hub.page(|page| page.damaged_files[0].size == 8).await;
    std::fs::write(&kept, whole).unwrap();
    let files = world.keys.store.look_at_damaged_files().await.unwrap();
    let another = kept.with_file_name("keys.damaged-2.db");
    std::fs::write(&another, "found just now").unwrap();
    hub.send(KeysCommand::DeleteDamaged {
        files: files.clone(),
    });
    assert_eq!(hub.not_done().await, changed);
    assert!(kept.exists() && another.exists());
    let page = hub.page(|page| page.damaged_files.len() == 2).await;

    // One went.
    std::fs::remove_file(another).unwrap();
    hub.send(KeysCommand::DeleteDamaged {
        files: page.damaged_files,
    });
    assert_eq!(hub.not_done().await, changed);
    assert!(kept.exists());

    hub.send(KeysCommand::DeleteDamaged { files });
    assert_eq!(hub.done().await, KeysDone::DamagedDeleted);
    let page = hub.page(|page| page.damaged_files.is_empty()).await;
    assert_eq!(page.keys.len(), 1);
    hub.send(KeysCommand::Remove {
        key,
        with_drafts: BTreeSet::new(),
    });
    assert_eq!(hub.done().await, KeysDone::Removed(key));
    hub.stop().await;
}

/// Where a file can't be deleted, as on Windows while another program has it open: here a folder stands in its place.
#[tokio::test]
async fn a_damaged_file_that_stays_is_told_and_can_be_tried_again() {
    let mut world = World::new().await;
    world.make().await;
    damaged(&mut world).await;
    let kept = world.keys.store.damaged_files().await.unwrap().remove(0);
    std::fs::remove_file(&kept).unwrap();
    std::fs::create_dir(&kept).unwrap();
    let mut hub = Running::start(&world);
    let files = world.keys.store.look_at_damaged_files().await.unwrap();
    hub.send(KeysCommand::DeleteDamaged { files });
    let failed = (KeysWork::DeleteDamaged, KeyTrouble::Failed);
    assert_eq!(hub.not_done().await, failed);
    std::fs::remove_dir(&kept).unwrap();
    std::fs::write(&kept, "what is left").unwrap();
    let files = world.keys.store.look_at_damaged_files().await.unwrap();
    hub.send(KeysCommand::DeleteDamaged { files });
    assert_eq!(hub.done().await, KeysDone::DamagedDeleted);
    assert!(!kept.exists());
    hub.stop().await;
}

#[tokio::test]
async fn a_folder_that_cannot_be_shown_is_told() {
    let mut world = World::new().await;
    world.make().await;
    let show = || KeysCommand::ShowDamaged {
        window: ParentWindow::none(),
    };
    let mut hub = Running::start(&world);
    hub.send(show());
    let gone = (KeysWork::ShowDamaged, KeyTrouble::Changed);
    assert_eq!(hub.not_done().await, gone);
    hub.stop().await;

    damaged(&mut world).await;
    let mut hub = Running::start(&world);
    hub.send(show());
    let no_desktop = (KeysWork::ShowDamaged, KeyTrouble::File(FileTrouble::Other));
    assert_eq!(hub.not_done().await, no_desktop);
    hub.stop().await;
}

#[cfg(not(any(windows, target_os = "macos")))]
#[tokio::test]
async fn the_folder_of_a_damaged_file_is_shown() {
    use crate::accounts::network::tests::PrivateBus;
    use crate::accounts::portal::FakeFiles;

    let mut world = World::new().await;
    world.make().await;
    damaged(&mut world).await;
    let kept = world.keys.store.damaged_files().await.unwrap().remove(0);
    let kept = String::from_utf8_lossy(&std::fs::read(kept).unwrap()).into_owned();
    // Dismissing the desktop's question is no failure.
    for code in [0, 1, 2] {
        let bus = PrivateBus::start();
        let (_serving, read) = FakeFiles::serve(&bus, code, false).await;
        let mut hub = Running::on(&world, Bus::Address(bus.address.clone()));
        hub.send(KeysCommand::ShowDamaged {
            window: ParentWindow::none(),
        });
        if code == 2 {
            let no = (KeysWork::ShowDamaged, KeyTrouble::File(FileTrouble::Other));
            assert_eq!(hub.not_done().await, no);
        } else {
            assert_eq!(hub.done().await, KeysDone::DamagedShown);
        }
        let asked = ("folder", String::new(), kept.clone());
        assert_eq!(*read.lock().unwrap(), [asked]);
        hub.stop().await;
        // It closes the keys.
        world.start_again().await;
    }
}
