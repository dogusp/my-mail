//! The hub of the keys: one task that takes commands and never waits for a key itself. Whatever takes a moment is a task of its
//! own that tells the interface when it is done, and the page and the reminder are looked at again after it.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use futures_util::FutureExt as _;
use my_mail_auth::Ask;
use my_mail_confine::Secret;
use my_mail_model::{DraftId, Timestamp};
use my_mail_store::{KeyKind, OwnKeyId, StoreError};
use secrecy::ExposeSecret as _;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until};

use super::known::Memory;
use super::own::{Came, Keys, Listed, NotDone, addresses};
use super::people::Offered;
use super::view::{
    FileTrouble, KeyReminder, KeyRow, KeyState, KeyTrouble, KeysCommand, KeysDone, KeysEvent,
    KeysPage, KeysTask, KeysWork, PeoplePage,
};
use super::workshop::{Fault, KeyFacts, Workshop};
use super::{ForDrafts, Holder, Holders, Input};
use crate::Event;
use crate::accounts::portal::{self, BrowserError};
use crate::accounts::ports::Vault;
use crate::accounts::{Bus, ParentWindow, TypedPassword};
use crate::event::EventSink;

/// How often it is looked at what ends.
const DAILY: Duration = Duration::from_hours(24);
/// The longest pause before what failed is tried again.
const LONGEST_PAUSE: Duration = Duration::from_mins(30);
/// How often passphrases in memory are looked at.
const SWEEP: Duration = Duration::from_secs(20);
/// Before its end a key is renewed, or the user is reminded.
const SOON: i64 = 30;
/// How long after a key was made its backup is asked for.
const WEEK: i64 = 7 * 24 * 60 * 60 * 1000;
/// How long after "In a month" it is asked for again.
const MONTH: i64 = 30 * 24 * 60 * 60 * 1000;
/// More than any file with keys has. The helper takes no more either.
const LARGEST: u64 = 5 * 1024 * 1024;

/// That something changed. The page and the reminder are looked at by one task, and the keys of others, which may take long, by another.
#[derive(Default)]
struct News {
    own: Notify,
    others: Notify,
}

impl News {
    fn tell(&self) {
        self.own.notify_one();
        self.others.notify_one();
    }
}

pub(super) struct Hub<V, W, H> {
    keys: Keys<V, W>,
    holders: Arc<H>,
    drafts: mpsc::UnboundedSender<ForDrafts>,
    /// Where the desktop shows a folder.
    bus: Bus,
    events: EventSink,
    work: JoinSet<()>,
    /// Something changed: the page and the reminder are looked at.
    news: Arc<News>,
    /// The page is open.
    is_open: Arc<AtomicBool>,
    /// The reminder is told again, whether it changed or not.
    is_wanted: Arc<AtomicBool>,
    /// What the last search found, until it is used or another one begins.
    offered: Arc<Offered>,
    /// The page "People's keys" is open.
    are_people_open: Arc<AtomicBool>,
    memory: Arc<Memory>,
}

/// What a typed passphrase is from here on.
fn secret(typed: TypedPassword) -> Secret {
    Secret::from(typed.into_secret().expose_secret().as_bytes())
}

/// Has the drafts leave this key. Which could not: without it they can't be opened any more. `None` when nobody can say.
async fn left_with(
    drafts: &mpsc::UnboundedSender<ForDrafts>,
    key: OwnKeyId,
) -> Option<BTreeSet<DraftId>> {
    let (reply, answer) = oneshot::channel();
    drafts.send(ForDrafts::Leave { key, reply }).ok()?;
    answer.await.ok()
}

