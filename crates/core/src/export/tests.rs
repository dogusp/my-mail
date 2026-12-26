//! The hub and its runs over a real store and real files, with a server that fails at will.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_mime::MboxReader;
use my_mail_model::{
    AccountId, Day, DeltaCursor, FolderId, FolderName, FolderRole, RemoteFolder, ServerId, Subject,
    Timestamp,
};
use my_mail_provider::ErrorKind;
use my_mail_store::{
    ExportId, ExportKind, ExportState, FolderChange, FolderPage, MessageChange, MessagePage,
};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::source::{Source, Unfetched};
use super::*;
use crate::accounts::tokens::Mailboxes;
use crate::import::ImportTick;
use crate::reading::FileProblem;
use crate::reading::tests::{Tokens, add_account, remote};
use crate::{Event, Events};

mod shelves;

const PATIENCE: Duration = Duration::from_secs(60);
const GIB: u64 = 1024 * 1024 * 1024;

/// 3 March 2014, 10:12 in UTC, and so many days later.
fn day(days: i64) -> i64 {
    1_393_841_520_000 + days * 24 * 60 * 60 * 1000
}

/// What the server does with the next request for a message.
#[derive(Debug, Clone, Copy)]
enum Plan {
    Fail(ErrorKind),
    /// It gives a half and then fails.
    Half(ErrorKind),
    TooLarge,
    Full,
    /// It never answers.
    Silent,
}

#[derive(Default)]
struct Served {
    messages: HashMap<String, Vec<u8>>,
    plans: HashMap<String, VecDeque<Plan>>,
    always: Option<ErrorKind>,
    asked: Vec<String>,
    /// After so many answers it answers no more.
    ends_after: Option<usize>,
}

#[derive(Clone, Default)]
struct Server {
    served: Arc<Mutex<Served>>,
    silent: Arc<Notify>,
}

impl Sources for Server {
    type Source = Self;

    fn source(&self, _: AccountId) -> Result<Self, Unfetched> {
        Ok(self.clone())
    }
}

impl Source for Server {
    async fn fetch(
        &self,
        message: &ServerId,
        to: &mut tokio::fs::File,
        _: u64,
    ) -> Result<(), Unfetched> {
        let (plan, text, is_over) = {
            let mut served = self.served.lock().unwrap();
            let is_over = served
                .ends_after
                .is_some_and(|most| served.asked.len() >= most);
            served.asked.push(message.to_string());
            let plan = served
                .plans
                .get_mut(message.as_str())
                .and_then(VecDeque::pop_front);
            let plan = plan.or(served.always.map(Plan::Fail));
            (
                plan,
                served.messages.get(message.as_str()).cloned(),
                is_over,
            )
        };
        if is_over {
            self.silent.notify_one();
            std::future::pending::<()>().await;
        }
        let text = text.ok_or(ErrorKind::NotFound)?;
        match plan {
            None => {
                to.write_all(&text).await.map_err(Unfetched::Write)?;
                Ok(())
            }
            Some(Plan::Fail(kind)) => Err(kind.into()),
            Some(Plan::Half(kind)) => {
                to.write_all(&text[..text.len() / 2])
                    .await
                    .map_err(Unfetched::Write)?;
                to.flush().await.map_err(Unfetched::Write)?;
                Err(kind.into())
            }
            Some(Plan::TooLarge) => Err(Unfetched::TooLarge),
            Some(Plan::Silent) => {
                self.silent.notify_one();
                std::future::pending().await
            }
            Some(Plan::Full) => Err(Unfetched::Write(std::io::ErrorKind::StorageFull.into())),
        }
    }
}

struct Bench {
    store: Store,
    accounts: [AccountId; 2],
    server: Server,
    shelves: shelves::Shelves,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    free_space: FreeSpace,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    place: tempfile::TempDir,
    data: tempfile::TempDir,
}

fn start(
    store: &Store,
    server: &Server,
    shelves: &shelves::Shelves,
    mailboxes: &watch::Sender<Mailboxes<Tokens>>,
    network: &watch::Sender<Connectivity>,
    free_space: FreeSpace,
    documents: &Path,
) -> (mpsc::UnboundedSender<Input>, Events, JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = open(Parts {
        store: store.clone(),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        sources: server.clone(),
        things: Arc::new(shelves.clone()),
        // Nobody is on it: nothing opens on the screen of whoever runs this.
        bus: crate::accounts::Bus::Address("unix:path=/nonexistent".to_owned()),
        documents: Some(documents.to_path_buf()),
        zone: || TimeZone::UTC,
        free_space,
        clock: Clock::faster(1000),
        events: EventSink::new(tx),
    });
    (opened.inputs, Events::new(rx), tokio::spawn(opened.run))
}

impl Bench {
    async fn new() -> Self {
        Self::with(|_| Some(100 * GIB)).await
    }

    async fn with(free_space: FreeSpace) -> Self {
        let data = tempfile::tempdir().unwrap();
        let place = tempfile::tempdir().unwrap();
        let store = Store::open(data.path().join("data")).await.unwrap();
        let accounts = [add_account(&store, 1).await, add_account(&store, 2).await];
        let server = Server::default();
        let shelves = shelves::Shelves::default();
        let mailboxes =
            watch::Sender::new(accounts.map(|account| (account, Tokens::default())).into());
        let network = watch::Sender::new(Connectivity::Online);
        let (inputs, events, hub) = start(
            &store,
            &server,
            &shelves,
            &mailboxes,
            &network,
            free_space,
            place.path(),
        );
        let bench = Self {
            store,
            accounts,
            server,
            shelves,
            mailboxes,
            network,
            free_space,
            inputs,
            events,
            hub,
            place,
            data,
        };
        bench.send(ExportCommand::Query);
        bench
    }

