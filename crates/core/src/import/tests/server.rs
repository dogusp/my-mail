//! A mail server that can do everything wrong: lose its answers, be behind with its search, refuse, forget; and that can stop answering at
//! any step, as if my-mail was ended there.

use std::collections::{HashMap, VecDeque};
use std::io::SeekFrom;
use std::sync::{Arc, Mutex, MutexGuard};

use my_mail_model::{FolderName, InternetId, ServerId, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::putting::{
    FolderMade, Found, Known, KnownPage, Look, OldMessage, PutEnd, PutFacts, PutFolder, PutLoss,
    PutRefusal, Removed,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Notify;

use super::super::way::{Fault, Way};

type Done<T> = Result<T, Fault>;

/// What happens to a message that is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
    Take,
    /// Without saying where.
    TakeSilently,
    /// It takes it, and the answer is lost.
    LoseAnswer,
    /// The same, and it has it twice.
    LoseAnswerTwice,
    /// The same, and so many searches do not see it yet.
    TakeLate(u32),
    /// It never got it, and nobody knows.
    LoseMessage,
    Refuse,
    TooLarge,
    Fail(ErrorKind),
}

/// What a folder is known by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FolderIds {
    /// Each has an id that no other ever had.
    New,
    /// By its name: a new one of that name is the same to it.
    Names,
}

/// What it says of an id that it has nothing under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MailIds {
    /// The message is gone.
    Lasting,
    /// Nothing, when it has the message: it gives them new ids.
    Changing,
    /// The same, and it has given all of them new ids, as after a new `UIDVALIDITY`.
    Renumbered,
}

#[derive(Debug, Clone)]
pub(super) struct Mail {
    pub(super) id: String,
    pub(super) number: Option<String>,
    pub(super) date: Timestamp,
    pub(super) sha256: [u8; 32],
    pub(super) labels: Vec<String>,
    pub(super) flagged: bool,
    pub(super) answered: bool,
    /// So many searches do not see it yet.
    pub(super) hidden: u32,
}

#[derive(Debug, Clone)]
pub(super) struct Folder {
    pub(super) id: String,
    pub(super) parent: Option<String>,
    pub(super) name: String,
    pub(super) mails: Vec<Mail>,
}

pub(super) struct State {
    pub(super) facts: PutFacts,
    pub(super) labels_are_folders: bool,
    pub(super) has_own_ids: bool,
    pub(super) folder_ids: FolderIds,
    pub(super) folders: Vec<Folder>,
    /// What happens to the next messages; then all are taken.
    pub(super) plans: VecDeque<Plan>,
    pub(super) always: Plan,
    pub(super) mail_ids: MailIds,
    /// What the next call of a name fails with.
    pub(super) faults: HashMap<&'static str, VecDeque<Fault>>,
    /// So many searches do not see what is new.
    pub(super) lag: u32,
    /// Names it does not take.
    pub(super) bad_names: Vec<&'static str>,
    /// How often something was sent to it.
    pub(super) puts: usize,
    /// How often it is counted less than there is.
    pub(super) miscounts: u32,
    /// The bins it was given.
    pub(super) bins: Vec<Option<String>>,
    /// Nothing is taken before this is false.
    pub(super) is_held: bool,
    last: u32,
    steps: u32,
    ends_at: Option<u32>,
}

#[derive(Clone)]
pub(super) struct Server {
    state: Arc<Mutex<State>>,
    pub(super) ended: Arc<Notify>,
    /// Somebody sends something.
    pub(super) reached: Arc<Notify>,
}

impl Default for Server {
    fn default() -> Self {
        let state = State {
            facts: PutFacts {
                largest: Some(100_000_000),
                a_day: None,
                separator: Some('/'),
                senders: 2,
                search_lags: false,
                names_messages: true,
                can_delete: true,
                keeps_labels: true,
                date_from_header: false,
            },
            labels_are_folders: false,
            has_own_ids: false,
            folder_ids: FolderIds::New,
            folders: Vec::new(),
            plans: VecDeque::new(),
            always: Plan::Take,
            mail_ids: MailIds::Changing,
            faults: HashMap::new(),
            lag: 0,
            bad_names: Vec::new(),
            puts: 0,
            miscounts: 0,
            bins: Vec::new(),
            is_held: false,
            last: 0,
            steps: 0,
            ends_at: None,
        };
        Self {
            state: Arc::new(Mutex::new(state)),
            ended: Arc::default(),
            reached: Arc::default(),
        }
    }
}