/// Reads the file the user chose, away from the runtime's threads.
async fn read(file: &Path) -> Result<Secret, KeyTrouble> {
    use std::io::{ErrorKind, Read as _};
    let file = file.to_path_buf();
    let read = tokio::task::spawn_blocking(move || {
        // Before it is opened: Windows says of a folder that access is denied, and opening a pipe would wait for its other end.
        if !std::fs::metadata(&file)?.is_file() {
            return Err(std::io::Error::other("this is no file"));
        }
        let mut from = std::fs::File::open(file)?;
        let size = from.metadata()?.len();
        if size > LARGEST {
            return Ok(None);
        }
        // Into memory that is wiped, and read once: a private key may be in it without any passphrase.
        let mut bytes = Secret::zeros(usize::try_from(size).unwrap_or(0));
        from.read_exact(&mut bytes)?;
        Ok(Some(bytes))
    });
    let read = read
        .await
        .unwrap_or_else(|_| Err(std::io::Error::other("the reading was stopped")));
    match read {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) => Err(KeyTrouble::TooLarge),
        Err(error) => Err(KeyTrouble::File(match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => FileTrouble::NotFound,
            ErrorKind::PermissionDenied => FileTrouble::NotAllowed,
            _ => FileTrouble::Other,
        })),
    }
}

/// Shows the folder this file is in.
async fn show_folder_of(bus: &Bus, path: PathBuf, window: &ParentWindow) -> Result<(), KeyTrouble> {
    // The desktop gets the file itself, so that it finds the folder outside a sandbox too.
    let opened = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&path);
        file.map(|file| (path, file))
    });
    let opened = opened.await.map_err(|_| KeyTrouble::Failed)?;
    let (path, file) = opened.map_err(|_| KeyTrouble::File(FileTrouble::Other))?;
    match portal::open_folder_of(bus, &path, &file, window).await {
        // The user was asked which program to use, and thought better of it.
        Ok(()) | Err(BrowserError::Refused(1)) => Ok(()),
        Err(error) => {
            tracing::warn!(
                error = error.kind(),
                "the folder of the keys could not be shown"
            );
            Err(KeyTrouble::File(FileTrouble::Other))
        }
    }
}