    fn send(&self, command: ExportCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    /// Folders of the first account: a name, the folder it is in, and what it is.
    async fn folders(&self, folders: &[(&str, Option<&str>, FolderRole)]) -> Vec<FolderId> {
        // An id has no spaces.
        let id = |name: &str| name.replace(' ', "-").parse().unwrap();
        let changes = folders.iter().map(|(name, parent, role)| {
            FolderChange::Upsert(RemoteFolder {
                server_id: id(name),
                parent: parent.map(id),
                name: FolderName::new(name),
                role: *role,
                unread: 0,
                total: 0,
                hidden: false,
            })
        });
        let page = FolderPage {
            changes: changes.collect(),
            cursor: DeltaCursor::Done("folders".parse().unwrap()),
        };
        let applied = self.store.apply_folder_page(self.accounts[0], page).await;
        applied.unwrap().added
    }

    /// Messages that are in `folder`, here and at the server: an id, a day, and a subject.
    async fn mails(&self, folder: FolderId, mails: &[(&str, i64, &str)]) {
        self.list(folder, mails, true).await;
    }

    async fn list(&self, folder: FolderId, mails: &[(&str, i64, &str)], is_all: bool) {
        let mut changes = Vec::new();
        for (id, days, subject) in mails {
            let text = format!(
                "Subject: {subject}\r\nMessage-ID: <{id}@example.com>\r\n\r\nFrom {id}\r\n"
            );
            let mut message = remote(id, day(*days));
            message.subject = Subject::new(subject);
            message.size = Some(text.len() as u64);
            let mut served = self.server.served.lock().unwrap();
            served.messages.insert((*id).to_owned(), text.into_bytes());
            changes.push(MessageChange::Upsert(message));
        }
        let cursor = "messages".parse().unwrap();
        let page = MessagePage {
            changes,
            cursor: if is_all {
                DeltaCursor::Done(cursor)
            } else {
                DeltaCursor::Next(cursor)
            },
        };
        self.store.apply_message_page(folder, page).await.unwrap();
    }

    /// An inbox with so many messages, and a folder in another with one.
    async fn usual(&self, count: usize) -> Vec<FolderId> {
        let folders = self
            .folders(&[
                ("Inbox", None, FolderRole::Inbox),
                ("Projects", None, FolderRole::Regular),
                ("Hall", Some("Projects"), FolderRole::Regular),
                ("Deleted", None, FolderRole::DeletedItems),
            ])
            .await;
        let mails: Vec<_> = (0..count).map(|at| (format!("i{at}"), at)).collect();
        let mails: Vec<_> = mails
            .iter()
            .map(|(id, at)| (id.as_str(), i64::try_from(*at).unwrap(), id.as_str()))
            .collect();
        self.mails(folders[0], &mails).await;
        self.mails(folders[1], &[]).await;
        self.mails(folders[2], &[("h", 1, "Hall")]).await;
        self.mails(folders[3], &[("d", 1, "Gone")]).await;
        folders
    }

    async fn event(&mut self) -> ExportEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        match event.expect("an event in time").unwrap() {
            Event::Export(event) => event,
            other => panic!("{other:?}"),
        }
    }

    async fn what(&mut self, is: impl Fn(&ExportWhat) -> bool) -> ExportWhat {
        loop {
            if let ExportEvent::Dialog(Some(dialog)) = self.event().await
                && let ExportDialog::What(what) = *dialog
                && is(&what)
            {
                return what;
            }
        }
    }

    async fn as_what(&mut self, is: impl Fn(&ExportAs) -> bool) -> ExportAs {
        loop {
            if let ExportEvent::Dialog(Some(dialog)) = self.event().await
                && let ExportDialog::As(own) = *dialog
                && is(&own)
            {
                return own;
            }
        }
    }

    async fn closed(&mut self) {
        while self.event().await != ExportEvent::Dialog(None) {}
    }

    async fn row(&mut self, is: impl Fn(&ExportRow) -> bool) -> ExportRow {
        loop {
            if let ExportEvent::Rows(rows) = self.event().await
                && let Some(row) = rows.into_iter().find(|row| is(row))
            {
                return row;
            }
        }
    }

    async fn ended(&mut self) -> ExportRow {
        self.row(|row| matches!(row.state, ExportState::Done | ExportState::Stopped))
            .await
    }

    async fn waits(&mut self, reason: ExportReason) -> ExportRow {
        self.row(|row| row.state == ExportState::Waiting && row.reason == Some(reason))
            .await
    }

    /// Everything usual is chosen, and saved as this.
    async fn save(&mut self, kind: ExportKind) {
        self.send(ExportCommand::Open);
        self.what(|what| what.sum.is_some_and(|sum| sum.messages > 0))
            .await;
        self.send(ExportCommand::Continue);
        self.as_what(|own| own.trouble.is_none()).await;
        self.send(ExportCommand::Kind(kind));
        self.send(ExportCommand::Start);
        self.closed().await;
    }

    fn plan(&self, id: &str, plans: &[Plan]) {
        let mut served = self.server.served.lock().unwrap();
        served
            .plans
            .insert(id.to_owned(), plans.iter().copied().collect());
    }

    fn always(&self, kind: Option<ErrorKind>) {
        self.server.served.lock().unwrap().always = kind;
    }