impl State {
    fn new_id(&mut self, what: &str) -> String {
        self.last += 1;
        format!("{what}{}", self.last)
    }

    fn path(&self, folder: &Folder) -> String {
        let above = folder.parent.as_ref();
        let above = above.and_then(|id| self.folders.iter().find(|own| own.id == *id));
        match above {
            Some(above) => format!("{}/{}", self.path(above), folder.name),
            None => folder.name.clone(),
        }
    }

    fn as_put(&self, folder: &Folder) -> PutFolder {
        PutFolder {
            server_id: folder.id.parse().unwrap(),
            path: Some(self.path(folder)),
        }
    }

    fn folder(&mut self, folder: &PutFolder) -> Done<&mut Folder> {
        let own = |own: &&mut Folder| own.id == folder.server_id.as_str();
        let found = self.folders.iter_mut().find(own);
        found.ok_or(ErrorKind::NotFound.into())
    }

    /// Each folder's path, and the numbers of its messages in the order of the numbers.
    pub(super) fn all(&self) -> Vec<(String, Vec<String>)> {
        let mut all: Vec<_> = self
            .folders
            .iter()
            .map(|folder| {
                let mails = folder.mails.iter();
                let mut mails: Vec<_> = mails.filter_map(|mail| mail.number.clone()).collect();
                mails.sort();
                (self.path(folder), mails)
            })
            .collect();
        all.sort();
        all
    }

    pub(super) fn add_folder(&mut self, name: &str) -> String {
        let id = self.new_id("folder");
        self.folders.push(Folder {
            id: id.clone(),
            parent: None,
            name: name.to_owned(),
            mails: Vec::new(),
        });
        id
    }

    pub(super) fn fail(&mut self, what: &'static str, kind: ErrorKind) {
        self.faults.entry(what).or_default().push_back(kind.into());
    }
}

impl Server {
    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// It does not answer any more from the step with this number on.
    pub(super) fn end_at(&self, step: Option<u32>) {
        let mut state = self.state();
        state.steps = 0;
        state.ends_at = step;
    }

    /// Before something is done, and after it.
    async fn step(&self) {
        let is_over = {
            let mut state = self.state();
            state.steps += 1;
            state.ends_at.is_some_and(|at| state.steps >= at)
        };
        if is_over {
            self.ended.notify_one();
            std::future::pending::<()>().await;
        }
    }

    async fn call<T>(
        &self,
        name: &'static str,
        done: impl FnOnce(&mut State) -> Done<T>,
    ) -> Done<T> {
        self.step().await;
        let done = {
            let mut state = self.state();
            let fault = state.faults.get_mut(name).and_then(VecDeque::pop_front);
            match fault {
                Some(fault) => Err(fault),
                None => done(&mut state),
            }
        };
        self.step().await;
        done
    }
}

fn is_it(mail: &Mail, message: &OldMessage<'_>) -> bool {
    mail.number.as_deref() == Some(message.internet_id.as_str()) && mail.sha256 == *message.sha256
}

impl Way for Server {
    fn labels_are_folders(&self) -> bool {
        self.state().labels_are_folders
    }

    fn has_own_ids(&self) -> bool {
        self.state().has_own_ids
    }

    async fn facts(&self, folder: Option<&PutFolder>) -> Done<PutFacts> {
        self.call("facts", |state| {
            // Only a folder can say it.
            let keeps_labels = state.facts.keeps_labels && folder.is_some();
            Ok(PutFacts {
                keeps_labels,
                ..state.facts
            })
        })
        .await
    }

