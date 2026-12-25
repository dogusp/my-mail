//! The hub over a real store and real files, with fake accounts and a fake password.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use my_mail_import::{Found, Kind, Losses, Means, OpenError, Options, Record, Source};
use my_mail_model::{AccountId, FolderId, FolderRole};
use my_mail_store::{ImportState, ImportWait};
use tokio::task::JoinHandle;

use super::*;
use crate::accounts::{ParentWindow, TypedPassword};
use crate::reading::tests::{Tokens, add_account, add_folder};
use crate::{Events, FileProblem};

mod large;
mod running;
mod server;
mod things;

/// Only one that hangs takes so long: a busy computer needs a minute for hundreds of events.
const PATIENCE: Duration = Duration::from_secs(150);
const GIB: u64 = 1024 * 1024 * 1024;

const RULES: choice::Rules = choice::Rules {
    separator: Some('/'),
    levels: 10,
    bytes: 200,
};

const FACTS: Facts = Facts {
    message: 100_000_000,
    a_day: None,
    room: None,
    can_take_out: true,
    rules: RULES,
};

static FREE: AtomicU64 = AtomicU64::new(100 * GIB);

#[derive(Clone, Default)]
struct Accounts {
    can: Arc<Mutex<HashMap<AccountId, Can>>>,
    after: Arc<Mutex<Option<Can>>>,
    /// The next answer to the question for the contacts; without it nobody answers.
    contacts: Arc<Mutex<Option<oneshot::Receiver<Option<String>>>>>,
    /// How often an account was asked.
    asked: Arc<Mutex<HashMap<AccountId, u32>>>,
    /// Holds up the answer that is given now, until it is told to go.
    late: Arc<Mutex<Option<Arc<tokio::sync::Notify>>>>,
    /// Why there is no way to an account's mail; `None`: there is one.
    closed: Arc<Mutex<Option<my_mail_provider::ErrorKind>>>,
    server: server::Server,
}

impl Takers for Accounts {
    type Way = server::Server;

    async fn can(&self, account: AccountId) -> Can {
        *self.asked.lock().unwrap().entry(account).or_default() += 1;
        let can = self.can.lock().unwrap().get(&account).cloned();
        let late = self.late.lock().unwrap().clone();
        if let Some(late) = late {
            late.notified().await;
        }
        can.unwrap_or(Can::NotNow(ImportNotNow::NoAnswer))
    }

    async fn allow(&self, _account: AccountId, _window: ParentWindow) -> Can {
        let after = self.after.lock().unwrap().clone();
        match after {
            Some(can) => can,
            None => std::future::pending().await,
        }
    }

    async fn allow_contacts(&self, _account: AccountId, _window: ParentWindow) -> Option<String> {
        let answer = self.contacts.lock().unwrap().take();
        match answer {
            Some(answer) => answer.await.unwrap(),
            None => std::future::pending().await,
        }
    }

    fn way(&self, _account: AccountId) -> Result<server::Server, way::Fault> {
        match *self.closed.lock().unwrap() {
            Some(kind) => Err(kind.into()),
            None => Ok(self.server.clone()),
        }
    }
}

/// Accounts for mail alone; the others are in [`things`].
struct NoHomes;

impl Homes for NoHomes {
    fn calendars(&self, _: AccountId) -> homes::Answer<'_, homes::Takes<homes::CalendarHome>> {
        Box::pin(std::future::ready(homes::Takes::Never))
    }

    fn contacts(&self, _: AccountId) -> homes::Answer<'_, homes::Takes<homes::ContactHome>> {
        Box::pin(std::future::ready(homes::Takes::Never))
    }

    fn is_empty<'a>(
        &'a self,
        _: AccountId,
        _: &'a my_mail_model::RemoteId,
    ) -> homes::Answer<'a, Result<bool, way::Fault>> {
        Box::pin(std::future::ready(Ok(false)))
    }

    fn changed(&self, _: AccountId, _: my_mail_store::ImportKind) {}

    fn look_again(&self, _: my_mail_store::ImportKind) {}
}

/// The real files, but with a password if there is one, and as Outlook's.
#[derive(Clone, Default)]
struct Shelf {
    password: Option<&'static str>,
    breaks: Arc<AtomicBool>,
}

struct Book {
    inner: Source,
    password: Option<&'static str>,
    is_open: bool,
}

impl look::Files for Shelf {
    type Open = Book;

    async fn open(&self, paths: Vec<PathBuf>, options: Options) -> Result<Book, OpenError> {
        assert!(!self.breaks.load(Ordering::Relaxed), "planted");
        Ok(Book {
            inner: Source::open(paths, options).await?,
            password: self.password,
            is_open: self.password.is_none(),
        })
    }

    async fn resume(&self, record: Record, options: Options) -> Result<Book, OpenError> {
        Ok(Book {
            inner: Source::resume(record, options).await?,
            password: self.password,
            is_open: self.password.is_none(),
        })
    }
}

impl look::Opened for Book {
    fn kind(&self) -> Kind {
        match self.password {
            Some(_) => Kind::Outlook,
            None => self.inner.kind(),
        }
    }

    fn has_password(&self) -> bool {
        self.password.is_some()
    }

    fn unlock(
        &mut self,
        password: &TypedPassword,
    ) -> impl Future<Output = Result<bool, OpenError>> + Send {
        self.is_open = Some(password) == self.password.map(typed).as_ref();
        std::future::ready(Ok(self.is_open))
    }

    async fn read(
        &mut self,
        key: my_mail_import::Key,
        out: &std::fs::File,
    ) -> Result<my_mail_import::Given, my_mail_import::ReadError> {
        look::Opened::read(&mut self.inner, key, out).await
    }