    fn asked(&self, id: &str) -> usize {
        let served = self.server.served.lock().unwrap();
        served.asked.iter().filter(|own| *own == id).count()
    }

    async fn shut(&mut self) {
        let (reply, stopped) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        stopped.await.unwrap();
    }

    /// The end of the program: nothing of it writes any more.
    async fn kill(&mut self) {
        self.hub.abort();
        let _ = (&mut self.hub).await;
        disk::under_way::is_over().await;
    }

    fn start_again(&mut self) {
        let (inputs, events, hub) = start(
            &self.store,
            &self.server,
            &self.shelves,
            &self.mailboxes,
            &self.network,
            self.free_space,
            self.place.path(),
        );
        (self.inputs, self.events, self.hub) = (inputs, events, hub);
        self.send(ExportCommand::Query);
    }

    /// The folder of the export, and all files below it with the subjects of the messages in them.
    fn files(&self) -> BTreeMap<String, Vec<String>> {
        fn walk(root: &Path, folder: &Path, found: &mut BTreeMap<String, Vec<String>>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, found);
                    continue;
                }
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                found.insert(name, subjects(&path));
            }
        }
        let mut found = BTreeMap::new();
        walk(self.place.path(), self.place.path(), &mut found);
        found
    }
}

/// The subjects of the messages in a file. Each has to be whole.
fn subjects(path: &Path) -> Vec<String> {
    let mut texts = Vec::new();
    // A calendar or an address book counts as one: what is in it is looked at elsewhere.
    if path
        .extension()
        .is_some_and(|own| own == "ics" || own == "vcf")
    {
        return vec![path.file_name().unwrap().to_str().unwrap().to_owned()];
    }
    if path.extension().is_some_and(|own| own == "mbox") {
        let file = std::io::BufReader::new(fs::File::open(path).unwrap());
        let mut reader = MboxReader::new(file).unwrap();
        loop {
            let mut text = Vec::new();
            if reader.read_message(&mut text).unwrap().is_none() {
                break;
            }
            texts.push(String::from_utf8(text).unwrap());
        }
    } else {
        texts.push(fs::read_to_string(path).unwrap().replace("\r\n", "\n"));
    }
    let subject = |text: String| {
        let line = text.lines().next().unwrap_or_default().to_owned();
        let id = text
            .lines()
            .nth(1)
            .and_then(|line| line.split(['<', '@']).nth(1));
        let last = id.map(|id| format!("From {id}\n")).unwrap_or_default();
        assert!(
            text.ends_with(&last) && !last.is_empty(),
            "half a message: {text:?}"
        );
        line.trim_start_matches("Subject: ").to_owned()
    };
    texts.into_iter().map(subject).collect()
}

fn listed(files: &BTreeMap<String, Vec<String>>) -> Vec<(&str, Vec<&str>)> {
    files
        .iter()
        .map(|(name, all)| (name.as_str(), all.iter().map(String::as_str).collect()))
        .collect()
}

#[tokio::test]
async fn an_account_becomes_a_file_for_each_folder() {
    let mut bench = Bench::new().await;
    let folders = bench.usual(3).await;
    bench.send(ExportCommand::Open);
    let what = bench.what(|what| what.sum.is_some()).await;
    // Deleted mail is not chosen at first.
    assert_eq!(what.sum.unwrap().messages, 4);
    assert_eq!(what.all, ImportTick::Part);
    let rows: Vec<_> = what
        .folders
        .iter()
        .map(|row| (row.name.as_str(), row.depth, row.messages, row.tick))
        .collect();
    assert_eq!(
        rows,
        [
            ("Inbox", 0, 3, ImportTick::On),
            ("Deleted", 0, 1, ImportTick::Off),
            ("Projects", 0, 0, ImportTick::On),
            ("Hall", 1, 1, ImportTick::On),
        ]
    );
    bench.send(ExportCommand::Want {
        folder: folders[2],
        is_wanted: false,
    });
    let what = bench
        .what(|what| what.sum.is_some_and(|sum| sum.messages == 3))
        .await;
    assert_eq!(what.folders[2].tick, ImportTick::Part);
    bench.send(ExportCommand::WantAll(true));
    let what = bench
        .what(|what| what.sum.is_some_and(|sum| sum.messages == 5))
        .await;
    assert_eq!(what.all, ImportTick::On);
    bench.send(ExportCommand::Want {
        folder: folders[3],
        is_wanted: false,
    });
    bench
        .what(|what| what.sum.is_some_and(|sum| sum.messages == 4))
        .await;
    bench.send(ExportCommand::Continue);
    let own = bench.as_what(|own| own.trouble.is_none()).await;
    assert_eq!(
        (own.kind, own.place.as_deref()),
        (ExportKind::Mbox, Some(bench.place.path()))
    );
    bench.send(ExportCommand::Start);
    bench.closed().await;
    let row = bench.ended().await;
    assert_eq!(
        (row.state, row.chosen, row.written, row.failed),
        (ExportState::Done, 4, 4, 0)
    );
    assert!(row.place.starts_with(bench.place.path()) && row.ended.is_some());
    let files = bench.files();
    let name = row.place.file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(
        listed(&files),
        [
            (
                format!("{name}/Inbox.mbox").as_str(),
                vec!["i0", "i1", "i2"]
            ),
            (format!("{name}/Projects/Hall.mbox").as_str(), vec!["Hall"]),
        ]
    );
    let window = crate::ParentWindow::none();
    let open = ExportCommand::OpenPlace {
        export: row.export,
        window,
    };
    bench.send(open.clone());
    while bench.event().await != (ExportEvent::NotOpened { is_gone: false }) {}
    let aside = bench.data.path().join("aside");
    fs::rename(&row.place, &aside).unwrap();
    bench.send(open);
    while bench.event().await != (ExportEvent::NotOpened { is_gone: true }) {}
    fs::rename(&aside, &row.place).unwrap();
    // A second one leaves the first as it is.
    bench.save(ExportKind::Mbox).await;
    let second = bench
        .row(|own| own.export != row.export && own.state == ExportState::Done)
        .await;
    assert_ne!(second.place, row.place);
    assert_eq!(bench.files().len(), 4);
}

