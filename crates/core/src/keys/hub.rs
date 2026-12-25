//! The hub of the keys: one task that takes commands and never waits for a key itself. Whatever takes a moment is a task of its
//! own that tells the interface when it is done, and the page and the reminder are looked at again after it.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use my_mail_auth::Ask;
use my_mail_confine::Secret;
use my_mail_model::Timestamp;
use my_mail_store::{KeyKind, StoreError};
use secrecy::ExposeSecret as _;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until};

use super::own::{Came, Keys, Listed, NotDone, addresses};
use super::view::{
    FileTrouble, KeyReminder, KeyRow, KeyState, KeyTrouble, KeysCommand, KeysDone, KeysEvent,
    KeysPage, KeysWork,
};
use super::workshop::{Fault, KeyFacts, Workshop};
use super::{Holder, Holders, Input};
use crate::Event;
use crate::accounts::TypedPassword;
use crate::accounts::ports::Vault;
use crate::event::EventSink;

/// How often it is looked at what ends.
const DAILY: Duration = Duration::from_hours(24);
/// The longest pause before what failed is tried again.
const LONGEST_PAUSE: Duration = Duration::from_mins(30);
/// How often passphrases in memory are looked at.
const SWEEP: Duration = Duration::from_secs(20);
/// Before its end a key is renewed, or the user is reminded.
const SOON: i64 = 30;
/// How long after a key was made its backup is asked for, and again.
const WEEK: i64 = 7 * 24 * 60 * 60 * 1000;
/// More than any file with keys has. The helper takes no more either.
const LARGEST: u64 = 5 * 1024 * 1024;

pub(super) struct Hub<V, W, H> {
    keys: Keys<V, W>,
    holders: Arc<H>,
    events: EventSink,
    work: JoinSet<()>,
    /// Something changed: the page and the reminder are looked at.
    news: Arc<Notify>,
    /// The page is open.
    is_open: Arc<AtomicBool>,
}

/// What a typed passphrase is from here on.
fn secret(typed: TypedPassword) -> Secret {
    Secret::from(typed.into_secret().expose_secret().as_bytes())
}