impl<V: Vault, W: Workshop, H: Holders> Hub<V, W, H> {
    pub(super) fn new(
        keys: Keys<V, W>,
        holders: H,
        drafts: mpsc::UnboundedSender<ForDrafts>,
        bus: Bus,
        events: EventSink,
    ) -> Self {
        Self {
            keys,
            holders: Arc::new(holders),
            drafts,
            bus,
            events,
            work: JoinSet::new(),
            news: Arc::default(),
            is_open: Arc::default(),
            is_wanted: Arc::default(),
            offered: Arc::default(),
            are_people_open: Arc::default(),
            memory: Arc::default(),
        }
    }

    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        // For the hub's whole life, beside the work that was asked for.
        let mut always = JoinSet::new();
        always.spawn(upkeep(
            self.keys.clone(),
            Arc::clone(&self.news),
            self.events.clone(),
        ));
        always.spawn(tell(
            self.keys.clone(),
            Arc::clone(&self.holders),
            self.events.clone(),
            Arc::clone(&self.news),
            Arc::clone(&self.is_open),
            Arc::clone(&self.is_wanted),
        ));
        always.spawn(tell_people(
            self.keys.clone(),
            self.events.clone(),
            Arc::clone(&self.news),
            Arc::clone(&self.are_people_open),
            Arc::clone(&self.memory),
        ));
        let mut sweep_at = Instant::now() + SWEEP;
        loop {
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(task, command)) => self.command(task, command),
                    Some(Input::Shutdown(reply)) => {
                        always.shutdown().await;
                        self.work.shutdown().await;
                        if let Err(error) = self.keys.store.clone().close().await {
                            tracing::warn!(%error, "the keys were not closed cleanly");
                        }
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Some(done) = self.work.join_next(), if !self.work.is_empty() => {
                    if let Err(error) = done && error.is_panic() {
                        tracing::error!("a piece of work with a key failed");
                    }
                }
                () = sleep_until(sweep_at) => {
                    self.keys.smith.sweep();
                    sweep_at = Instant::now() + SWEEP;
                }
                Some(_) = always.join_next(), if !always.is_empty() => {
                    tracing::error!("nobody looks after the keys any more");
                }
            }
        }
    }

    /// Runs this beside the hub and tells what came of it.
    fn start(
        &mut self,
        (task, what): (KeysTask, KeysWork),
        work: impl Future<Output = Result<KeysDone, KeyTrouble>> + Send + 'static,
    ) {
        let (events, news) = (self.events.clone(), Arc::clone(&self.news));
        self.work.spawn(async move {
            // One that breaks is told like one that fails: whoever waits for it would wait for ever.
            let done = AssertUnwindSafe(work).catch_unwind().await;
            let done = done.unwrap_or_else(|_| {
                tracing::error!("a piece of work with a key broke off");
                Err(KeyTrouble::Failed)
            });
            let event = match done {
                Ok(done) => KeysEvent::Done { task, done },
                Err(why) => KeysEvent::NotDone { task, what, why },
            };
            events.emit(Event::Keys(event));
            news.tell();
        });
    }

    #[allow(clippy::too_many_lines, reason = "one command after the other")]
    fn command(&mut self, task: KeysTask, command: KeysCommand) {
        let (keys, holders) = (self.keys.clone(), Arc::clone(&self.holders));
        match command {
            KeysCommand::Open => {
                self.is_open.store(true, Ordering::Relaxed);
                self.news.tell();
            }
            KeysCommand::AskReminder => {
                self.is_wanted.store(true, Ordering::Relaxed);
                self.news.tell();
            }
            KeysCommand::Close => self.is_open.store(false, Ordering::Relaxed),
            KeysCommand::Make {
                account,
                passphrase,
            } => self.start((task, KeysWork::Make(account)), async move {
                let words = passphrase.map(secret);
                let all = holders.all().await;
                let holder = all.into_iter().find(|one| one.account == account);
                // It was removed while the dialog was open.
                let holder = holder.ok_or(KeyTrouble::Changed)?;
                let made = keys.make(&holder.name, &holder.address, words.as_ref());
                let key = made.await?;
                Ok(KeysDone::Made { account, key })
            }),
            KeysCommand::BringIn {
                file,
                password,
                passphrase,
            } => self.start((task, KeysWork::BringIn), async move {
                let (password, words) = (secret(password), passphrase.map(secret));
                let file = read(&file).await?;
                let all = holders.all().await;
                let accounts = addresses(all.iter().map(|one| one.address.as_str()));
                let came = keys.bring_in(&file, &password, words.as_ref(), &accounts);
                Ok(brought_in(came.await?))
            }),
            KeysCommand::BackUp { key, password, to } => {
                self.start((task, KeysWork::BackUp(key)), async move {
                    keys.back_up(key, &secret(password), to).await?;
                    Ok(KeysDone::BackedUp(key))
                });
            }
            KeysCommand::Unlock {
                key,
                passphrase,
                until_closed,
            } => self.start((task, KeysWork::Unlock(key)), async move {
                keys.unlock(key, &secret(passphrase), until_closed).await?;
                Ok(KeysDone::Unlocked(key))
            }),
            KeysCommand::AskWhen { asks, passphrase } => {
                self.start((task, KeysWork::AskWhen), async move {
                    let words = passphrase.map(secret);
                    let left = keys.ask_when(asks, words.as_ref()).await?;
                    let left = left.into_iter().map(|(key, why)| (key, why.into()));
                    Ok(KeysDone::Asks {
                        asks,
                        left: left.collect(),
                    })
                });
            }
            KeysCommand::Renew { key } => self.start((task, KeysWork::Renew(key)), async move {
                keys.renew(key, Ask::User).await?;
                Ok(KeysDone::Renewed(key))
            }),
            KeysCommand::CountMessages { key } => {
                let events = self.events.clone();
                self.work.spawn(async move {
                    match count(&keys, &*holders, key).await {
                        Ok(messages) => {
                            events.emit(Event::Keys(KeysEvent::Counted { task, messages }));
                        }
                        // The question is asked without it.
                        Err(error) => {
                            tracing::warn!(%error, "how many messages need a key could not be read");
                        }
                    }
                });
            }
            KeysCommand::Remove { key, with_drafts } => {
                let (drafts, holders) = (self.drafts.clone(), Arc::clone(&self.holders));
                self.start((task, KeysWork::Remove(key)), async move {
                    // Kept until it is gone, or stays: nothing new is encrypted for it meanwhile.
                    let going = keys.goes(key);
                    let removed = match left_with(&drafts, key).await {
                        // Never one that the user wasn't asked about.
                        Some(lost) if !lost.is_subset(&with_drafts) => {
                            Err(KeyTrouble::NeededByDrafts(lost))
                        }
                        Some(_) => remove(&keys, &*holders, key).await,
                        // Nobody can say that nothing would be lost.
                        None => Err(KeyTrouble::Failed),
                    };
                    drop(going);
                    if removed.is_err() {
                        // Nobody hears it when the drafts are closed already.
                        let _ = drafts.send(ForDrafts::Stays);
                    }
                    removed?;
                    Ok(KeysDone::Removed(key))
                });
            }
            KeysCommand::SendAlong { key, goes_along } => {
                self.choose((task, key), move |choices| choices.goes_along = goes_along);
            }
            KeysCommand::RemindLater { key } => {
                let later = Timestamp::now().unix_millis().saturating_add(MONTH);
                let later = Timestamp::from_unix_millis(later);
                self.choose((task, key), move |choices| choices.remind_at = Some(later));
            }
            command @ (KeysCommand::Publish { .. }
            | KeysCommand::Look { .. }
            | KeysCommand::AddFromFile { .. }
            | KeysCommand::UseFound { .. }) => self.among_people(task, command),
            command => self.on_people(task, command),
        }
    }

    /// What has to do with others: giving them one's own key, and looking for and keeping theirs.
    fn among_people(&mut self, task: KeysTask, command: KeysCommand) {
        let (keys, holders) = (self.keys.clone(), Arc::clone(&self.holders));
        match command {
            KeysCommand::Publish { key, account } => {
                self.start((task, KeysWork::Publish(key)), async move {
                    let all = holders.all().await;
                    let holder = all.into_iter().find(|one| one.account == account);
                    let holder = holder.ok_or(KeyTrouble::Changed)?;
                    let is_asked = keys.publish(key, &holder.address).await?;
                    Ok(KeysDone::Published { key, is_asked })
                });
            }
            KeysCommand::Look { address } => {
                let offered = Arc::clone(&self.offered);
                let (events, news) = (self.events.clone(), Arc::clone(&self.news));
                self.work.spawn(async move {
                    let event = match keys.look_for(&address, &offered).await {
                        Ok(looked) => KeysEvent::Looked { task, looked },
                        Err(why) => KeysEvent::NotDone {
                            task,
                            what: KeysWork::Look,
                            why: why.into(),
                        },
                    };
                    events.emit(Event::Keys(event));
                    news.tell();
                });
            }
            KeysCommand::AddFromFile { address, file } => {
                self.start((task, KeysWork::AddFromFile), async move {
                    let file = read(&file).await?;
                    keys.add_from_file(&address, &file).await?;
                    Ok(KeysDone::Kept { address })
                });
            }
            KeysCommand::UseFound { address } => {
                let offered = Arc::clone(&self.offered);
                self.start((task, KeysWork::UseFound), async move {
                    keys.use_found(&address, &offered).await?;
                    Ok(KeysDone::Kept { address })
                });
            }
            // The others are done in `command`.
            _ => {}
        }
    }

    /// The page "People's keys".
    fn on_people(&mut self, task: KeysTask, command: KeysCommand) {
        let (keys, memory) = (self.keys.clone(), Arc::clone(&self.memory));
        match command {
            KeysCommand::OpenPeople => {
                self.are_people_open.store(true, Ordering::Relaxed);
                self.news.others.notify_one();
            }
            KeysCommand::ClosePeople => self.are_people_open.store(false, Ordering::Relaxed),
            KeysCommand::AddPeople { file } => {
                self.start((task, KeysWork::AddPeople), async move {
                    let file = read(&file).await?;
                    Ok(keys.add_people(task, &file, &memory).await?)
                });
            }
            KeysCommand::SayOfKey { address, key, word } => {
                self.start((task, KeysWork::SayOfKey), async move {
                    keys.say(&address, &key, word).await?;
                    Ok(KeysDone::Said { address, key, word })
                });
            }
            KeysCommand::AlwaysEncrypt { address, is_on } => {
                self.start((task, KeysWork::AlwaysEncrypt), async move {
                    keys.always(&address, is_on).await?;
                    Ok(KeysDone::Always { address, is_on })
                });
            }
            KeysCommand::SavePublic { key, to } => {
                self.start((task, KeysWork::SavePublic), async move {
                    keys.save_public(&key, to).await?;
                    Ok(KeysDone::PublicSaved(key))
                });
            }
            KeysCommand::RemovePerson { address } => {
                self.start((task, KeysWork::RemovePerson), async move {
                    keys.remove_person(task, &address, &memory).await?;
                    Ok(KeysDone::PersonRemoved { address })
                });
            }
            KeysCommand::TrustCompany { asked, company } => {
                self.start((task, KeysWork::TrustCompany(company)), async move {
                    keys.trust(asked, company, &memory).await?;
                    Ok(KeysDone::CompanyTrusted(company))
                });
            }
            KeysCommand::RemoveCompany { company } => {
                self.start((task, KeysWork::RemoveCompany(company)), async move {
                    keys.distrust(task, company, &memory).await?;
                    Ok(KeysDone::CompanyRemoved(company))
                });
            }
            KeysCommand::DeleteDamaged { files } => {
                self.start((task, KeysWork::DeleteDamaged), async move {
                    let deleted = keys.store.delete_damaged_files(files).await;
                    if deleted.map_err(NotDone::from)? {
                        Ok(KeysDone::DamagedDeleted)
                    } else {
                        // They aren't what the user was asked about: he is asked anew.
                        Err(KeyTrouble::Changed)
                    }
                });
            }
            KeysCommand::ShowDamaged { window } => {
                let bus = self.bus.clone();
                self.start((task, KeysWork::ShowDamaged), async move {
                    let kept = keys.store.damaged_files().await.map_err(NotDone::from)?;
                    let path = kept.into_iter().next().ok_or(KeyTrouble::Changed)?;
                    show_folder_of(&bus, path, &window).await?;
                    Ok(KeysDone::DamagedShown)
                });
            }
            KeysCommand::UndoRemoval { removal } => {
                self.start((task, KeysWork::UndoRemoval), async move {
                    keys.undo(removal, &memory).await?;
                    Ok(KeysDone::Restored)
                });
            }
            // The others are done in `command` and `among_people`.
            _ => {}
        }
    }

    /// Notes a choice. The page says what became of it, and only a failure is told besides.
    fn choose(
        &mut self,
        (task, key): (KeysTask, super::OwnKeyId),
        change: impl FnOnce(&mut my_mail_store::KeyChoices) + Send + 'static,
    ) {
        let (keys, events) = (self.keys.clone(), self.events.clone());
        let news = Arc::clone(&self.news);
        self.work.spawn(async move {
            if let Err(error) = keys.store.choose_for_own_key(key, change).await {
                let why = KeyTrouble::from(NotDone::from(error));
                let what = KeysWork::Choose(key);
                events.emit(Event::Keys(KeysEvent::NotDone { task, what, why }));
            }
            news.tell();
        });
    }
}