    async fn make_folder(&self, parent: Option<&PutFolder>, name: &FolderName) -> Done<FolderMade> {
        self.call("make_folder", |state| {
            if let Some(parent) = parent {
                state.folder(parent)?;
            }
            if state.bad_names.contains(&name.as_str()) {
                return Ok(FolderMade::Refused(None));
            }
            let parent = parent.map(|parent| parent.server_id.as_str().to_owned());
            let is_same = |own: &&Folder| own.parent == parent && own.name == name.as_str();
            if let Some(own) = state.folders.iter().find(is_same) {
                return Ok(FolderMade::WasThere(state.as_put(own)));
            }
            let id = if state.folder_ids == FolderIds::Names {
                name.as_str().replace(' ', "-")
            } else {
                state.new_id("folder")
            };
            let folder = Folder {
                id,
                parent,
                name: name.as_str().to_owned(),
                mails: Vec::new(),
            };
            let made = state.as_put(&folder);
            state.folders.push(folder);
            Ok(FolderMade::Made(made))
        })
        .await
    }

    async fn find_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Done<Option<PutFolder>> {
        self.call("find_folder", |state| {
            let parent = parent.map(|parent| parent.server_id.as_str().to_owned());
            let is_same = |own: &&Folder| own.parent == parent && own.name == name.as_str();
            let found = state.folders.iter().find(is_same);
            Ok(found.map(|own| state.as_put(own)))
        })
        .await
    }