/// Reads the file the user chose, away from the runtime's threads.
async fn read(file: &Path) -> Result<Secret, KeyTrouble> {
    use std::io::{ErrorKind, Read as _};
    let file = file.to_path_buf();
    let read = tokio::task::spawn_blocking(move || {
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

impl<V: Vault, W: Workshop, H: Holders> Hub<V, W, H> {
    pub(super) fn new(keys: Keys<V, W>, holders: H, events: EventSink) -> Self {
        Self {
            keys,
            holders: Arc::new(holders),
            events,
            work: JoinSet::new(),
            news: Arc::default(),
            is_open: Arc::default(),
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
        ));
        let mut sweep_at = Instant::now() + SWEEP;
        loop {
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command),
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
        what: KeysWork,
        work: impl Future<Output = Result<KeysDone, KeyTrouble>> + Send + 'static,
    ) {
        let (events, news) = (self.events.clone(), Arc::clone(&self.news));
        self.work.spawn(async move {
            let event = match work.await {
                Ok(done) => KeysEvent::Done(done),
                Err(why) => KeysEvent::NotDone { what, why },
            };
            events.emit(Event::Keys(event));
            news.notify_one();
        });
    }

    fn command(&mut self, command: KeysCommand) {
        let (keys, holders) = (self.keys.clone(), Arc::clone(&self.holders));
        match command {
            KeysCommand::Open => {
                self.is_open.store(true, Ordering::Relaxed);
                self.news.notify_one();
            }
            KeysCommand::Close => self.is_open.store(false, Ordering::Relaxed),
            KeysCommand::Make {
                account,
                passphrase,
            } => self.start(KeysWork::Make, async move {
                let words = passphrase.map(secret);
                let all = holders.all().await;
                let holder = all.into_iter().find(|one| one.account == account);
                // It was removed while the dialog was open.
                let holder = holder.ok_or(KeyTrouble::Changed)?;
                let made = keys.make(&holder.name, &holder.address, words.as_ref());
                Ok(KeysDone::Made(made.await?))
            }),
            KeysCommand::BringIn {
                file,
                password,
                passphrase,
            } => self.start(KeysWork::BringIn, async move {
                let (password, words) = (secret(password), passphrase.map(secret));
                let file = read(&file).await?;
                let all = holders.all().await;
                let accounts = addresses(all.iter().map(|one| one.address.as_str()));
                let came = keys.bring_in(&file, &password, words.as_ref(), &accounts);
                Ok(brought_in(came.await?))
            }),
            KeysCommand::BackUp { key, password, to } => {
                self.start(KeysWork::BackUp(key), async move {
                    keys.back_up(key, &secret(password), to).await?;
                    Ok(KeysDone::BackedUp(key))
                });
            }
            KeysCommand::Unlock {
                key,
                passphrase,
                until_closed,
            } => self.start(KeysWork::Unlock(key), async move {
                keys.unlock(key, &secret(passphrase), until_closed).await?;
                Ok(KeysDone::Unlocked(key))
            }),
            KeysCommand::AskWhen { asks, passphrase } => {
                self.start(KeysWork::AskWhen, async move {
                    let words = passphrase.map(secret);
                    let left = keys.ask_when(asks, words.as_ref()).await?;
                    let left = left.into_iter().map(|(key, why)| (key, why.into()));
                    Ok(KeysDone::Asks {
                        asks,
                        left: left.collect(),
                    })
                });
            }
            KeysCommand::Renew { key } => self.start(KeysWork::Renew(key), async move {
                keys.renew(key, Ask::User).await?;
                Ok(KeysDone::Renewed(key))
            }),
            KeysCommand::Remove { key } => self.start(KeysWork::Remove(key), async move {
                keys.remove(key).await?;
                Ok(KeysDone::Removed(key))
            }),
            KeysCommand::SendAlong { key, goes_along } => {
                self.choose(key, move |choices| choices.goes_along = goes_along);
            }
            KeysCommand::RemindLater { key } => {
                let later = Timestamp::now().unix_millis().saturating_add(WEEK);
                let later = Timestamp::from_unix_millis(later);
                self.choose(key, move |choices| choices.remind_at = Some(later));
            }
        }
    }

    /// Notes a choice. The page says what became of it, and only a failure is told besides.
    fn choose(
        &mut self,
        key: super::OwnKeyId,
        change: impl FnOnce(&mut my_mail_store::KeyChoices) + Send + 'static,
    ) {
        let (keys, events) = (self.keys.clone(), self.events.clone());
        let news = Arc::clone(&self.news);
        self.work.spawn(async move {
            if let Err(error) = keys.store.choose_for_own_key(key, change).await {
                let why = KeyTrouble::from(NotDone::from(error));
                let what = KeysWork::Choose(key);
                events.emit(Event::Keys(KeysEvent::NotDone { what, why }));
            }
            news.notify_one();
        });
    }
}

/// Tells the page and the reminder whenever something changed. What changes meanwhile is told after it, once.
async fn tell<V: Vault, W: Workshop, H: Holders>(
    keys: Keys<V, W>,
    holders: Arc<H>,
    events: EventSink,
    news: Arc<Notify>,
    is_open: Arc<AtomicBool>,
) {
    let mut last = None;
    loop {
        news.notified().await;
        let holders = holders.all().await;
        let page = page(&keys, &holders).await;
        let reminder = reminder(&page.listed, &holders, SystemTime::now());
        if last != reminder {
            last = reminder;
            events.emit(Event::Keys(KeysEvent::Reminder(reminder)));
        }
        if is_open.load(Ordering::Relaxed) {
            events.emit(Event::Keys(KeysEvent::Page(page.page)));
        }
    }
}

/// What is done without anybody asking: what a start left, as soon as the credential store is open, and keys that end.
///
/// What fails is tried again after a pause that grows, and holds up neither the other keys nor their renewal.
async fn upkeep<V: Vault, W: Workshop>(keys: Keys<V, W>, news: Arc<Notify>, events: EventSink) {
    let first_pause = keys.smith.entries.look_every();
    let mut told = None;
    loop {
        let next = Instant::now() + DAILY;
        let (mut pause, mut has_renewed) = (first_pause, false);
        loop {
            let left = settled(&keys).await;
            if left != Some(Unsettled::Waits) && !has_renewed {
                renew_what_ends(&keys).await;
                has_renewed = true;
            }
            // What waits may wait long: the reminder doesn't.
            if pause == first_pause || left.is_none() {
                news.notify_one();
            }
            let failed = match &left {
                Some(Unsettled::Failed(why)) => Some(why.clone()),
                Some(Unsettled::Waits) => told.clone(),
                None => None,
            };
            if let Some(why) = failed.clone().filter(|_| told.is_none()) {
                let what = KeysWork::Upkeep;
                events.emit(Event::Keys(KeysEvent::NotDone { what, why }));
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
        let damaged = keys.store.damaged_files().await?.len();
        Ok::<_, NotDone>((listed, asks, damaged))
    };
    let (listed, asks, damaged_files) = match known.await {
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
    let is_due = |one: &&Listed| {
        one.own.choices.remind_at.is_none_or(|at| at <= today)
            && !one.own.is_damaged
            && !accounts_of(one, holders).is_empty()
    };
    let ends = listed.iter().filter(is_due).filter_map(|one| {
        // One that was taken back ended with that.
        let facts = one.facts.as_ref().filter(|facts| !facts.is_withdrawn)?;
        let limit = super::locksmith::seconds(now) + SOON * 24 * 60 * 60;
        let until = facts.until.filter(|until| *until <= limit)?;
        // What renews itself needs nobody, until it is late.
        let is_late = until <= super::locksmith::seconds(now);
        (facts.kind == KeyKind::Smime || !facts.can_be_renewed || is_late).then_some((until, one))
    });
    if let Some((until, one)) = ends.min_by_key(|(until, _)| *until) {
        return Some(KeyReminder::Ends {
            key: one.own.id,
            account: accounts_of(one, holders).first().copied(),
            until,
        });
    }
    let is_old = |one: &&Listed| {
        let week = one.own.added_at.unix_millis().saturating_add(WEEK);
        one.own.choices.is_made_here
            && one.own.backed_up_at.is_none()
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
        let what = match input {
            Input::Shutdown(reply) => {
                let _ = reply.send(());
                return;
            }
            Input::Command(KeysCommand::Open) => {
                events.emit(Event::Keys(KeysEvent::Page(KeysPage {
                    problem: Some(why.clone()),
                    ..KeysPage::default()
                })));
                continue;
            }
            Input::Command(KeysCommand::Close) => continue,
            Input::Command(KeysCommand::Make { .. }) => KeysWork::Make,
            Input::Command(KeysCommand::BringIn { .. }) => KeysWork::BringIn,
            Input::Command(KeysCommand::BackUp { key, .. }) => KeysWork::BackUp(key),
            Input::Command(KeysCommand::Unlock { key, .. }) => KeysWork::Unlock(key),
            Input::Command(KeysCommand::AskWhen { .. }) => KeysWork::AskWhen,
            Input::Command(KeysCommand::Renew { key }) => KeysWork::Renew(key),
            Input::Command(KeysCommand::Remove { key }) => KeysWork::Remove(key),
            Input::Command(
                KeysCommand::SendAlong { key, .. } | KeysCommand::RemindLater { key },
            ) => KeysWork::Choose(key),
        };
        let why = why.clone();
        events.emit(Event::Keys(KeysEvent::NotDone { what, why }));
    }
}