/// How many messages were opened with a key: by the name that opening one notes (`OpenedNote::key`).
async fn count<V: Vault, W: Workshop>(
    keys: &Keys<V, W>,
    holders: &impl Holders,
    key: OwnKeyId,
) -> Result<u32, StoreError> {
    let name = keys.store.own_key_ref(key).await?;
    let name = name.name().as_bytes().to_vec();
    holders.count_opened_with(name).await
}

/// Removes a key, and with it the words of the messages it opened: those can't be opened any more. When they can't be forgotten the key stays.
async fn remove<V: Vault, W: Workshop>(
    keys: &Keys<V, W>,
    holders: &impl Holders,
    key: OwnKeyId,
) -> Result<(), KeyTrouble> {
    let name = keys.store.own_key_ref(key).await.map_err(NotDone::from)?;
    let name = name.name().as_bytes().to_vec();
    let forgotten = holders.forget_words_of(name.clone()).await;
    forgotten.map_err(NotDone::from)?;
    keys.remove(key).await?;
    // Those of a message that was opened with it meanwhile.
    if let Err(error) = holders.forget_words_of(name).await {
        tracing::warn!(%error, "words of a message may be left whose key is gone");
    }
    Ok(())
}

/// Tells the page and the reminder whenever something changed. What changes meanwhile is told after it, once.
async fn tell<V: Vault, W: Workshop, H: Holders>(
    keys: Keys<V, W>,
    holders: Arc<H>,
    events: EventSink,
    news: Arc<News>,
    is_open: Arc<AtomicBool>,
    is_wanted: Arc<AtomicBool>,
) {
    let mut last = None;
    loop {
        news.own.notified().await;
        let holders = holders.all().await;
        let page = page(&keys, &holders).await;
        let reminder = reminder(&page.listed, &holders, SystemTime::now());
        if is_wanted.swap(false, Ordering::Relaxed) || last != reminder {
            last = reminder;
            events.emit(Event::Keys(KeysEvent::Reminder(reminder)));
        }
        if is_open.load(Ordering::Relaxed) {
            events.emit(Event::Keys(KeysEvent::Page(page.page)));
        }
    }
}