#[tokio::test]
async fn each_message_becomes_a_file_with_its_date_sender_and_subject() {
    let mut bench = Bench::new().await;
    let folders = bench
        .folders(&[
            ("Inbox", None, FolderRole::Inbox),
            ("A: b?", None, FolderRole::Regular),
        ])
        .await;
    bench
        .mails(
            folders[0],
            &[
                ("a", 0, "Offer"),
                ("b", 0, "Offer"),
                ("c", 0, "../../../etc/passwd"),
                ("e", 1, ""),
            ],
        )
        .await;
    bench
        .mails(folders[1], &[("d", 2, "Plan\u{202e}gpj.exe")])
        .await;
    bench.save(ExportKind::Eml).await;
    let row = bench.ended().await;
    assert_eq!((row.state, row.written), (ExportState::Done, 5));
    let files = bench.files();
    let root = row.place.file_name().unwrap().to_str().unwrap().to_owned();
    let names: Vec<_> = files
        .keys()
        .map(|name| name.strip_prefix(&format!("{root}/")).unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "A_ b_/2014-03-05 10.12 Priya Raman - Plangpj.exe.eml",
            "Inbox/2014-03-03 10.12 Priya Raman - .._.._.._etc_passwd.eml",
            "Inbox/2014-03-03 10.12 Priya Raman - Offer 2.eml",
            "Inbox/2014-03-03 10.12 Priya Raman - Offer.eml",
            "Inbox/2014-03-04 10.12 Priya Raman.eml",
        ]
    );
    let offer = row
        .place
        .join("Inbox/2014-03-03 10.12 Priya Raman - Offer.eml");
    let modified = fs::metadata(&offer).unwrap().modified().unwrap();
    let modified = modified
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(i64::try_from(modified.as_millis()).unwrap(), day(0));
    // As the server has it, byte for byte.
    let text = fs::read(&offer).unwrap();
    assert!(text.starts_with(b"Subject: Offer\r\n"));
}

/// The file is as encrypted as it came, and its name is for everybody.
#[tokio::test]
async fn a_subject_that_is_hidden_inside_names_no_file() {
    let mut bench = Bench::new().await;
    let folders = bench.folders(&[("Inbox", None, FolderRole::Inbox)]).await;
    bench.mails(folders[0], &[("a", 0, "...")]).await;
    // The only message there is.
    let id = my_mail_model::MessageId::from_raw(1).unwrap();
    let note = my_mail_store::OpenedNote {
        protection: my_mail_model::MessageProtection::Encrypted,
        subject: Some(Subject::new("Board minutes")),
        hides_subject: true,
        key: None,
    };
    assert!(bench.store.note_opened(id, note).await.unwrap());
    bench.save(ExportKind::Eml).await;
    let row = bench.ended().await;
    assert_eq!((row.state, row.written), (ExportState::Done, 1));
    let files = bench.files();
    let name = files.keys().next().unwrap();
    assert!(
        name.ends_with("Priya Raman - Encrypted message.eml"),
        "{name}"
    );
}

#[tokio::test]
async fn only_the_days_that_were_chosen() {
    let mut bench = Bench::new().await;
    bench.usual(5).await;
    bench.send(ExportCommand::Open);
    bench.what(|what| what.sum.is_some()).await;
    bench.send(ExportCommand::First(Day::new(2014, 3, 4)));
    bench.send(ExportCommand::Last(Day::new(2014, 3, 5)));
    let what = bench
        .what(|what| what.sum.is_some() && what.last.is_some())
        .await;
    assert_eq!(what.sum.unwrap().messages, 3);
    // In the wrong order they are the same days.
    bench.send(ExportCommand::First(Day::new(2014, 3, 5)));
    bench.send(ExportCommand::Last(Day::new(2014, 3, 4)));
    let last = Day::new(2014, 3, 4);
    let what = bench
        .what(|what| what.sum.is_some() && what.last == last)
        .await;
    assert_eq!(what.sum.unwrap().messages, 3);
    bench.send(ExportCommand::Continue);
    bench.as_what(|own| own.trouble.is_none()).await;
    bench.send(ExportCommand::Back);
    bench.what(|_| true).await;
    bench.send(ExportCommand::Continue);
    bench.as_what(|own| own.trouble.is_none()).await;
    bench.send(ExportCommand::Start);
    let row = bench.ended().await;
    assert_eq!(row.written, 3);
    let files = bench.files();
    let all: Vec<_> = files.values().flatten().map(String::as_str).collect();
    assert_eq!(all, ["i1", "i2", "Hall"]);
}