    async fn read_item(
        &mut self,
        number: u32,
        at: u64,
        now: &my_mail_import::ItemNow,
    ) -> Result<my_mail_import::GivenItem, my_mail_import::ReadError> {
        look::Opened::read_item(&mut self.inner, number, at, now).await
    }

    async fn look(&mut self, found: mpsc::Sender<Found>) -> Result<(Record, Losses), OpenError> {
        assert!(self.is_open, "nothing is read without the password");
        look::Opened::look(&mut self.inner, found).await
    }
}

fn typed(password: &str) -> TypedPassword {
    TypedPassword::new(password.to_owned())
}

struct Bench {
    store: Store,
    /// Two of them.
    accounts: [AccountId; 2],
    takers: Accounts,
    shelf: Shelf,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    clock: Clock,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    files: tempfile::TempDir,
    _data: tempfile::TempDir,
}

fn start_hub(
    store: &Store,
    takers: &Accounts,
    shelf: &Shelf,
    mailboxes: &watch::Sender<Mailboxes<Tokens>>,
    network: &watch::Sender<Connectivity>,
    clock: Clock,
    free_space: FreeSpace,
) -> (mpsc::UnboundedSender<Input>, Events, JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = open(Parts {
        store: store.clone(),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        mail: None,
        takers: takers.clone(),
        homes: Arc::new(NoHomes),
        files: shelf.clone(),
        free_space,
        pace: Pace {
            // On a fast clock only what has to be told at once is.
            tell: match clock.times() {
                1 => Duration::from_millis(5),
                _ => Duration::from_hours(1),
            },
            ..Pace::default()
        },
        clock,
        events: EventSink::new(tx),
    });
    (opened.inputs, Events::new(rx), tokio::spawn(opened.run))
}

impl Bench {
    async fn new() -> Self {
        Self::with(Shelf::default(), |_| Some(100 * GIB)).await
    }

    /// Without a connection: what is to be brought in stays where it is.
    async fn with(shelf: Shelf, free_space: FreeSpace) -> Self {
        Self::on(shelf, free_space, Connectivity::Offline, Clock::REAL).await
    }

    async fn on(shelf: Shelf, free_space: FreeSpace, network: Connectivity, clock: Clock) -> Self {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path().join("data")).await.unwrap();
        let accounts = [add_account(&store, 1).await, add_account(&store, 2).await];
        let takers = Accounts::default();
        for account in accounts {
            takers.can.lock().unwrap().insert(account, Can::Yes(FACTS));
        }
        let mailboxes =
            watch::Sender::new(accounts.map(|account| (account, Tokens::default())).into());
        let network = watch::Sender::new(network);
        let (inputs, events, hub) = start_hub(
            &store, &takers, &shelf, &mailboxes, &network, clock, free_space,
        );
        Self {
            store,
            accounts,
            takers,
            shelf,
            mailboxes,
            network,
            clock,
            inputs,
            events,
            hub,
            files: tempfile::tempdir().unwrap(),
            _data: data,
        }
    }

    fn file(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.files.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn send(&self, command: ImportCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn take(&self, path: &Path) {
        self.send(ImportCommand::Take {
            paths: vec![path.to_path_buf()],
            into: None,
        });
    }

    fn start(&self) {
        let window = ParentWindow::none();
        self.send(ImportCommand::Start { window });
    }

    async fn event(&mut self) -> ImportEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        match event.expect("an event in time").unwrap() {
            Event::Import(event) => event,
            other => panic!("{other:?}"),
        }
    }

    /// The next dialog for which `is` holds.
    async fn dialog(&mut self, is: impl Fn(&ImportDialog) -> bool) -> ImportDialog {
        loop {
            if let ImportEvent::Dialog(Some(dialog)) = self.event().await
                && is(&dialog)
            {
                return *dialog;
            }
        }
    }

    async fn closed(&mut self) {
        while self.event().await != ImportEvent::Dialog(None) {}
    }

    async fn what(&mut self) -> ImportDialog {
        self.dialog(|dialog| matches!(dialog, ImportDialog::What { .. }))
            .await
    }

    /// The second step, once `is` holds for it.
    async fn target(&mut self, is: impl Fn(&ImportWhere) -> bool) -> ImportWhere {
        let found = self
            .dialog(|dialog| matches!(dialog, ImportDialog::Where(target) if is(target)))
            .await;
        match found {
            ImportDialog::Where(target) => *target,
            other => panic!("{other:?}"),
        }
    }

    async fn refused(&mut self) -> ImportRefusal {
        let refused = self
            .dialog(|dialog| matches!(dialog, ImportDialog::Refused { .. }))
            .await;
        match refused {
            ImportDialog::Refused { why, .. } => why,
            other => panic!("{other:?}"),
        }
    }

    async fn rows(&mut self, is: impl Fn(&[ImportRow]) -> bool) -> Vec<ImportRow> {
        loop {
            if let ImportEvent::Rows(rows) = self.event().await
                && is(&rows)
            {
                return rows;
            }
        }
    }

    /// Brings in a file as far as the queue.
    async fn queued(&mut self, name: &str, bytes: &str) -> my_mail_store::ImportId {
        let path = self.file(name, bytes);
        self.take(&path);
        let first = self
            .dialog(|dialog| {
                matches!(
                    dialog,
                    ImportDialog::What { .. } | ImportDialog::Labels { .. }
                )
            })
            .await;
        if matches!(first, ImportDialog::Labels { .. }) {
            // The guesses are right.
            self.send(ImportCommand::Continue);
            self.what().await;
        }
        self.send(ImportCommand::Continue);
        self.target(|target| target.account.is_some()).await;
        self.start();
        self.closed().await;
        self.store.imports().await.unwrap().last().unwrap().id
    }

    async fn stop(self) {
        let (reply, stopped) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        stopped.await.unwrap();
        self.hub.await.unwrap();
        self.store.close().await.unwrap();
    }

    /// my-mail ends and starts again.
    async fn restart(&mut self) {
        let (reply, stopped) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        stopped.await.unwrap();
        let (inputs, events, hub) = start_hub(
            &self.store,
            &self.takers,
            &self.shelf,
            &self.mailboxes,
            &self.network,
            self.clock,
            |_| Some(100 * GIB),
        );
        (self.inputs, self.events, self.hub) = (inputs, events, hub);
    }

    fn can(&self, account: usize, can: Can) {
        let account = self.accounts[account];
        self.takers.can.lock().unwrap().insert(account, can);
    }
}