/// The same for the page "People's keys". What changes while it is made is told after it.
async fn tell_people<V: Vault, W: Workshop>(
    keys: Keys<V, W>,
    events: EventSink,
    news: Arc<News>,
    are_open: Arc<AtomicBool>,
    memory: Arc<Memory>,
) {
    loop {
        news.others.notified().await;
        if are_open.load(Ordering::Relaxed) {
            let tell = |page| events.emit(Event::Keys(KeysEvent::People(page)));
            keys.people(&memory, tell).await;
        }
    }
}

/// What is done without anybody asking: what a start left, as soon as the credential store is open, and keys that end.
///
/// What fails is tried again after a pause that grows, and holds up neither the other keys nor their renewal.
async fn upkeep<V: Vault, W: Workshop>(keys: Keys<V, W>, news: Arc<News>, events: EventSink) {
    let first_pause = keys.smith.entries.look_every();
    let mut told = None;
    loop {
        let next = Instant::now() + DAILY;
        if let Err(error) = keys.forget_unseen().await {
            tracing::warn!(%error, "keys that nobody saw for a year are still here");
        }
        let (mut pause, mut has_renewed) = (first_pause, false);
        loop {
            let left = settled(&keys).await;
            if left != Some(Unsettled::Waits) && !has_renewed {
                renew_what_ends(&keys).await;
                has_renewed = true;
            }
            // What waits may wait long: the reminder doesn't.
            if pause == first_pause || left.is_none() {
                news.tell();
            }
            let failed = match &left {
                Some(Unsettled::Failed(why)) => Some(why.clone()),
                Some(Unsettled::Waits) => told.clone(),
                None => None,
            };
            if let Some(why) = failed.clone().filter(|_| told.is_none()) {
                let (task, what) = (KeysTask::next(), KeysWork::Upkeep);
                events.emit(Event::Keys(KeysEvent::NotDone { task, what, why }));
            }
            told = failed;
            if left.is_none() || Instant::now() + pause >= next {
                break;
            }
            sleep(pause).await;
            pause = pause.saturating_mul(2).min(LONGEST_PAUSE);
            // Nothing is done while it is locked, and nobody is asked to open it for this.
            while keys.smith.entries.check().await.is_err() {
                sleep(first_pause).await;
                pause = first_pause;
            }
        }
        sleep_until(next).await;
    }
}