#[tokio::test]
async fn what_cannot_be_saved_is_named() {
    let mut bench = Bench::new().await;
    bench.usual(8).await;
    bench.server.served.lock().unwrap().messages.remove("i1");
    bench.plan("i2", &[Plan::TooLarge]);
    bench.plan("i3", &[Plan::Fail(ErrorKind::TooSlow); 5]);
    bench.plan("i4", &[Plan::Fail(ErrorKind::Other); 3]);
    // These come in the end.
    bench.plan(
        "i5",
        &[
            Plan::Half(ErrorKind::TooSlow),
            Plan::Half(ErrorKind::TooSlow),
        ],
    );
    bench.plan(
        "i6",
        &[
            Plan::Half(ErrorKind::Other),
            Plan::Fail(ErrorKind::AccessDenied),
        ],
    );
    bench.save(ExportKind::Mbox).await;
    let row = bench.ended().await;
    assert_eq!(
        (row.state, row.written, row.failed),
        (ExportState::Done, 5, 4)
    );
    let files = bench.files();
    let all: Vec<_> = files.values().flatten().map(String::as_str).collect();
    assert_eq!(all, ["i0", "i5", "i6", "i7", "Hall"]);
    bench.send(ExportCommand::ShowResult(row.export));
    bench.send(ExportCommand::Losses {
        export: row.export,
        after: 0,
    });
    let losses = loop {
        if let ExportEvent::Losses {
            rows,
            is_all: true,
            after: 0,
            ..
        } = bench.event().await
        {
            break rows;
        }
    };
    let found: Vec<_> = losses
        .iter()
        .map(|row| {
            (
                row.subject.as_deref().unwrap(),
                row.folder.as_ref().unwrap().as_str(),
                row.why,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("i1", "Inbox", ExportLoss::Gone),
            ("i2", "Inbox", ExportLoss::TooLarge),
            ("i3", "Inbox", ExportLoss::TooSlow),
            ("i4", "Inbox", ExportLoss::Refused),
        ]
    );
    assert_eq!(losses[0].date, Timestamp::from_unix_millis(day(1)));
}

#[tokio::test]
async fn a_server_that_refuses_everything_costs_no_message() {
    let mut bench = Bench::new().await;
    bench.usual(30).await;
    bench.always(Some(ErrorKind::Other));
    bench.save(ExportKind::Eml).await;
    let row = bench.waits(ExportReason::Refusing).await;
    assert_eq!((row.written, row.failed, row.until), (0, 0, None));
    bench.always(None);
    bench.send(ExportCommand::GoOn(row.export));
    let row = bench.ended().await;
    assert_eq!((row.written, row.failed), (31, 0));
}

#[tokio::test]
async fn messages_that_are_refused_for_good_hold_nobody_up() {
    let mut bench = Bench::new().await;
    bench.usual(30).await;
    let refused = [Plan::Fail(ErrorKind::Other); 50];
    for at in 0..25 {
        bench.plan(&format!("i{at}"), &refused);
    }
    bench.save(ExportKind::Mbox).await;
    // The server gives out the one in the other folder, so it is these.
    let row = bench.ended().await;
    assert_eq!(
        (row.state, row.written, row.failed),
        (ExportState::Done, 6, 25)
    );
    let files = bench.files();
    let all: Vec<_> = files.values().flatten().map(String::as_str).collect();
    assert_eq!(all, ["i25", "i26", "i27", "i28", "i29", "Hall"]);
}

#[tokio::test]
async fn go_on_passes_over_what_is_refused_again() {
    let mut bench = Bench::new().await;
    bench.usual(30).await;
    bench.always(Some(ErrorKind::Other));
    bench.save(ExportKind::Eml).await;
    let row = bench.waits(ExportReason::Refusing).await;
    assert_eq!((row.written, row.failed), (0, 0));
    // The first twenty stay refused, and so do those that are tried to see whether it is the server.
    let refused = [Plan::Fail(ErrorKind::Other); 50];
    let last = ["h", "i28", "i29"].map(ToOwned::to_owned);
    for id in (0..20).map(|at| format!("i{at}")).chain(last) {
        bench.plan(&id, &refused);
    }
    bench.always(None);
    bench.send(ExportCommand::GoOn(row.export));
    let row = bench.ended().await;
    assert_eq!(
        (row.state, row.written, row.failed),
        (ExportState::Done, 8, 23)
    );
    let losses = bench.store.export_failures(row.export, 0, 100).await;
    assert_eq!(losses.unwrap().len(), 23, "each is named");
    assert_eq!(
        bench.files().len(),
        8,
        "nothing that was only tried is left"
    );
}

#[tokio::test]
async fn it_waits_and_goes_on_by_itself() {
    let mut bench = Bench::new().await;
    bench.usual(4).await;
    bench.plan("i1", &[Plan::Fail(ErrorKind::Offline)]);
    bench.plan("i2", &[Plan::Half(ErrorKind::Throttled)]);
    bench.save(ExportKind::Mbox).await;
    let row = bench.ended().await;
    assert_eq!((row.state, row.written), (ExportState::Done, 5));

    // Without a connection nothing is asked.
    bench.network.send_replace(Connectivity::Offline);
    let before = bench.server.served.lock().unwrap().asked.len();
    bench.save(ExportKind::Eml).await;
    let queued = bench.row(|row| row.state == ExportState::Queued).await;
    assert_eq!(queued.reason, Some(ExportReason::Offline));
    assert_eq!(bench.server.served.lock().unwrap().asked.len(), before);
    bench.network.send_replace(Connectivity::Online);
    bench
        .row(|row| row.export == queued.export && row.state == ExportState::Done)
        .await;
}

#[tokio::test]
async fn after_signing_in_it_goes_on() {
    let mut bench = Bench::new().await;
    bench.usual(2).await;
    bench.plan("i1", &[Plan::Fail(ErrorKind::SignInAgain)]);
    bench.save(ExportKind::Mbox).await;
    bench.waits(ExportReason::SignIn).await;
    bench
        .mailboxes
        .send_replace(bench.accounts.map(|own| (own, Tokens::default())).into());
    let row = bench.ended().await;
    assert_eq!(row.written, 3);
}

#[tokio::test]
async fn an_account_that_is_removed_takes_it_along_and_brings_it_back() {
    let mut bench = Bench::new().await;
    bench.usual(3).await;
    bench.server.served.lock().unwrap().ends_after = Some(2);
    bench.save(ExportKind::Mbox).await;
    bench.server.silent.notified().await;
    bench
        .mailboxes
        .send_replace(vec![(bench.accounts[1], Tokens::default())]);
    loop {
        if ExportEvent::Rows(Vec::new()) == bench.event().await {
            break;
        }
    }
    bench.server.served.lock().unwrap().ends_after = None;
    bench
        .mailboxes
        .send_replace(bench.accounts.map(|own| (own, Tokens::default())).into());
    let row = bench.ended().await;
    assert_eq!((row.state, row.written), (ExportState::Done, 4));
}

#[tokio::test]
async fn pause_go_on_and_stop() {
    let mut bench = Bench::new().await;
    bench.usual(6).await;
    bench.server.served.lock().unwrap().ends_after = Some(3);
    bench.save(ExportKind::Mbox).await;
    bench.server.silent.notified().await;
    let row = bench.row(|row| row.state == ExportState::Running).await;
    bench.send(ExportCommand::Pause(row.export));
    let paused = bench.row(|row| row.state == ExportState::Paused).await;
    // What was written is safe, and has no name yet.
    assert!(paused.written >= 1, "{paused:?}");
    assert!(paused.place.join("Inbox.mbox.part").exists());
    bench.server.served.lock().unwrap().ends_after = Some(5);
    bench.send(ExportCommand::GoOn(row.export));
    bench.server.silent.notified().await;
    bench.send(ExportCommand::Pause(row.export));
    let paused = bench.row(|row| row.state == ExportState::Paused).await;
    // Stopped while it does not run: what there is becomes a file one can use.
    bench.send(ExportCommand::Stop(row.export));
    let stopped = bench.ended().await;
    assert_eq!(
        (stopped.state, stopped.written),
        (ExportState::Stopped, paused.written)
    );
    let files = bench.files();
    assert_eq!(files.len(), 1);
    let (name, all) = files.first_key_value().unwrap();
    assert!(name.ends_with("/Inbox.mbox"));
    assert_eq!(all.len() as u64, stopped.written);
}

#[tokio::test]
async fn stopping_one_that_runs_leaves_whole_files() {
    for kind in [ExportKind::Mbox, ExportKind::Eml] {
        let mut bench = Bench::new().await;
        bench.usual(6).await;
        bench.server.served.lock().unwrap().ends_after = Some(5);
        bench.save(kind).await;
        bench.server.silent.notified().await;
        let row = bench.row(|row| row.state == ExportState::Running).await;
        bench.send(ExportCommand::Stop(row.export));
        let stopped = bench.ended().await;
        assert_eq!(stopped.state, ExportState::Stopped);
        let files = bench.files();
        assert!(
            files.keys().all(|name| !name.contains(".part")),
            "{files:?}"
        );
        let all: usize = files.values().map(Vec::len).sum();
        assert_eq!(all as u64, stopped.written, "{kind:?}");
    }
}

/// Refused one after the other, up to the moment of "Stop here": nobody asks for them again, so they are named.
#[tokio::test]
async fn what_was_refused_last_is_named_when_it_is_stopped() {
    for kind in [ExportKind::Mbox, ExportKind::Eml] {
        for pauses in [false, true] {
            let mut bench = Bench::new().await;
            bench.usual(6).await;
            for at in 1..6 {
                bench.plan(&format!("i{at}"), &[Plan::Fail(ErrorKind::Other); 3]);
            }
            bench.plan("h", &[Plan::Silent]);
            bench.save(kind).await;
            let row = bench
                .row(|row| row.state == ExportState::Running && row.failed == 5)
                .await;
            let export = row.export;
            bench.server.silent.notified().await;
            if pauses {
                // A pause gives up on nothing: they are asked for again.
                bench.send(ExportCommand::Pause(export));
                let is_paused = |row: &ExportRow| {
                    row.state == ExportState::Paused && (row.written, row.failed) == (1, 0)
                };
                bench.row(is_paused).await;
                bench.send(ExportCommand::GoOn(export));
                let done = bench.ended().await;
                let found = (done.state, done.written, done.failed);
                assert_eq!(found, (ExportState::Done, 7, 0), "{kind:?}");
                continue;
            }
            bench.send(ExportCommand::Stop(export));
            let stopped = bench.ended().await;
            let found = (stopped.state, stopped.written, stopped.failed);
            assert_eq!(found, (ExportState::Stopped, 1, 5), "{kind:?}");
            bench.send(ExportCommand::ShowResult(export));
            bench.send(ExportCommand::Losses { export, after: 0 });
            let losses = loop {
                if let ExportEvent::Losses { rows, is_all, .. } = bench.event().await {
                    assert!(is_all);
                    break rows;
                }
            };
            let found: Vec<_> = losses
                .iter()
                .map(|row| (row.subject.as_deref().unwrap(), row.why))
                .collect();
            let named = ["i1", "i2", "i3", "i4", "i5"];
            assert_eq!(found, named.map(|id| (id, ExportLoss::Refused)), "{kind:?}");
        }
    }
}

/// "Stop here" and at once "Go on": nobody else writes while the files get their names, and then it goes on.
#[tokio::test]
async fn told_to_go_on_while_it_is_stopping() {
    for is_running in [true, false] {
        let mut bench = Bench::new().await;
        bench.usual(6).await;
        bench.server.served.lock().unwrap().ends_after = Some(3);
        bench.save(ExportKind::Mbox).await;
        bench.server.silent.notified().await;
        let row = bench.row(|row| row.state == ExportState::Running).await;
        if !is_running {
            bench.send(ExportCommand::Pause(row.export));
            bench.row(|row| row.state == ExportState::Paused).await;
        }
        bench.server.served.lock().unwrap().ends_after = None;
        // Both are there before the first is begun with.
        bench.send(ExportCommand::Stop(row.export));
        bench.send(ExportCommand::GoOn(row.export));
        let done = bench.ended().await;
        assert_eq!(
            (done.state, done.written, done.failed),
            (ExportState::Done, 7, 0),
            "{is_running}"
        );
        let files = bench.files();
        let names: Vec<_> = files
            .keys()
            .map(|name| name.split_once('/').unwrap().1)
            .collect();
        assert_eq!(
            names,
            ["Inbox 2.mbox", "Inbox.mbox", "Projects/Hall.mbox"],
            "{is_running}"
        );
        let mut all: Vec<_> = files.values().flatten().cloned().collect();
        all.sort();
        assert_eq!(all, ["Hall", "i0", "i1", "i2", "i3", "i4", "i5"]);
    }
}

/// my-mail ends at every moment, once kindly and once not: everything is there, and nothing twice.
#[tokio::test]
async fn ended_at_any_moment_nothing_is_lost_or_there_twice() {
    for (kind, is_kind) in [
        (ExportKind::Mbox, true),
        (ExportKind::Mbox, false),
        (ExportKind::Eml, true),
        (ExportKind::Eml, false),
    ] {
        let mut bench = Bench::new().await;
        bench.usual(7).await;
        bench.server.served.lock().unwrap().ends_after = Some(0);
        bench.save(kind).await;
        let mut ends = 0;
        loop {
            // It asks and gets no answer, or it is over already.
            let store = bench.store.clone();
            let is_over = async {
                while store.exports().await.unwrap()[0].state != ExportState::Done {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            tokio::select! {
                () = bench.server.silent.notified() => {}
                () = is_over => break,
            }
            // What was given is on its way into the files, anywhere.
            tokio::time::sleep(Duration::from_millis(ends % 4 * 3)).await;
            if is_kind {
                bench.shut().await;
            } else {
                bench.kill().await;
            }
            ends += 1;
            {
                let mut served = bench.server.served.lock().unwrap();
                served.asked.clear();
                served.ends_after = (ends < 12).then_some(usize::try_from(ends).unwrap() / 3 + 1);
            }
            bench.server.silent = Arc::default();
            bench.start_again();
        }
        assert!(ends >= 3, "{ends}");
        // At the end as well.
        bench.server.served.lock().unwrap().ends_after = None;
        bench.shut().await;
        bench.start_again();
        let row = bench.ended().await;
        assert_eq!((row.written, row.failed), (8, 0), "{kind:?} {is_kind}");
        let files = bench.files();
        let mut all: Vec<_> = files.values().flatten().cloned().collect();
        all.sort();
        assert_eq!(
            all,
            ["Hall", "i0", "i1", "i2", "i3", "i4", "i5", "i6"],
            "{kind:?} {is_kind}"
        );
        assert!(
            files.keys().all(|name| !name.contains(".part")),
            "{files:?}"
        );
    }
}

#[tokio::test]
async fn a_disk_that_was_taken_out_is_waited_for() {
    let mut bench = Bench::new().await;
    bench.usual(5).await;
    bench.server.served.lock().unwrap().ends_after = Some(3);
    bench.save(ExportKind::Mbox).await;
    bench.server.silent.notified().await;
    let row = bench.row(|row| row.state == ExportState::Running).await;
    bench.send(ExportCommand::Pause(row.export));
    let row = bench.row(|row| row.state == ExportState::Paused).await;
    let elsewhere = bench.data.path().join("stick");
    fs::rename(&row.place, &elsewhere).unwrap();
    bench.server.served.lock().unwrap().ends_after = None;
    bench.send(ExportCommand::GoOn(row.export));
    let waits = bench.waits(ExportReason::PlaceGone).await;
    assert!(
        waits.until.is_some() && !row.place.exists(),
        "nothing is made where the disk was"
    );
    fs::rename(&elsewhere, &row.place).unwrap();
    let done = bench.ended().await;
    assert_eq!((done.state, done.written), (ExportState::Done, 6));
    let all: usize = bench.files().values().map(Vec::len).sum();
    assert_eq!(all, 6);
}

#[tokio::test]
async fn a_file_that_was_taken_away_is_written_again() {
    let mut bench = Bench::new().await;
    bench.usual(5).await;
    bench.server.served.lock().unwrap().ends_after = Some(3);
    bench.save(ExportKind::Mbox).await;
    bench.server.silent.notified().await;
    let row = bench.row(|row| row.state == ExportState::Running).await;
    bench.send(ExportCommand::Pause(row.export));
    let row = bench.row(|row| row.state == ExportState::Paused).await;
    assert!(row.written > 0);
    fs::remove_file(row.place.join("Inbox.mbox.part")).unwrap();
    bench.server.served.lock().unwrap().ends_after = None;
    bench.send(ExportCommand::GoOn(row.export));
    let done = bench.ended().await;
    assert_eq!(
        (done.state, done.written, done.failed),
        (ExportState::Done, 6, 0)
    );
    let files = bench.files();
    assert_eq!(files.values().flatten().count(), 6, "{files:?}");
    assert_eq!(bench.asked("i0"), 2);
}

static ROOM: AtomicU64 = AtomicU64::new(100 * GIB);

#[tokio::test]
async fn a_full_disk_loses_nothing() {
    let mut bench = Bench::with(|_| Some(ROOM.load(Ordering::SeqCst))).await;
    bench.usual(4).await;
    // Until that was seen: it is tried again by itself.
    bench.plan("i2", &vec![Plan::Full; 10_000]);
    // Before it begins, that is said.
    ROOM.store(1000, Ordering::SeqCst);
    bench.send(ExportCommand::Open);
    bench.what(|what| what.sum.is_some()).await;
    bench.send(ExportCommand::Continue);
    let own = bench
        .as_what(|own| matches!(own.trouble, Some(ExportTrouble::NoRoom { .. })))
        .await;
    assert!(
        matches!(own.trouble, Some(ExportTrouble::NoRoom { needed, free: 1000 }) if needed > 256 * 1024 * 1024)
    );
    bench.send(ExportCommand::Start);
    let gone = bench.place.path().join("gone");
    bench.send(ExportCommand::Place(gone));
    bench
        .as_what(|own| own.trouble == Some(ExportTrouble::Place(FileProblem::NoFolder)))
        .await;
    ROOM.store(100 * GIB, Ordering::SeqCst);
    bench.send(ExportCommand::Place(bench.place.path().to_path_buf()));
    bench.as_what(|own| own.trouble.is_none()).await;
    assert_eq!(bench.store.exports().await.unwrap(), []);
    bench.send(ExportCommand::Start);
    let waits = bench.waits(ExportReason::PlaceFull).await;
    assert!(waits.until.is_some());
    bench.plan("i2", &[]);
    let row = bench.ended().await;
    assert_eq!(
        (row.state, row.written, row.failed),
        (ExportState::Done, 5, 0)
    );
    // Full from the beginning: nothing is even asked for.
    ROOM.store(1000, Ordering::SeqCst);
    let before = bench.server.served.lock().unwrap().asked.len();
    let export = bench.store.exports().await.unwrap()[0].clone();
    let choice = my_mail_store::ExportChoice {
        folders: bench
            .store
            .folders(bench.accounts[0])
            .await
            .unwrap()
            .iter()
            .map(|own| own.id)
            .collect(),
        from: None,
        until: None,
    };
    let now = Timestamp::now();
    let new = bench.store.new_export(
        bench.accounts[0],
        ExportKind::Eml,
        export.place,
        choice,
        now,
    );
    let new: ExportId = new.await.unwrap();
    bench.store.begin_export(new).await.unwrap();
    bench.send(ExportCommand::GoOn(new));
    bench.waits(ExportReason::PlaceFull).await;
    assert_eq!(bench.server.served.lock().unwrap().asked.len(), before);
}

#[tokio::test]
async fn nothing_begins_before_the_list_is_complete() {
    let mut bench = Bench::new().await;
    let folders = bench.folders(&[("Inbox", None, FolderRole::Inbox)]).await;
    bench.list(folders[0], &[("a", 0, "A")], false).await;
    bench.send(ExportCommand::Open);
    let what = bench.what(|what| what.sum.is_some()).await;
    assert!(what.is_incomplete);
    bench.send(ExportCommand::Continue);
    bench.list(folders[0], &[("b", 0, "B")], true).await;
    // It looks again by itself.
    let what = bench.what(|_| true).await;
    assert!(!what.is_incomplete);
    assert_eq!(what.sum.unwrap().messages, 2);
}

#[tokio::test]
async fn the_dialog_follows_what_is_pressed() {
    let mut bench = Bench::new().await;
    bench.usual(1).await;
    // Nothing is open: these say nothing.
    for command in [
        ExportCommand::Continue,
        ExportCommand::Back,
        ExportCommand::Start,
        ExportCommand::Dismiss,
        ExportCommand::WantAll(true),
        ExportCommand::Kind(ExportKind::Eml),
        ExportCommand::Pause(ExportId::new(99)),
        ExportCommand::Stop(ExportId::new(99)),
        ExportCommand::GoOn(ExportId::new(99)),
        ExportCommand::Losses {
            export: ExportId::new(99),
            after: 0,
        },
    ] {
        bench.send(command);
    }
    bench.send(ExportCommand::Open);
    bench.what(|what| what.sum.is_some()).await;
    // Nothing is chosen, or the other account has nothing: there is no next step.
    bench.send(ExportCommand::WantAll(false));
    let what = bench
        .what(|what| what.sum.is_some_and(|sum| sum.messages == 0))
        .await;
    assert_eq!(what.all, ImportTick::Off);
    bench.send(ExportCommand::Continue);
    let other = bench.accounts[1];
    bench.send(ExportCommand::Account(other));
    let what = bench
        .what(|what| what.account == other && what.sum.is_some())
        .await;
    assert_eq!(what.folders, []);
    // Its account goes, and the dialog begins anew with another.
    let first = bench.accounts[0];
    bench
        .mailboxes
        .send_replace(vec![(first, Tokens::default())]);
    let what = bench.what(|what| what.account == first).await;
    assert_eq!(what.accounts, [first]);
    bench.send(ExportCommand::Dismiss);
    bench.closed().await;
}