/// A folder my-mail knows, with a name and an id that are not the same.
async fn named_folder(
    store: &Store,
    account: AccountId,
    id: &str,
    name: &str,
    role: FolderRole,
) -> FolderId {
    let folder = my_mail_model::RemoteFolder {
        server_id: id.parse().unwrap(),
        parent: None,
        name: my_mail_model::FolderName::new(name),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    };
    let page = my_mail_store::FolderPage {
        changes: vec![my_mail_store::FolderChange::Upsert(folder)],
        cursor: my_mail_model::DeltaCursor::Next("folders".parse().unwrap()),
    };
    let applied = store.apply_folder_page(account, page).await.unwrap();
    applied.added[0]
}

fn mails(count: usize) -> String {
    (0..count).fold(String::new(), |mut all, index| {
        write!(
            all,
            "From a@example.com Mon Mar  3 10:12:00 2014\nSubject: {index}\nMessage-ID: <{index}@example.com>\n\
             Date: Mon, 3 Mar 2014 10:12:00 +0000\n\ntext {index}\n\n"
        )
        .unwrap();
        all
    })
}

/// A Takeout with labels my-mail does not know.
fn takeout(labels: &[&str]) -> String {
    labels
        .iter()
        .enumerate()
        .fold(String::new(), |mut all, (index, label)| {
            write!(
            all,
            "From 1@xxx Mon Mar 03 10:12:00 +0000 2014\nX-GM-THRID: 14\nX-Gmail-Labels: {label}\n\
             Subject: {index}\nMessage-ID: <{index}@example.com>\n\ntext\n\n"
        )
        .unwrap();
            all
        })
}

#[tokio::test]
async fn a_file_is_looked_through_and_written_down() {
    let mut bench = Bench::new().await;
    let path = bench.file("old-mail.mbox", mails(1200));
    bench.take(&path);
    let looking = bench.dialog(|_| true).await;
    assert!(matches!(
        &looking,
        ImportDialog::Looking { name, is_again: false, .. } if name.as_str() == "old-mail.mbox"
    ));
    let ImportDialog::What {
        messages,
        chosen,
        first,
        folders,
        has_labels: false,
        ..
    } = bench.what().await
    else {
        panic!("no first step");
    };
    assert_eq!((messages, chosen), (1200, 1200));
    assert_eq!(first, Some(Timestamp::from_unix_millis(1_393_841_520_000)));
    assert_eq!(folders.len(), 1);
    // Nothing goes on while nothing is chosen.
    let want = |is_wanted| ImportCommand::Want {
        folder: folders[0].folder,
        is_wanted,
    };
    bench.send(want(false));
    bench.send(ImportCommand::Continue);
    bench
        .dialog(|dialog| matches!(dialog, ImportDialog::What { chosen: 0, folders, .. } if folders[0].tick == ImportTick::Off))
        .await;
    bench.send(want(true));
    bench.send(ImportCommand::Continue);
    let target = bench.target(|target| target.account.is_some()).await;
    assert_eq!(target.account, Some(bench.accounts[0]));
    assert_eq!(target.folder, "Imported from old-mail");
    assert_eq!((target.messages, target.trouble), (1200, None));
    assert!(!target.is_outlook);
    // And back again.
    bench.send(ImportCommand::Back);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|_| true).await;
    bench.send(ImportCommand::Account(bench.accounts[1]));
    bench.send(ImportCommand::Name("  ".to_owned()));
    bench.send(ImportCommand::Name("Old/mail".to_owned()));
    bench.target(|target| target.folder == "Old/mail").await;
    bench.start();
    bench.closed().await;

    let imports = bench.store.imports().await.unwrap();
    let [own] = &imports[..] else {
        panic!("{imports:?}");
    };
    assert_eq!(own.state, ImportState::Queued);
    assert_eq!((own.account, own.chosen), (Some(bench.accounts[1]), 1200));
    // What the server takes for a separator is none.
    assert_eq!(own.new_name.as_ref().unwrap().as_str(), "Old-mail");
    let folders = bench.store.import_folders(own.id).await.unwrap();
    assert_eq!(folders[0].path.as_ref().unwrap().as_str(), "[]");
    let waiting = bench.store.waiting_import_items(own.id, 0, 5000).await;
    assert_eq!(waiting.unwrap().len(), 1200);
    // What reads the messages later finds the files by what is stored.
    let record = bench.store.import_record(own.id).await.unwrap().unwrap();
    let record: Record = serde_json::from_str(record.as_str()).unwrap();
    assert_eq!(record.places(), [path]);
    bench.stop().await;
}