/// Why something is still to be done.
#[derive(Debug, PartialEq, Eq)]
enum Unsettled {
    /// The credential store is locked.
    Waits,
    Failed(KeyTrouble),
}

/// Does what was left, and says why there is still something. `None` if there isn't.
async fn settled<V: Vault, W: Workshop>(keys: &Keys<V, W>) -> Option<Unsettled> {
    match keys.settle().await {
        Ok(settled) => {
            if !settled.lost.is_empty() {
                tracing::warn!(keys = settled.lost.len(), "the passphrase of a key is lost");
            }
            let failed = settled.failed.map(Unsettled::Failed);
            failed.or(settled.waits.then_some(Unsettled::Waits))
        }
        Err(error) => {
            tracing::warn!(%error, "what is left to do for the keys could not be done");
            Some(Unsettled::Failed(error.into()))
        }
    }
}

/// Renews every key that ends soon, if its passphrase can be had without asking.
async fn renew_what_ends<V: Vault, W: Workshop>(keys: &Keys<V, W>) {
    let Ok(all) = keys.list().await else {
        return;
    };
    for one in all {
        let ends = one.facts.as_ref().is_some_and(|facts| {
            facts.can_be_renewed && Keys::<V, W>::ends_within(facts, SOON, SystemTime::now())
        });
        // One that writes for nobody is only there for old mail, which it opens for ever.
        let is_used = one.own.addresses.iter().any(|(_, is_used)| *is_used);
        if ends && is_used {
            match keys.renew(one.own.id, Ask::Nobody).await {
                Ok(_) => tracing::info!("a key was renewed"),
                Err(error) => tracing::info!(%error, "a key is renewed later"),
            }
        }
    }
}

