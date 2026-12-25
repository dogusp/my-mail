//! A million messages of 50 GB, against a server that only writes down what it gets. Measured by hand, in a release build:
//!
//! `LARGE_DIR=… LARGE_STEP=make|import|remove cargo test --release -p my-mail-core --lib -- --ignored --nocapture large::`
//!
//! `make` writes the archive (`LARGE_COUNT` messages), `import` brings it in and `remove` takes it out again. Both go on where they were cut
//! off, as the store and the server's notes are in `LARGE_DIR`: end the program as hard as you like. At the end all is compared.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read as _, Write as _};
use std::time::Instant;

use my_mail_model::{FolderName, ServerId};
use my_mail_provider::putting::{
    FolderMade, Found, KnownPage, Look, OldMessage, PutEnd, PutFacts, PutFolder, Removed,
};
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncReadExt as _;

use super::super::way::Way;
use super::*;

/// An answer comes back through the runtime, as from a socket.
async fn arrives() {
    tokio::task::yield_now().await;
}

type Done<T> = Result<T, way::Fault>;

const RECORD: usize = 24;

fn setting(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn first_eight(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

fn short(number: &str) -> u64 {
    first_eight(&Sha256::digest(number))
}

/// Notes in a file, which survive the end of the program: number, hash, folder and whether it was taken out.
struct Notes {
    file: File,
    mails: Vec<(u64, u64, u32, bool)>,
    by_number: HashMap<u64, Vec<u32>>,
    folders: Vec<String>,
    /// How often something came that was there.
    doubles: u64,
}

#[derive(Clone)]
struct Big {
    notes: Arc<Mutex<Notes>>,
    directory: PathBuf,
}

impl Big {
    fn open(directory: &Path) -> Self {
        let mut bytes = Vec::new();
        let path = directory.join("server.log");
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(path)
            .unwrap();
        file.read_to_end(&mut bytes).unwrap();
        let folders = std::fs::read_to_string(directory.join("folders")).unwrap_or_default();
        let mut notes = Notes {
            file,
            mails: Vec::new(),
            by_number: HashMap::new(),
            folders: folders.lines().map(str::to_owned).collect(),
            doubles: 0,
        };
        for own in bytes.as_chunks::<RECORD>().0 {
            let folder = u32::from_le_bytes(own[16..20].try_into().unwrap());
            if own[20] == 1 {
                let index = usize::try_from(first_eight(own)).unwrap();
                notes.mails[index].3 = true;
            } else {
                notes.add(first_eight(own), first_eight(&own[8..]), folder);
            }
        }
        Self {
            notes: Arc::new(Mutex::new(notes)),
            directory: directory.to_owned(),
        }
    }
}

impl Notes {
    fn add(&mut self, number: u64, hash: u64, folder: u32) -> u32 {
        let index = u32::try_from(self.mails.len()).unwrap();
        self.mails.push((number, hash, folder, false));
        let own = self.by_number.entry(number).or_default();
        own.push(index);
        self.doubles += u64::from(own.len() > 1);
        index
    }

    fn write(&mut self, one: u64, other: u64, folder: u32, is_removal: bool) {
        let mut record = [0; RECORD];
        record[..8].copy_from_slice(&one.to_le_bytes());
        record[8..16].copy_from_slice(&other.to_le_bytes());
        record[16..20].copy_from_slice(&folder.to_le_bytes());
        record[20] = u8::from(is_removal);
        // One write: the program can end before or after it.
        self.file.write_all(&record).unwrap();
    }

    fn here(&self) -> usize {
        self.mails.iter().filter(|mail| !mail.3).count()
    }
}

fn index_of(id: &str) -> u32 {
    id.trim_start_matches("mail").parse().unwrap()
}

fn place(index: usize, path: &str) -> PutFolder {
    PutFolder {
        server_id: format!("folder{index}").parse().unwrap(),
        path: Some(path.to_owned()),
    }
}

fn number_of(folder: &PutFolder) -> u32 {
    let id = folder.server_id.as_str();
    id.trim_start_matches("folder").parse().unwrap()
}

fn path(parent: Option<&PutFolder>, name: &FolderName) -> String {
    match parent.and_then(|parent| parent.path.as_ref()) {
        Some(parent) => format!("{parent}/{}", name.as_str()),
        None => name.as_str().to_owned(),
    }
}

impl Way for Big {
    fn labels_are_folders(&self) -> bool {
        false
    }

    fn has_own_ids(&self) -> bool {
        false
    }

    async fn facts(&self, _folder: Option<&PutFolder>) -> Done<PutFacts> {
        arrives().await;
        Ok(PutFacts {
            largest: Some(100_000_000),
            a_day: None,
            separator: Some('/'),
            senders: 4,
            search_lags: false,
            names_messages: true,
            can_delete: true,
            keeps_labels: true,
            date_from_header: false,
        })
    }

    async fn make_folder(&self, parent: Option<&PutFolder>, name: &FolderName) -> Done<FolderMade> {
        if let Some(there) = self.find_folder(parent, name).await? {
            return Ok(FolderMade::WasThere(there));
        }
        let path = path(parent, name);
        let mut notes = self.notes.lock().unwrap();
        notes.folders.push(path.clone());
        let new = self.directory.join("folders.new");
        std::fs::write(&new, notes.folders.join("\n")).unwrap();
        std::fs::rename(new, self.directory.join("folders")).unwrap();
        Ok(FolderMade::Made(place(notes.folders.len() - 1, &path)))
    }

    async fn find_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Done<Option<PutFolder>> {
        arrives().await;
        let path = path(parent, name);
        let notes = self.notes.lock().unwrap();
        let index = notes.folders.iter().position(|own| *own == path);
        Ok(index.map(|index| place(index, &path)))
    }

    async fn put(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut tokio::fs::File,
    ) -> Done<PutEnd> {
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 128 * 1024];
        let mut size = 0;
        loop {
            let count = file.read(&mut buffer).await.unwrap();
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            size += count as u64;
        }
        let hash: [u8; 32] = hash.finalize().into();
        assert_eq!((hash, size), (*message.sha256, message.size));
        let (number, hash) = (short(message.internet_id.as_str()), first_eight(&hash));
        let folder = number_of(folder);
        let mut notes = self.notes.lock().unwrap();
        notes.write(number, hash, folder, false);
        let index = notes.add(number, hash, folder);
        Ok(PutEnd::Put(Some(format!("mail{index}").parse().unwrap())))
    }

    async fn find(
        &self,
        _folder: &PutFolder,
        message: OldMessage<'_>,
        _known: &[ServerId],
    ) -> Done<Found> {
        arrives().await;
        let notes = self.notes.lock().unwrap();
        let all = notes.by_number.get(&short(message.internet_id.as_str()));
        let found = all.into_iter().flatten().filter(|index| {
            let mail = notes.mails[**index as usize];
            !mail.3 && mail.1 == first_eight(message.sha256)
        });
        let found: Vec<_> = found
            .map(|index| format!("mail{index}").parse().unwrap())
            .collect();
        Ok(if found.is_empty() {
            Found::Nothing
        } else {
            Found::There(found)
        })
    }

    async fn look(
        &self,
        _folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Done<Vec<Look>> {
        arrives().await;
        let notes = self.notes.lock().unwrap();
        let look = messages.iter().map(|(id, message)| {
            let mail = notes.mails[index_of(id.as_str()) as usize];
            if mail.3 || mail.1 != first_eight(message.sha256) {
                Look::Gone
            } else {
                Look::There(Vec::new())
            }
        });
        Ok(look.collect())
    }

    async fn list(&self, _folder: &PutFolder, _after: Option<&str>) -> Done<KnownPage> {
        arrives().await;
        Ok(KnownPage {
            messages: Vec::new(),
            next: None,
        })
    }

    async fn count(&self, folder: &PutFolder) -> Done<u64> {
        arrives().await;
        let (folder, notes) = (number_of(folder), self.notes.lock().unwrap());
        let mails = notes.mails.iter();
        Ok(mails.filter(|mail| mail.2 == folder && !mail.3).count() as u64)
    }

    async fn remove(
        &self,
        _folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
        _bin: Option<&ServerId>,
    ) -> Done<Vec<Removed>> {
        arrives().await;
        let mut notes = self.notes.lock().unwrap();
        let removed = messages.iter().map(|(id, _)| {
            let index = index_of(id.as_str());
            if std::mem::replace(&mut notes.mails[index as usize].3, true) {
                return Removed::Gone;
            }
            notes.write(index.into(), 0, 0, true);
            Removed::Gone
        });
        Ok(removed.collect())
    }

    async fn remove_folder_if_empty(&self, folder: &PutFolder) -> Done<bool> {
        Ok(self.count(folder).await? == 0)
    }
}

#[derive(Clone)]
struct ToBig(Big);

impl Takers for ToBig {
    type Way = Big;

    async fn can(&self, _account: AccountId) -> Can {
        arrives().await;
        Can::Yes(FACTS)
    }

    async fn allow(&self, account: AccountId, _window: ParentWindow) -> Can {
        self.can(account).await
    }

    #[allow(clippy::unused_async_trait_impl)] // The real one asks at the provider.
    async fn allow_contacts(&self, _account: AccountId, _window: ParentWindow) -> Option<String> {
        None
    }

    fn way(&self, _account: AccountId) -> Result<Big, way::Fault> {
        Ok(self.0.clone())
    }
}

/// About 50 KB on average: most are small, one in eleven has a file, a few have large ones.
fn size_of(index: u64) -> usize {
    let some = index.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    let some = usize::try_from(some).unwrap();
    match index % 20_000 {
        7 => 20 << 20,
        own if own % 100 == 3 => (1 << 20) + some % (1 << 20),
        own if own % 11 == 0 => (100 << 10) + some % (200 << 10),
        _ => (2 << 10) + some % (28 << 10),
    }
}

/// One file for each of 20 folders, as Thunderbird has them.
fn make(directory: &Path, count: u64) {
    let archive = directory.join("archive");
    std::fs::create_dir_all(&archive).unwrap();
    // Letters without a pattern, so that nothing on the way can make them small.
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let noise: Vec<u8> = (0..32 << 20)
        .map(|at| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            match at % 77 {
                76 => b'\n',
                _ => {
                    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
                        [usize::try_from(state >> 58).unwrap()]
                }
            }
        })
        .collect();
    let mut bytes = 0;
    for folder in 0..20 {
        let file = File::create(archive.join(format!("Folder {folder}.mbox"))).unwrap();
        let mut file = BufWriter::with_capacity(1 << 20, file);
        for index in (folder..count).step_by(20) {
            let size = size_of(index);
            let at = usize::try_from(index * 7919).unwrap() % (noise.len() - size);
            let at = at - at % 77;
            write!(
                file,
                "From a@example.com Mon Mar  3 10:12:00 2014\nSubject: Message {index}\nFrom: a@example.com\n\
                 To: b@example.com\nMessage-ID: <{index}@example.com>\nDate: Mon, 3 Mar 2014 10:12:00 +0000\n\nNumber {index}\n"
            )
            .unwrap();
            file.write_all(&noise[at..at + size]).unwrap();
            file.write_all(b"\n\n").unwrap();
            bytes += size;
        }
        file.flush().unwrap();
    }
    say(&format!("made {count} messages, {} MB", bytes >> 20));
}

#[expect(clippy::print_stdout, reason = "this is for somebody who measures")]
fn say(what: &str) {
    println!("{what}");
}

/// Memory of this program in MB: the most, now, and now without files it has mapped.
fn memory() -> [u64; 3] {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    ["VmHWM:", "VmRSS:", "RssAnon:"].map(|name| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        let number = line.unwrap().split_whitespace().next().unwrap();
        number.parse::<u64>().unwrap() / 1024
    })
}