#[tokio::test]
async fn labels_are_asked_about_and_the_file_is_looked_through_again() {
    let mut bench = Bench::new().await;
    let file = takeout(&["Kosz", "Kosz", "Praca", "Praca", "Praca"]);
    let path = bench.file("Takeout.mbox", file);
    bench.take(&path);
    let asked = bench
        .dialog(|dialog| matches!(dialog, ImportDialog::Labels { .. }))
        .await;
    let ImportDialog::Labels { rows, are_all, .. } = asked else {
        panic!("{asked:?}");
    };
    assert!(are_all);
    let index = |name: &str| {
        let mut labels = rows.iter();
        labels
            .position(|row| row.label.as_str() == name)
            .unwrap_or_else(|| panic!("{rows:?}"))
    };
    let (bin, work) = (index("Kosz"), index("Praca"));
    assert_eq!((rows[bin].count, rows[work].count), (2, 3));
    let set = |index, means| ImportCommand::SetLabel { index, means };
    bench.send(set(bin, Means::Deleted));
    bench.send(set(work, Means::Folder));
    bench.send(set(99, Means::Junk));
    bench.send(ImportCommand::Continue);
    bench
        .dialog(|dialog| matches!(dialog, ImportDialog::Looking { is_again: true, .. }))
        .await;
    let what = bench.what().await;
    let ImportDialog::What {
        messages,
        chosen,
        has_labels,
        ..
    } = what
    else {
        panic!("{what:?}");
    };
    // Deleted mail is off.
    assert_eq!((messages, chosen, has_labels), (5, 3, true));
    // Back at the labels nothing is asked anew, and with the same answers nothing is read again.
    bench.send(ImportCommand::Back);
    let again = bench
        .dialog(|dialog| matches!(dialog, ImportDialog::Labels { .. }))
        .await;
    assert!(
        matches!(&again, ImportDialog::Labels { rows, .. } if rows[bin].means == Means::Deleted)
    );
    bench.send(ImportCommand::Continue);
    let next = bench.dialog(|_| true).await;
    assert!(matches!(next, ImportDialog::What { .. }), "{next:?}");
    // The look before left nothing behind.
    assert_eq!(bench.store.imports().await.unwrap().len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_password_is_asked_for_and_kept_in_memory_alone() {
    let shelf = Shelf {
        password: Some("river"),
        ..Shelf::default()
    };
    let mut bench = Bench::with(shelf, |_| Some(100 * GIB)).await;
    let path = bench.file("old.pst.mbox", mails(2));
    bench.take(&path);
    let asks = |wrong| move |dialog: &ImportDialog| matches!(dialog, ImportDialog::Password { was_wrong, is_checking: false, .. } if *was_wrong == wrong);
    bench.dialog(asks(false)).await;
    bench.send(ImportCommand::Unlock(typed("lake")));
    bench.dialog(asks(true)).await;
    bench.send(ImportCommand::Unlock(typed("river")));
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let target = bench.target(|target| target.account.is_some()).await;
    assert!(target.is_outlook);
    bench.start();
    bench.closed().await;
    let own = bench.store.imports().await.unwrap().remove(0);
    let record = bench.store.import_record(own.id).await.unwrap().unwrap();
    assert!(!record.as_str().contains("river"));

    // After a restart it is asked for again.
    bench.restart().await;
    let wait = |reason: ImportReason| ImportWait {
        reason: reason.code().to_owned(),
        retry_at: None,
    };
    let now = Timestamp::now();
    let waits = wait(ImportReason::Password);
    let set = bench
        .store
        .set_import_state(own.id, ImportState::Waiting, Some(waits), now);
    assert!(set.await.unwrap());
    bench.send(ImportCommand::Query);
    bench
        .rows(|rows| rows.len() == 1 && rows[0].reason == Some(ImportReason::Password))
        .await;
    // The files in another place do not answer that.
    let paths = vec![path.clone()];
    let import = own.id;
    bench.send(ImportCommand::ChooseAgain { import, paths });
    bench.send(ImportCommand::AskPassword(own.id));
    bench.dialog(asks(false)).await;
    bench.send(ImportCommand::Unlock(typed("lake")));
    bench.dialog(asks(true)).await;
    bench.send(ImportCommand::Unlock(typed("river")));
    bench.closed().await;
    bench
        .rows(|rows| {
            rows[0].state == ImportState::Queued && rows[0].reason == Some(ImportReason::Offline)
        })
        .await;
    // Now it is known.
    let paths = vec![path.clone()];
    bench.send(ImportCommand::Pause(import));
    bench
        .rows(|rows| rows[0].state == ImportState::Paused)
        .await;
    bench.send(ImportCommand::ChooseAgain { import, paths });
    bench
        .rows(|rows| rows[0].state == ImportState::Queued)
        .await;
    // The file is gone meanwhile.
    std::fs::remove_file(&path).unwrap();
    bench.send(ImportCommand::AskPassword(own.id));
    bench.dialog(asks(false)).await;
    bench.send(ImportCommand::Unlock(typed("river")));
    bench
        .rows(|rows| rows[0].reason == Some(ImportReason::FileMissing))
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn what_cannot_be_opened_says_why() {
    let mut bench = Bench::new().await;
    for (name, bytes, why) in [
        ("a.zip", &b"PK\x03\x04\x14\0\0\0"[..], ImportRefusal::Packed),
        ("a.pdf", b"%PDF-1.7\n", ImportRefusal::Unknown),
        ("empty.mbox", b"", ImportRefusal::Empty),
    ] {
        let path = bench.file(name, bytes);
        bench.take(&path);
        assert_eq!(bench.refused().await, why, "{name}");
        // Nothing goes on from there.
        bench.send(ImportCommand::Continue);
        bench.send(ImportCommand::Back);
        bench.start();
    }
    bench.take(&PathBuf::from("/nowhere/at-all.mbox"));
    assert_eq!(bench.refused().await, ImportRefusal::Missing);
    bench.send(ImportCommand::Dismiss);
    bench.closed().await;
    // What went wrong in our own code is told too.
    bench.shelf.breaks.store(true, Ordering::Relaxed);
    let path = bench.file("b.mbox", mails(1));
    bench.take(&path);
    assert_eq!(bench.refused().await, ImportRefusal::Unreadable);
    assert_eq!(bench.store.imports().await.unwrap(), []);
    bench.stop().await;
}

#[test]
fn every_error_of_the_files_has_its_words() {
    let read = || OpenError::Read(std::io::ErrorKind::PermissionDenied.into());
    for (error, why, reason) in [
        (
            OpenError::Unknown,
            ImportRefusal::Unknown,
            ImportReason::FileChanged,
        ),
        (
            OpenError::WorkingCopy,
            ImportRefusal::WorkingCopy,
            ImportReason::FileUnreadable,
        ),
        (
            OpenError::Protected,
            ImportRefusal::Protected,
            ImportReason::FileUnreadable,
        ),
        (
            OpenError::OnlyAlone,
            ImportRefusal::OnlyAlone,
            ImportReason::FileUnreadable,
        ),
        (
            OpenError::InUse,
            ImportRefusal::InUse,
            ImportReason::FileInUse,
        ),
        (
            OpenError::Changed,
            ImportRefusal::Changed,
            ImportReason::FileChanged,
        ),
        (
            OpenError::Damaged,
            ImportRefusal::Damaged,
            ImportReason::FileUnreadable,
        ),
        (
            OpenError::PasswordNeeded,
            ImportRefusal::Unreadable,
            ImportReason::Password,
        ),
        (
            read(),
            ImportRefusal::Unreadable,
            ImportReason::FileUnreadable,
        ),
    ] {
        assert_eq!(look::reason(&error), reason, "{error:?}");
        assert_eq!(look::Failure::Files(error).told().unwrap().0, why);
    }
    let (_, details) = look::Failure::Files(read()).told().unwrap();
    assert_eq!(details.as_deref(), Some("permission denied"));
    assert_eq!(look::Failure::GivenUp.told(), None);
    let store = my_mail_store::StoreError::Interrupted;
    assert_eq!(
        look::Failure::Store(store).told().unwrap().0,
        ImportRefusal::Data
    );
}

#[tokio::test]
async fn accounts_say_what_they_take() {
    let mut bench = Bench::with(Shelf::default(), |_| Some(FREE.load(Ordering::Relaxed))).await;
    bench.can(0, Can::Blocked("policy".to_owned()));
    let small = Facts {
        room: Some(10),
        a_day: Some(100),
        ..FACTS
    };
    bench.can(1, Can::Yes(small));
    let path = bench.file("a.mbox", mails(3));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let target = bench.target(|target| target.account.is_some()).await;
    // The first that can.
    assert_eq!(target.account, Some(bench.accounts[1]));
    assert_eq!(
        target.accounts[0].takes,
        TakesImports::Blocked("policy".to_owned())
    );
    assert_eq!(
        target.trouble,
        Some(ImportTrouble::AccountFull { free: 10 })
    );
    assert!(target.days.is_some_and(|days| days >= 2), "{target:?}");
    let takes_out = |target: &ImportWhere| match target.accounts[1].takes {
        TakesImports::Yes { can_take_out, .. } => can_take_out,
        _ => panic!("{target:?}"),
    };
    assert!(takes_out(&target));
    // This computer and the account are asked anew each time the step opens. This one never names what it takes.
    let silent = Facts {
        can_take_out: false,
        ..FACTS
    };
    bench.can(1, Can::Yes(silent));
    bench.send(ImportCommand::Dismiss);
    bench.closed().await;
    FREE.store(GIB, Ordering::Relaxed);
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let target = bench.target(|target| target.account.is_some()).await;
    assert!(
        matches!(target.trouble, Some(ImportTrouble::DiskFull { needed, free: GIB }) if needed > 2 * GIB),
        "{target:?}"
    );
    assert_eq!(target.days, None);
    assert!(!takes_out(&target));
    bench.start();
    // The one that does not take it can be looked at, but not begun with.
    bench.send(ImportCommand::Account(bench.accounts[0]));
    bench.start();
    let blocked = bench.accounts[0];
    bench
        .target(|target| target.account == Some(blocked) && !target.is_starting)
        .await;
    let state = bench.store.imports().await.unwrap()[0].state;
    assert_eq!(state, ImportState::New);
    bench.stop().await;
}

#[tokio::test]
async fn a_permission_is_asked_for_first() {
    let mut bench = Bench::new().await;
    bench.can(0, Can::Permission(FACTS));
    let path = bench.file("a.mbox", mails(1));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;
    let account = bench.accounts[0];
    let asking = |dialog: &ImportDialog| matches!(dialog, ImportDialog::Asking { account: own } if *own == account);
    // The browser is open; the user thinks better of it.
    bench.start();
    bench.dialog(asking).await;
    bench.send(ImportCommand::Back);
    bench.target(|_| true).await;
    // The user says no in the browser.
    *bench.takers.after.lock().unwrap() = Some(Can::Permission(FACTS));
    bench.start();
    bench.dialog(asking).await;
    bench.target(|target| !target.is_starting).await;
    // The organisation says no.
    *bench.takers.after.lock().unwrap() = Some(Can::Blocked("IMAP is off".to_owned()));
    bench.start();
    let refused = bench
        .dialog(|dialog| matches!(dialog, ImportDialog::NotAllowed { .. }))
        .await;
    assert!(
        matches!(&refused, ImportDialog::NotAllowed { details, .. } if details == "IMAP is off")
    );
    assert_eq!(
        bench.store.imports().await.unwrap()[0].state,
        ImportState::New
    );
    // "Try again", and now it works.
    *bench.takers.after.lock().unwrap() = Some(Can::Yes(FACTS));
    bench.start();
    bench.dialog(asking).await;
    bench.closed().await;
    assert_eq!(
        bench.store.imports().await.unwrap()[0].state,
        ImportState::Queued
    );
    bench.stop().await;
}

#[tokio::test]
async fn files_dropped_on_a_folder_go_into_it() {
    let mut bench = Bench::new().await;
    let [_, other] = bench.accounts;
    let travel = add_folder(&bench.store, other, "Travel", FolderRole::Regular).await;
    let path = bench.file("a.mbox", mails(1));
    let into = |into| ImportCommand::Take {
        paths: vec![path.clone()],
        into: Some(into),
    };
    // One that is gone is as none.
    bench.send(into(FolderId::from_raw(9999).unwrap()));
    bench.what().await;
    bench.send(into(travel));
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let target = bench.target(|target| target.accounts.len() == 2).await;
    assert_eq!(target.account, Some(other));
    assert_eq!(target.place, ImportPlace::Folder(travel));
    assert_eq!(target.folder, "Travel");
    // Another account has other folders; and back.
    bench.send(ImportCommand::Account(bench.accounts[0]));
    bench
        .target(|target| target.place == ImportPlace::New)
        .await;
    bench.send(ImportCommand::Place(ImportPlace::Folder(travel)));
    let takes = |target: &ImportWhere| {
        let mut accounts = target.accounts.iter();
        accounts.all(|own| matches!(own.takes, TakesImports::Yes { .. }))
    };
    bench
        .target(|target| target.account == Some(other) && takes(target))
        .await;
    bench.start();
    bench.closed().await;
    let own = bench.store.imports().await.unwrap().remove(0);
    assert_eq!(own.target_folder.as_deref(), Some("Travel"));
    assert_eq!(own.new_name, None);
    bench.send(ImportCommand::Query);
    let rows = bench.rows(|rows| !rows.is_empty()).await;
    assert_eq!(rows[0].folder.as_deref(), Some("Travel"));
    bench.stop().await;
}

#[tokio::test]
async fn a_name_that_is_taken_gets_a_number() {
    let mut bench = Bench::new().await;
    let account = bench.accounts[0];
    named_folder(
        &bench.store,
        account,
        "f1",
        "Imported from old",
        FolderRole::Regular,
    )
    .await;
    bench.queued("old.mbox", &mails(1)).await;
    // The folder of the first is not made yet, and its name is taken all the same.
    bench.queued("OLD.mbox", &mails(1)).await;
    let imports = bench.store.imports().await.unwrap();
    let names: Vec<_> = imports
        .iter()
        .map(|own| own.new_name.as_ref().unwrap().as_str())
        .collect();
    assert_eq!(names, ["Imported from old 2", "Imported from OLD 3"]);
    bench.stop().await;
}

#[tokio::test]
async fn the_rows_follow_what_the_user_does() {
    let mut bench = Bench::new().await;
    let first = bench.queued("a.mbox", &mails(2)).await;
    let second = bench.queued("b.mbox", &mails(1)).await;
    bench.send(ImportCommand::Query);
    let rows = bench.rows(|rows| rows.len() == 2).await;
    // The newest first, and it comes after the other.
    assert_eq!((rows[0].import, rows[1].import), (second, first));
    assert_eq!(rows[0].after.as_ref().unwrap().as_str(), "a.mbox");
    assert_eq!(rows[1].after, None);
    assert_eq!((rows[1].messages, rows[1].result.there), (2, 0));
    bench.send(ImportCommand::Pause(first));
    // One that is paused holds nobody up.
    let rows = bench
        .rows(|rows| rows[1].state == ImportState::Paused)
        .await;
    assert_eq!(rows[0].after, None);
    bench.send(ImportCommand::GoOn(first));
    bench
        .rows(|rows| rows[1].state == ImportState::Queued)
        .await;
    // Its result cannot be taken out before it has ended.
    bench.send(ImportCommand::Stop(first));
    let rows = bench
        .rows(|rows| rows[1].state == ImportState::Stopped)
        .await;
    assert!(rows[1].can_remove && rows[1].ended.is_some());
    assert!(!rows[0].can_remove);
    bench.send(ImportCommand::ShowResult(first));
    let shown = bench
        .dialog(|dialog| matches!(dialog, ImportDialog::Result(_)))
        .await;
    assert!(matches!(shown, ImportDialog::Result(row) if row.import == first));
    bench.send(ImportCommand::Dismiss);
    bench.closed().await;
    bench.send(ImportCommand::Remove(second));
    bench.send(ImportCommand::Remove(first));
    let rows = bench
        .rows(|rows| rows[1].state == ImportState::Removing)
        .await;
    assert_eq!(rows[0].state, ImportState::Queued);
    // A closed page is told nothing, and one that opens everything.
    bench.send(ImportCommand::Close);
    bench.send(ImportCommand::Pause(second));
    bench.send(ImportCommand::Query);
    bench
        .rows(|rows| rows[0].state == ImportState::Paused)
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn an_import_goes_and_comes_back_with_its_account() {
    let mut bench = Bench::new().await;
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.send(ImportCommand::Query);
    bench.rows(|rows| rows.len() == 1).await;
    // One that is being chosen, for the same account.
    let path = bench.file("b.mbox", mails(1));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;

    let [account, other] = bench.accounts;
    let with = |accounts: &[AccountId]| -> Mailboxes<Tokens> {
        let accounts = accounts.iter();
        accounts.map(|own| (*own, Tokens::default())).collect()
    };
    bench
        .store
        .set_removal_pending(account, true)
        .await
        .unwrap();
    bench.mailboxes.send_replace(with(&[other]));
    let mut has_moved = false;
    let mut is_hidden = false;
    while !(has_moved && is_hidden) {
        match bench.event().await {
            ImportEvent::Rows(rows) => is_hidden = rows.is_empty(),
            ImportEvent::Dialog(Some(dialog)) => {
                has_moved = matches!(*dialog, ImportDialog::Where(target)
                    if target.account == Some(other) && target.accounts.len() == 1);
            }
            other => panic!("{other:?}"),
        }
    }
    // Nothing is done to it meanwhile.
    bench.send(ImportCommand::Pause(import));
    bench.send(ImportCommand::Query);
    bench.rows(<[_]>::is_empty).await;
    // Undo.
    bench
        .store
        .set_removal_pending(account, false)
        .await
        .unwrap();
    bench.mailboxes.send_replace(with(&[account, other]));
    let rows = bench.rows(|rows| rows.len() == 1).await;
    assert_eq!(rows[0].state, ImportState::Queued);
    assert_eq!(rows[0].import, import);
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_goes_while_it_begins_is_not_written_to() {
    let mut bench = Bench::new().await;
    let path = bench.file("a.mbox", mails(1));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;
    // The store knows it before the hub does.
    let account = bench.accounts[0];
    bench
        .store
        .set_removal_pending(account, true)
        .await
        .unwrap();
    bench.start();
    bench.target(|target| target.is_starting).await;
    bench.target(|target| !target.is_starting).await;
    let imports = bench.store.imports().await.unwrap();
    assert_eq!(imports[0].state, ImportState::New);
    bench.stop().await;
}

#[tokio::test]
async fn an_import_that_begins_goes_on_without_its_dialog() {
    let mut bench = Bench::new().await;
    let path = bench.file("a.mbox", mails(1));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;
    bench.start();
    bench.send(ImportCommand::Dismiss);
    bench.send(ImportCommand::Query);
    let rows = bench.rows(|rows| !rows.is_empty()).await;
    assert_eq!(rows[0].state, ImportState::Queued);
    bench.stop().await;
}

#[tokio::test]
async fn a_look_that_is_given_up_leaves_nothing() {
    let mut bench = Bench::new().await;
    let path = bench.file("a.mbox", mails(5000));
    bench.take(&path);
    bench.dialog(|_| true).await;
    bench.send(ImportCommand::Dismiss);
    bench.closed().await;
    // Another one takes the place of the first.
    bench.take(&path);
    bench.take(&path);
    bench.what().await;
    let mut left = bench.store.imports().await.unwrap();
    while left.len() > 1 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        left = bench.store.imports().await.unwrap();
    }
    // my-mail ends with the dialog open: the next one begins without it.
    let begun = bench.queued("b.mbox", &mails(1)).await;
    bench.take(&path);
    bench.what().await;
    bench.restart().await;
    bench.send(ImportCommand::Query);
    let rows = bench.rows(|rows| !rows.is_empty()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].import, begun);
    assert_eq!(bench.store.imports().await.unwrap().len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn files_that_moved_are_chosen_again() {
    let mut bench = Bench::new().await;
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.send(ImportCommand::Query);
    bench.rows(|rows| rows.len() == 1).await;
    let moved = bench.file("elsewhere/b.mbox", mails(2));
    let other = bench.file("c.mbox", mails(3));
    let again = |path: &Path| ImportCommand::ChooseAgain {
        import,
        paths: vec![path.to_path_buf()],
    };
    bench.send(again(&other));
    bench
        .rows(|rows| rows[0].reason == Some(ImportReason::FileChanged))
        .await;
    bench.send(again(Path::new("/nowhere/at-all")));
    bench
        .rows(|rows| rows[0].reason == Some(ImportReason::FileMissing))
        .await;
    bench.send(again(&moved));
    bench
        .rows(|rows| rows[0].state == ImportState::Queued)
        .await;
    let record = bench.store.import_record(import).await.unwrap().unwrap();
    let record: Record = serde_json::from_str(record.as_str()).unwrap();
    assert_eq!(record.places(), std::slice::from_ref(&moved));
    // The time of the copy is noted, so what is written into it later is noticed.
    assert_eq!(record.clone().with_times(), record);
    let file = std::fs::File::options().write(true).open(&moved).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_ne!(record.clone().with_times(), record);
    bench.stop().await;
}

#[tokio::test]
async fn what_is_missing_is_listed_and_can_be_saved() {
    let mut bench = Bench::new().await;
    bench.file("Mail/Inbox", mails(2));
    bench.file("Mail/Inbox.msf", "// <!-- <mdb:mork:z v=\"1.4\"/> -->");
    bench.file("Mail/plan\u{202e}.pdf", "%PDF-1.7");
    let folder = bench.files.path().join("Mail");
    bench.take(&folder);
    let what = bench.what().await;
    let ImportDialog::What { left_out, .. } = what else {
        panic!("{what:?}");
    };
    // What is only noticed is not in the way.
    let files = ImportLeftOut {
        kind: ImportLossKind::Files,
        count: Some(1),
    };
    assert_eq!(left_out, [files]);
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;
    bench.start();
    bench.closed().await;
    let import = bench.store.imports().await.unwrap()[0].id;
    bench.send(ImportCommand::Query);
    let rows = bench.rows(|rows| rows.len() == 1).await;
    assert_eq!(rows[0].losses, 1);

    bench.send(ImportCommand::Losses { import, after: 0 });
    let ImportEvent::Losses { rows, is_all, .. } = bench.event().await else {
        panic!("no losses");
    };
    assert!(is_all);
    assert_eq!(rows.iter().filter(|row| row.is_loss).count(), 1);
    assert_eq!(rows.iter().filter(|row| !row.is_loss).count(), 1);

    let to = bench.files.path().join("list.txt");
    std::fs::write(&to, "old").unwrap();
    let save = |to: &Path| ImportCommand::SaveLosses {
        import,
        to: to.to_path_buf(),
    };
    bench.send(save(&to));
    let saved = ImportEvent::ListSaved {
        import,
        result: Ok(()),
    };
    assert_eq!(bench.event().await, saved);
    let list = std::fs::read_to_string(&to).unwrap();
    let (missing, noticed) = list.split_once("Not missing, only noticed").unwrap();
    assert!(missing.starts_with("What is missing from Mail, "), "{list}");
    assert!(
        missing.contains("plan.pdf · this file isn't mail\n"),
        "{list}"
    );
    assert!(
        noticed.contains("Inbox.msf · 1 list a mail program makes for itself\n"),
        "{list}"
    );
    // Nothing is left when it cannot be written.
    bench.send(save(&bench.files.path().join("none/list.txt")));
    let failed = ImportEvent::ListSaved {
        import,
        result: Err(FileProblem::NoFolder),
    };
    assert_eq!(bench.event().await, failed);
    let taken = bench.files.path().join("Mail");
    bench.send(save(&taken));
    assert!(matches!(
        bench.event().await,
        ImportEvent::ListSaved { result: Err(_), .. }
    ));
    let mut left = std::fs::read_dir(bench.files.path()).unwrap();
    assert!(!left.any(|file| {
        file.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")
    }));
    bench.stop().await;
}

#[tokio::test]
async fn without_mail_the_page_is_empty() {
    let (tx, rx) = mpsc::unbounded_channel();
    let (sink, mut events) = (EventSink::new(tx), Events::new(rx));
    answer_without_mail(&ImportCommand::Query, &sink);
    answer_without_mail(&ImportCommand::Dismiss, &sink);
    assert_eq!(
        events.recv().await,
        Some(Event::Import(ImportEvent::Rows(Vec::new())))
    );
    assert_eq!(events.try_recv(), None);
}

#[test]
fn debug_tells_nothing_private() {
    let command = ImportCommand::Take {
        paths: vec!["/home/alex/secret.pst".into()],
        into: None,
    };
    let unlock = ImportCommand::Unlock(typed("secret"));
    let name = ImportCommand::Name("secret".to_owned());
    for command in [command, unlock, name] {
        assert!(!format!("{command:?}").contains("secret"));
    }
}

/// The first question found no connection. It is put again when there is one, when the user chooses the account, and when the step is
/// opened again; one that answered is left alone.
#[tokio::test]
async fn an_account_that_could_not_be_asked_is_asked_again() {
    let offline = || Can::NotNow(ImportNotNow::Offline);
    let mut bench = Bench::new().await;
    let [first, second] = bench.accounts;
    bench.can(0, offline());
    bench.can(1, offline());
    let is = |target: &ImportWhere, place: usize, wanted: &TakesImports| {
        target.accounts[place].takes == *wanted
    };
    let not_now = TakesImports::NotNow(ImportNotNow::Offline);
    let is_yes = |target: &ImportWhere, place: usize| {
        matches!(target.accounts[place].takes, TakesImports::Yes { .. })
    };
    let path = bench.file("old.mbox", mails(2));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let target = bench
        .target(|own| is(own, 0, &not_now) && is(own, 1, &not_now))
        .await;
    assert_eq!(target.account, None);

    bench.can(0, Can::Yes(FACTS));
    bench.network.send_replace(Connectivity::Online);
    let target = bench
        .target(|own| own.account.is_some() && is(own, 1, &not_now))
        .await;
    assert_eq!(target.account, Some(first));
    assert!(is_yes(&target, 0));

    // It is chosen, and once more when it still can't say.
    bench.send(ImportCommand::Account(second));
    bench
        .target(|own| own.account == Some(second) && is(own, 1, &not_now))
        .await;
    bench.send(ImportCommand::Account(second));
    bench.target(|own| is(own, 1, &TakesImports::Asking)).await;
    bench.target(|own| is(own, 1, &not_now)).await;
    bench.can(1, Can::Yes(FACTS));
    bench.send(ImportCommand::Back);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|own| is_yes(own, 1)).await;

    bench.send(ImportCommand::Account(first));
    bench.target(|own| own.account == Some(first)).await;
    let asked = bench.takers.asked.lock().unwrap().clone();
    assert_eq!((asked[&first], asked[&second]), (2, 5));
    bench.stop().await;
}

/// An answer that was on its way when the connection came back can be late: that nobody could be asked is not true any more then.
#[tokio::test]
async fn a_late_answer_takes_nothing_back() {
    let mut bench = Bench::new().await;
    let [first, _] = bench.accounts;
    bench.can(0, Can::NotNow(ImportNotNow::Offline));
    let late = Arc::new(tokio::sync::Notify::new());
    *bench.takers.late.lock().unwrap() = Some(Arc::clone(&late));
    let path = bench.file("old.mbox", mails(2));
    bench.take(&path);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let asked = async {
        while bench.takers.asked.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, asked).await.unwrap();
    *bench.takers.late.lock().unwrap() = None;
    bench.can(0, Can::Yes(FACTS));
    bench.network.send_replace(Connectivity::Online);
    bench.target(|own| own.account == Some(first)).await;
    late.notify_waiters();
    // Something that is told after it.
    let second = bench.accounts[1];
    bench.send(ImportCommand::Account(second));
    bench.target(|own| own.account == Some(second)).await;
    for name in ["One", "Two"] {
        bench.send(ImportCommand::Name(name.to_owned()));
        let target = bench.target(|own| own.folder == name).await;
        let takes = &target.accounts[0].takes;
        assert!(matches!(takes, TakesImports::Yes { .. }), "{takes:?}");
    }
    bench.stop().await;
}