fn brought_in(came: super::own::BroughtIn) -> KeysDone {
    let (mut keys, mut before, mut not_taken) = (Vec::new(), Vec::new(), Vec::new());
    for one in came.keys {
        match one {
            Came::Here(key) => keys.push(key),
            Came::Before(key) => before.push(key),
            Came::NotTaken(why) => not_taken.push(why.into()),
        }
    }
    KeysDone::BroughtIn {
        keys,
        before,
        not_taken,
        left_out: came.left_out,
    }
}

struct Page {
    page: KeysPage,
    listed: Vec<Listed>,
}

async fn page<V: Vault, W: Workshop>(keys: &Keys<V, W>, holders: &[Holder]) -> Page {
    let known = async {
        let listed = keys.list().await?;
        let asks = keys.store.asks_for_passphrase().await?;
        let damaged = keys.store.look_at_damaged_files().await?;
        let people = super::known::count(&keys.store).await?;
        Ok::<_, NotDone>((listed, asks, damaged, people))
    };
    let (listed, asks, damaged_files, people) = match known.await {
        Ok(known) => known,
        Err(error) => {
            let page = KeysPage {
                problem: Some(error.into()),
                ..KeysPage::default()
            };
            return Page {
                page,
                listed: Vec::new(),
            };
        }
    };
    let helper = keys.smith.helper_trouble().await;
    let row = |one: &Listed| KeyRow {
        key: one.own.id,
        accounts: accounts_of(one, holders),
        facts: one.facts.clone(),
        state: state_of(one),
        is_made_here: one.own.choices.is_made_here,
        goes_along: one.own.choices.goes_along,
        is_published: one.own.choices.is_published,
        added_at: one.own.added_at,
        backed_up_at: one.own.backed_up_at,
    };
    let page = KeysPage {
        keys: listed.iter().map(row).collect(),
        asks,
        people,
        damaged_files,
        problem: helper.map(|fault: Fault| fault.into()),
    };
    Page { page, listed }
}

fn accounts_of(one: &Listed, holders: &[Holder]) -> Vec<my_mail_model::AccountId> {
    let writes_for = |holder: &&Holder| {
        let own = addresses([holder.address.as_str()]);
        let used = one.own.addresses.iter().filter(|(_, is_used)| *is_used);
        used.into_iter().any(|(address, _)| own.contains(address))
    };
    let accounts = holders.iter().filter(writes_for);
    accounts.map(|holder| holder.account).collect()
}

fn state_of(one: &Listed) -> KeyState {
    let is_withdrawn = |facts: &KeyFacts| facts.is_withdrawn;
    if one.own.is_damaged {
        KeyState::Damaged
    } else if one.is_gone {
        KeyState::PassphraseGone
    } else if one.own.withdrawal.is_some() || one.facts.as_ref().is_some_and(is_withdrawn) {
        KeyState::Withdrawn
    } else {
        KeyState::Good
    }
}