    async fn put(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut tokio::fs::File,
    ) -> Done<PutEnd> {
        // What is sent is what was hashed.
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0)).await.unwrap();
        file.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(<[u8; 32]>::from(Sha256::digest(&bytes)), *message.sha256);
        assert_eq!(bytes.len() as u64, message.size);
        assert!(message.read, "old mail is not news");
        self.reached.notify_one();
        while self.state().is_held {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        self.call("put", |state| {
            state.puts += 1;
            let plan = state.plans.pop_front().unwrap_or(state.always);
            match plan {
                Plan::LoseMessage => return Err(ErrorKind::OutcomeUnknown.into()),
                Plan::Refuse => return Ok(PutEnd::Refused(PutRefusal::NotTaken, None)),
                Plan::TooLarge => return Ok(PutEnd::Refused(PutRefusal::TooLarge, None)),
                Plan::Fail(kind) => return Err(kind.into()),
                Plan::Take
                | Plan::TakeSilently
                | Plan::LoseAnswer
                | Plan::LoseAnswerTwice
                | Plan::TakeLate(_) => {}
            }
            let id = state.new_id("mail");
            let mail = Mail {
                id: id.clone(),
                number: Some(message.internet_id.as_str().to_owned()),
                date: message.date,
                sha256: *message.sha256,
                labels: message
                    .labels
                    .iter()
                    .map(|own| own.as_str().to_owned())
                    .collect(),
                flagged: message.flagged,
                answered: message.answered,
                hidden: match plan {
                    Plan::TakeLate(hidden) => hidden,
                    _ => state.lag,
                },
            };
            if plan == Plan::LoseAnswerTwice {
                let twin = Mail {
                    id: state.new_id("mail"),
                    ..mail.clone()
                };
                state.folder(folder)?.mails.push(twin);
            }
            state.folder(folder)?.mails.push(mail);
            match plan {
                Plan::LoseAnswer | Plan::LoseAnswerTwice | Plan::TakeLate(_) => {
                    Err(ErrorKind::OutcomeUnknown.into())
                }
                Plan::TakeSilently => Ok(PutEnd::Put(None)),
                _ => Ok(PutEnd::Put(Some(id.parse().unwrap()))),
            }
        })
        .await
    }

    async fn find(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        known: &[ServerId],
    ) -> Done<Found> {
        self.call("find", |state| {
            let lags = state.facts.search_lags;
            let is_known = |mail: &Mail| known.iter().any(|id| id.as_str() == mail.id);
            let (mut found, mut is_other) = (Vec::new(), false);
            for mail in &mut state.folder(folder)?.mails {
                if mail.number.as_deref() != Some(message.internet_id.as_str()) || is_known(mail) {
                    continue;
                }
                if mail.hidden > 0 {
                    mail.hidden -= 1;
                } else if is_it(mail, &message) {
                    found.push(mail.id.parse().unwrap());
                } else {
                    is_other = true;
                }
            }
            Ok(match (found.is_empty(), is_other) {
                (false, _) => Found::There(found),
                (true, true) => Found::Unsure,
                (true, false) if lags => Found::NotYet,
                (true, false) => Found::Nothing,
            })
        })
        .await
    }

    async fn look(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Done<Vec<Look>> {
        self.call("look", |state| {
            let ids = state.mail_ids;
            let own = state.folder(folder)?;
            let look = |(id, message): &(ServerId, OldMessage<'_>)| {
                let Some(mail) = own.mails.iter().find(|mail| mail.id == id.as_str()) else {
                    // It gave the messages new ids.
                    let is_there = ids != MailIds::Lasting
                        && own.mails.iter().any(|mail| is_it(mail, message));
                    return if is_there {
                        Look::CannotTell
                    } else {
                        Look::Gone
                    };
                };
                let mut lost = Vec::new();
                if mail.date != message.date {
                    lost.push(PutLoss::Date(Some(mail.date)));
                }
                if mail.flagged != message.flagged {
                    lost.push(PutLoss::Flag);
                }
                let missing = message.labels.iter();
                let missing =
                    missing.filter(|own| !mail.labels.iter().any(|label| label == own.as_str()));
                let missing: Vec<_> = missing.cloned().collect();
                if !missing.is_empty() {
                    lost.push(PutLoss::Labels(missing));
                }
                Look::There(lost)
            };
            Ok(messages.iter().map(look).collect())
        })
        .await
    }

    async fn list(&self, folder: &PutFolder, after: Option<&str>) -> Done<KnownPage> {
        self.call("list", |state| {
            // One on a page.
            let at: usize = after.map_or(0, |after| after.parse().unwrap());
            let mails = &state.folder(folder)?.mails;
            let messages = mails.iter().skip(at).take(1).map(|mail| Known {
                server_id: mail.id.parse().unwrap(),
                internet_id: mail.number.as_deref().and_then(InternetId::new),
                date: mail.date,
                size: None,
            });
            Ok(KnownPage {
                messages: messages.collect(),
                next: (at + 1 < mails.len()).then(|| (at + 1).to_string()),
            })
        })
        .await
    }

    async fn count(&self, folder: &PutFolder) -> Done<u64> {
        self.call("count", |state| {
            let count = state.folder(folder)?.mails.len() as u64;
            let is_wrong = state.miscounts > 0;
            state.miscounts = state.miscounts.saturating_sub(1);
            Ok(count - u64::from(is_wrong))
        })
        .await
    }

    async fn remove(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
        bin: Option<&ServerId>,
    ) -> Done<Vec<Removed>> {
        self.call("remove", |state| {
            state.bins.push(bin.map(|bin| bin.as_str().to_owned()));
            let can = state.facts.can_delete || bin.is_some();
            let is_renumbered = state.mail_ids == MailIds::Renumbered;
            let id = folder.server_id.as_str();
            let others = state.folders.iter().filter(|own| own.id != id);
            let others: Vec<_> = others
                .flat_map(|own| own.mails.iter().map(|mail| mail.id.clone()))
                .collect();
            let own = state.folder(folder)?;
            let remove = |(id, given): &(ServerId, OldMessage<'_>)| {
                assert!(given.came_in.is_some(), "an answer is known by its time");
                if !can {
                    return Removed::Failed;
                }
                let is_theirs = |mail: &&Mail| {
                    let is_given =
                        |label: &String| given.labels.iter().any(|one| one.as_str() == label);
                    mail.id == id.as_str()
                        && (mail.flagged && !given.flagged
                            || mail.answered && !given.answered
                            || !mail.labels.iter().all(is_given))
                };
                if own.mails.iter().any(|mail| is_theirs(&mail)) {
                    return Removed::Changed;
                }
                let before = own.mails.len();
                own.mails.retain(|mail| mail.id != id.as_str());
                if own.mails.len() == before && is_renumbered {
                    Removed::Left
                } else if others.iter().any(|other| other == id.as_str()) {
                    Removed::Moved
                } else {
                    Removed::Gone
                }
            };
            Ok(messages.iter().map(remove).collect())
        })
        .await
    }

    async fn remove_folder_if_empty(&self, folder: &PutFolder) -> Done<bool> {
        self.call("remove_folder", |state| {
            let id = folder.server_id.as_str();
            let is_empty = state.folder(folder)?.mails.is_empty()
                && !(state.folders.iter()).any(|own| own.parent.as_deref() == Some(id));
            if is_empty {
                state.folders.retain(|own| own.id != id);
            }
            Ok(is_empty)
        })
        .await
    }
}