fn database(directory: &Path) -> u64 {
    let files = std::fs::read_dir(directory.join("data")).unwrap();
    let sizes = files.map(|file| file.unwrap().metadata().unwrap().len());
    sizes.sum::<u64>() >> 20
}

/// Asks the store for something small, over and over, as the interface does; gives how long the slowest answers took.
fn probe(store: &Store) -> (JoinHandle<()>, Arc<Mutex<Vec<u64>>>) {
    let (store, took) = (store.clone(), Arc::<Mutex<Vec<u64>>>::default());
    let all = Arc::clone(&took);
    let task = tokio::spawn(async move {
        loop {
            let start = Instant::now();
            if store.imports().await.is_err() {
                return;
            }
            let micros = u64::try_from(start.elapsed().as_micros()).unwrap();
            all.lock().unwrap().push(micros);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    (task, took)
}

/// Goes through the dialog.
async fn choose(
    directory: &Path,
    inputs: &mpsc::UnboundedSender<Input>,
    events: &mut Events,
    start: Instant,
) {
    let send = |command| inputs.send(Input::Command(command)).unwrap();
    let paths = vec![directory.join("archive")];
    send(ImportCommand::Take { paths, into: None });
    let mut is_through = false;
    while let Some(event) = events.recv().await {
        match event {
            Event::Import(ImportEvent::Dialog(Some(dialog))) => match *dialog {
                ImportDialog::What { .. } if !is_through => {
                    is_through = true;
                    say(&format!(
                        "looked through in {:.1} s",
                        start.elapsed().as_secs_f64()
                    ));
                    send(ImportCommand::Continue);
                }
                ImportDialog::Where(target) if target.account.is_some() && !target.is_starting => {
                    assert_eq!(target.trouble, None);
                    let window = ParentWindow::none();
                    send(ImportCommand::Start { window });
                }
                ImportDialog::Refused { why, .. } => panic!("{why:?}"),
                _ => {}
            },
            Event::Import(ImportEvent::Dialog(None)) => break,
            _ => {}
        }
    }
}

/// Whether each message is at the server once, or none any more.
fn compare(server: &Big, own: &my_mail_store::Import, step: &str, count: u64) {
    let notes = server.notes.lock().unwrap();
    let (here, doubles) = (notes.here() as u64, notes.doubles);
    say(&format!(
        "at the server {here}, {doubles} doubles, {} folders",
        notes.folders.len()
    ));
    let expected = if step == "remove" { 0 } else { count };
    assert_eq!((here, doubles), (expected, 0));
    if step == "import" {
        assert_eq!((own.result.there, own.result.failed), (count, 0));
        for index in 0..count {
            assert!(
                notes
                    .by_number
                    .contains_key(&short(&format!("{index}@example.com")))
            );
        }
    } else {
        assert_eq!(own.result.removed, count);
    }
}

async fn step(directory: &Path, step: &str, count: u64) {
    let server = Big::open(directory);
    let base = memory();
    let store = Store::open(directory.join("data")).await.unwrap();
    let account = match store.accounts().await.unwrap().first() {
        Some(own) => own.id,
        None => add_account(&store, 1).await,
    };
    let (probing, answers) = probe(&store);
    let mailboxes = watch::Sender::new(vec![(account, Tokens::default())]);
    let network = watch::Sender::new(Connectivity::Online);
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = open(Parts {
        store: store.clone(),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        mail: None,
        takers: ToBig(server.clone()),
        homes: Arc::new(NoHomes),
        files: look::OnDisk,
        free_space: crate::storage::free_space,
        pace: Pace::default(),
        clock: Clock::REAL,
        events: EventSink::new(tx),
    });
    let (inputs, mut events) = (opened.inputs, Events::new(rx));
    let hub = tokio::spawn(opened.run);
    let send = |command| inputs.send(Input::Command(command)).unwrap();
    let start = Instant::now();
    // One that was cut off while it looked begins anew.
    let imports = store.imports().await.unwrap();
    if step == "import" && imports.iter().all(|own| own.state == ImportState::New) {
        choose(directory, &inputs, &mut events, start).await;
        say(&format!(
            "begun after {:.1} s",
            start.elapsed().as_secs_f64()
        ));
    }
    let import = store.imports().await.unwrap().last().unwrap().id;
    let end = if step == "remove" {
        send(ImportCommand::Remove(import));
        ImportState::Removed
    } else {
        ImportState::Done
    };
    let mut seen = None;
    let mut told = Instant::now();
    let own = loop {
        let own = store.imports().await.unwrap().pop().unwrap();
        if seen != Some((own.state, own.reason.clone())) {
            say(&format!(
                "{:>8.1} s  {:?} {:?}",
                start.elapsed().as_secs_f64(),
                own.state,
                own.reason
            ));
            seen = Some((own.state, own.reason.clone()));
        }
        if own.state == end {
            break own;
        }
        if told.elapsed() > Duration::from_secs(60) {
            told = Instant::now();
            let here = server.notes.lock().unwrap().here();
            say(&format!(
                "{:>8.1} s  {here} there, memory {:?}",
                start.elapsed().as_secs_f64(),
                memory()
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let took = start.elapsed().as_secs_f64();
    probing.abort();
    let mut answers = std::mem::take(&mut *answers.lock().unwrap());
    answers.sort_unstable();
    let at = |part: usize| answers[(answers.len() - 1) * part / 1000];
    say(&format!(
        "{step}: {took:.1} s, {:?}\nmemory at first {base:?}, at the end {:?} (most, now, now without mapped files) MB; database {} MB\n\
         an answer of the store: half {} us, 99 % {} us, 99.9 % {} us, the slowest {} us",
        own.result,
        memory(),
        database(directory),
        at(500),
        at(990),
        at(999),
        at(1000)
    ));
    compare(&server, &own, step, count);
    let (reply, stopped) = oneshot::channel();
    inputs.send(Input::Shutdown(reply)).unwrap();
    stopped.await.unwrap();
    hub.await.unwrap();
    store.close().await.unwrap();
    say(&format!(
        "closed; database {} MB\nENDED {step}",
        database(directory)
    ));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "large: writes 50 GB, see above"]
async fn a_million_messages() {
    let directory = PathBuf::from(setting("LARGE_DIR"));
    let count = setting("LARGE_COUNT").parse().unwrap();
    match setting("LARGE_STEP").as_str() {
        "make" => make(&directory, count),
        own @ ("import" | "remove") => step(&directory, own, count).await,
        other => panic!("{other}"),
    }
}