/// The one thing to remind of: what ends soonest, then the oldest key without a backup.
pub(super) fn reminder(
    listed: &[Listed],
    holders: &[Holder],
    now: SystemTime,
) -> Option<KeyReminder> {
    let today = Timestamp::from_unix_millis(super::locksmith::seconds(now).saturating_mul(1000));
    let is_due = |one: &&Listed| !one.own.is_damaged && !accounts_of(one, holders).is_empty();
    let ends = listed.iter().filter(is_due).filter_map(|one| {
        // One that was taken back ended with that.
        let facts = one.facts.as_ref().filter(|facts| !facts.is_withdrawn)?;
        let limit = super::locksmith::seconds(now) + SOON * 24 * 60 * 60;
        let until = facts.until.filter(|until| *until <= limit)?;
        // What renews itself needs nobody, until it is late.
        let is_late = until <= super::locksmith::seconds(now);
        (facts.kind == KeyKind::Smime || !facts.can_be_renewed || is_late)
            .then_some((until, one, facts))
    });
    if let Some((until, one, facts)) = ends.min_by_key(|(until, ..)| *until) {
        return Some(KeyReminder::Ends {
            key: one.own.id,
            account: accounts_of(one, holders).first().copied(),
            until,
            kind: facts.kind,
            can_be_renewed: facts.can_be_renewed,
        });
    }
    let is_old = |one: &&Listed| {
        let week = one.own.added_at.unix_millis().saturating_add(WEEK);
        one.own.choices.is_made_here
            && one.own.backed_up_at.is_none()
            // Only this can be put off. That a key ends is said all the same.
            && one.own.choices.remind_at.is_none_or(|at| at <= today)
            && week <= today.unix_millis()
    };
    let one = listed.iter().filter(is_due).find(is_old)?;
    Some(KeyReminder::NoBackup {
        key: one.own.id,
        account: accounts_of(one, holders).first().copied(),
    })
}

/// When the file of the keys can't be opened: mail goes on, and whoever asks is told why.
pub(super) async fn without_keys(
    error: StoreError,
    mut inputs: mpsc::UnboundedReceiver<Input>,
    events: EventSink,
) {
    let why = KeyTrouble::from(NotDone::from(error));
    while let Some(input) = inputs.recv().await {
        let (task, command) = match input {
            Input::Shutdown(reply) => {
                let _ = reply.send(());
                return;
            }
            Input::Command(task, command) => (task, command),
        };
        let what = match command {
            KeysCommand::Open => {
                events.emit(Event::Keys(KeysEvent::Page(KeysPage {
                    problem: Some(why.clone()),
                    ..KeysPage::default()
                })));
                continue;
            }
            KeysCommand::OpenPeople => {
                events.emit(Event::Keys(KeysEvent::People(PeoplePage {
                    problem: Some(why.clone()),
                    ..PeoplePage::default()
                })));
                continue;
            }
            KeysCommand::Close
            | KeysCommand::AskReminder
            | KeysCommand::ClosePeople
            | KeysCommand::CountMessages { .. } => continue,
            KeysCommand::Make { account, .. } => KeysWork::Make(account),
            KeysCommand::BringIn { .. } => KeysWork::BringIn,
            KeysCommand::BackUp { key, .. } => KeysWork::BackUp(key),
            KeysCommand::Unlock { key, .. } => KeysWork::Unlock(key),
            KeysCommand::AskWhen { .. } => KeysWork::AskWhen,
            KeysCommand::Renew { key } => KeysWork::Renew(key),
            KeysCommand::Remove { key, .. } => KeysWork::Remove(key),
            KeysCommand::SendAlong { key, .. } | KeysCommand::RemindLater { key } => {
                KeysWork::Choose(key)
            }
            KeysCommand::Publish { key, .. } => KeysWork::Publish(key),
            KeysCommand::Look { .. } => KeysWork::Look,
            KeysCommand::AddFromFile { .. } => KeysWork::AddFromFile,
            KeysCommand::UseFound { .. } => KeysWork::UseFound,
            KeysCommand::AddPeople { .. } => KeysWork::AddPeople,
            KeysCommand::SayOfKey { .. } => KeysWork::SayOfKey,
            KeysCommand::AlwaysEncrypt { .. } => KeysWork::AlwaysEncrypt,
            KeysCommand::SavePublic { .. } => KeysWork::SavePublic,
            KeysCommand::RemovePerson { .. } => KeysWork::RemovePerson,
            KeysCommand::TrustCompany { company, .. } => KeysWork::TrustCompany(company),
            KeysCommand::RemoveCompany { company } => KeysWork::RemoveCompany(company),
            KeysCommand::DeleteDamaged { .. } => KeysWork::DeleteDamaged,
            KeysCommand::ShowDamaged { .. } => KeysWork::ShowDamaged,
            KeysCommand::UndoRemoval { .. } => KeysWork::UndoRemoval,
        };
        let why = why.clone();
        events.emit(Event::Keys(KeysEvent::NotDone { task, what, why }));
    }
}
