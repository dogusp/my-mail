//! The hub: commands, what is told, and what is done without anybody asking.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::Ask;
use my_mail_model::AccountId;
use my_mail_store::StoreError;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::bench::{DAY, ME, Made, Step, WORDS, World, file, today};
use crate::Event;
use crate::accounts::TypedPassword;
use crate::accounts::tests::support::{Door, Op, failed};
use crate::event::EventSink;
use crate::keys::hub::{Hub, reminder, without_keys};
use crate::keys::view::{
    AskPassphrase, FileTrouble, KeyReminder, KeyState, KeyTrouble, KeysCommand, KeysDone,
    KeysEvent, KeysPage, KeysWork, OwnKeyId,
};
use crate::keys::workshop::{Fault, LeftOut};
use crate::keys::{Holder, Holders, Input};

const SECOND_WORDS: &str = "nine large quiet trees";

/// The accounts, which a test can change.
#[derive(Clone, Default)]
struct People(Arc<Mutex<Vec<Holder>>>);

#[allow(clippy::unused_async_trait_impl)] // The real one asks the accounts.
impl Holders for People {
    async fn all(&self) -> Vec<Holder> {
        self.0.lock().unwrap().clone()
    }
}

/// A hub that runs, and what it told.
struct Running {
    inputs: mpsc::UnboundedSender<Input>,
    events: mpsc::UnboundedReceiver<Event>,
    task: JoinHandle<()>,
    me: AccountId,
    people: People,
}

fn typed(words: &str) -> TypedPassword {
    TypedPassword::new(words.to_owned())
}

impl Running {
    fn start(world: &World) -> Self {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let (sink, events) = mpsc::unbounded_channel();
        let (me, people) = (AccountId::random(), People::default());
        people.0.lock().unwrap().push(Holder {
            account: me,
            name: "Alex".to_owned(),
            address: ME.to_owned(),
        });
        let hub = Hub::new(world.keys.clone(), people.clone(), EventSink::new(sink));
        Self {
            inputs,
            events,
            task: tokio::spawn(hub.run(receiver)),
            me,
            people,
        }
    }

    fn send(&self, command: KeysCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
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
        let done = self.next(|event| match event {
            KeysEvent::Done(done) => Some(done),
            KeysEvent::NotDone { what, why } => panic!("{what:?}: {why:?}"),
            _ => None,
        });
        done.await
    }

    async fn not_done(&mut self) -> (KeysWork, KeyTrouble) {
        let not = self.next(|event| match event {
            KeysEvent::NotDone { what, why } => Some((what, why)),
            KeysEvent::Done(done) => panic!("{done:?}"),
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
            KeysDone::Made(key) => key,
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
    hub.send(KeysCommand::Remove { key });
    assert_eq!(hub.done().await, KeysDone::Removed(key));
    hub.page(|page| page.keys.is_empty()).await;
    // Whatever is pressed on a row that is gone meanwhile is answered.
    hub.send(KeysCommand::Remove { key });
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
    assert_eq!(hub.not_done().await, (KeysWork::Make, KeyTrouble::Changed));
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
    };
    assert_eq!(reminder, Some(ends));
    assert_eq!(world.work.count(Step::Renew), 1);
    // "In a week."
    hub.send(KeysCommand::RemindLater { key: certificate });
    assert_eq!(hub.reminder().await, None);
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
    let to = std::path::PathBuf::from("x");
    for (command, what) in [
        (
            KeysCommand::Make {
                account: AccountId::random(),
                passphrase: None,
            },
            KeysWork::Make,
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
        (KeysCommand::Remove { key }, KeysWork::Remove(key)),
        (
            KeysCommand::SendAlong {
                key,
                goes_along: true,
            },
            KeysWork::Choose(key),
        ),
        (KeysCommand::RemindLater { key }, KeysWork::Choose(key)),
    ] {
        inputs.send(Input::Command(KeysCommand::Close)).unwrap();
        inputs.send(Input::Command(command)).unwrap();
        let Some(Event::Keys(KeysEvent::NotDone { what: told, why })) = events.recv().await else {
            panic!("{what:?}");
        };
        assert_eq!((told, why), (what, KeyTrouble::Failed));
    }
    inputs.send(Input::Command(KeysCommand::Open)).unwrap();
    let Some(Event::Keys(KeysEvent::Page(page))) = events.recv().await else {
        panic!("a page");
    };
    assert_eq!(page.problem, Some(KeyTrouble::Failed));
    let (reply, stopped) = oneshot::channel();
    inputs.send(Input::Shutdown(reply)).unwrap();
    stopped.await.unwrap();
    task.await.unwrap();
}
