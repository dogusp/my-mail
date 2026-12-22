//! A mailbox made up for the tests, and random histories against it: actions, undo, pages of the
//! sync, changes by another device, lost and refused requests, restarts. Whatever happened, in the
//! end both sides agree, what the user did last holds, and nothing was destroyed that nobody
//! confirmed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use my_mail_model::{Classification, DeltaCursor, FlagStatus, FolderRole, ListScope, RemoteFolder};
use proptest::prelude::*;

use super::*;
use crate::folders::{self, FolderChange, FolderPage};
use crate::messages::{self, MessageChange, MessagePage};
use crate::testing::{add_account, database, path, remote_folder, remote_message};

/// A message as a side has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mail {
    folder: String,
    read: bool,
    flag: FlagStatus,
    focus: Classification,
    categories: BTreeSet<String>,
}

/// How a request goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Done,
    /// It was done, and nobody heard.
    AnswerLost,
    /// It never arrived.
    RequestLost,
    Refused,
    Failing,
}

struct World {
    connection: Connection,
    account: AccountId,
    /// The server: folders (name and parent) and messages.
    folders: BTreeMap<String, (String, Option<String>, FolderRole)>,
    mails: BTreeMap<String, Mail>,
    /// What the delta of each folder has told so far.
    told: HashMap<String, BTreeMap<String, (u32, Mail)>>,
    /// How a page or an answer last had each message, whatever the server forgot since.
    last_said: HashMap<String, Mail>,
    /// How often each message was changed or moved on the server: its delta tells of every time.
    versions: HashMap<String, u32>,
    now: Timestamp,
    made: u32,
    /// What the user set last and nobody contradicted, by message and field.
    expected: HashMap<(String, Field), String>,
    /// Messages somebody confirmed to delete, or another device destroyed.
    may_be_gone: BTreeSet<String>,
}

const MAILS: u8 = 5;
/// The category only another device gives.
const ELSEWHERE: &str = "Green";

impl World {
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let mut folders = BTreeMap::new();
        for (id, role) in [
            ("inbox", FolderRole::Inbox),
            ("trash", FolderRole::DeletedItems),
            ("junk", FolderRole::JunkEmail),
            ("work", FolderRole::Regular),
        ] {
            folders.insert(id.to_owned(), (id.to_owned(), Some("top".to_owned()), role));
        }
        let mails = (0..MAILS)
            .map(|number| {
                let mail = Mail {
                    folder: if number < 3 { "inbox" } else { "work" }.to_owned(),
                    read: number % 2 == 0,
                    flag: FlagStatus::NotFlagged,
                    focus: Classification::Focused,
                    categories: BTreeSet::new(),
                };
                (format!("m{number}"), mail)
            })
            .collect();
        let mut world = Self {
            connection,
            account,
            folders,
            mails,
            told: HashMap::new(),
            last_said: HashMap::new(),
            versions: HashMap::new(),
            now: Timestamp::from_unix_millis(1_000_000_000_000),
            made: 0,
            expected: HashMap::new(),
            may_be_gone: BTreeSet::new(),
        };
        world.sync_everything();
        world
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn sync_folders(&mut self) {
        let changes = self
            .folders
            .keys()
            .map(|id| FolderChange::Upsert(self.remote(id)))
            .collect();
        let page = FolderPage {
            changes,
            cursor: DeltaCursor::Done("folders".parse().unwrap()),
        };
        folders::apply(&mut self.connection, path(), self.account, page, self.now).unwrap();
    }

    fn remote(&self, id: &str) -> RemoteFolder {
        let (name, parent, role) = &self.folders[id];
        RemoteFolder {
            name: FolderName::new(name),
            parent: parent.as_ref().map(|parent| parent.parse().unwrap()),
            total: 1,
            ..remote_folder(id, *role)
        }
    }

    fn message(id: &str, mail: &Mail) -> RemoteMessage {
        let mut message = remote_message(id, 1_000);
        message.read = mail.read;
        message.flag = mail.flag;
        message.classification = mail.focus;
        message.categories = mail
            .categories
            .iter()
            .filter_map(|name| CategoryName::new(name))
            .collect();
        message
    }

    /// One page of a folder's delta, with at most `size` of what is new. Answers whether that was
    /// all.
    fn sync_folder(&mut self, folder: &str, size: usize) -> bool {
        let Some(id) = self.db(|db| {
            db.first(
                "SELECT id FROM folders WHERE server_id = ?1",
                [folder],
                |row| row.get::<_, i64>(0),
            )
        }) else {
            return true;
        };
        let told = self.told.entry(folder.to_owned()).or_default();
        let mut news = Vec::new();
        for (id, mail) in &self.mails {
            let now = (self.versions.get(id).copied().unwrap_or(0), mail.clone());
            if mail.folder == folder && told.get(id) != Some(&now) {
                news.push((id.clone(), Some(now)));
            }
        }
        for id in told.keys() {
            if self.mails.get(id).is_none_or(|mail| mail.folder != folder) {
                news.push((id.clone(), None));
            }
        }
        let whole = news.len() <= size;
        news.truncate(size);
        let mut changes = Vec::new();
        for (id, mail) in news {
            if let Some(mail) = mail {
                changes.push(MessageChange::Upsert(Self::message(&id, &mail.1)));
                self.last_said.insert(id.clone(), mail.1.clone());
                told.insert(id, mail);
            } else {
                told.remove(&id);
                changes.push(MessageChange::Remove(id.parse().unwrap()));
            }
        }
        let link = "messages".parse().unwrap();
        let page = MessagePage {
            changes,
            cursor: if whole {
                DeltaCursor::Done(link)
            } else {
                DeltaCursor::Next(link)
            },
        };
        let folder = FolderId::from_raw(id).unwrap();
        messages::apply(&mut self.connection, path(), folder, page, self.now).unwrap();
        whole
    }

    fn sync_everything(&mut self) {
        self.sync_folders();
        for folder in self.folders.keys().cloned().collect::<Vec<_>>() {
            assert!(self.sync_folder(&folder, usize::MAX));
        }
    }

    /// The server forgets where this computer was: the folder is read again from the start.
    fn restart(&mut self, folder: &str) {
        let id = self.db(|db| {
            db.first(
                "SELECT id FROM folders WHERE server_id = ?1",
                [folder],
                |row| row.get::<_, i64>(0),
            )
        });
        if let Some(id) = id.and_then(FolderId::from_raw) {
            messages::restart_sync(&mut self.connection, path(), id).unwrap();
            self.told.remove(folder);
        }
    }

    fn local(&mut self) -> BTreeMap<String, Mail> {
        self.db(|db| {
            let rows = db.all(
                "SELECT m.id, m.server_id, f.server_id FROM messages AS m \
                 JOIN folders AS f ON f.id = m.folder_id",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )?;
            let mut local = BTreeMap::new();
            for (id, server_id, folder) in rows {
                let state = overlay::shown(db, id)?.unwrap();
                let mail = Mail {
                    folder,
                    read: state.read,
                    flag: state.flag.status().unwrap(),
                    focus: Value::classification(state.focus).unwrap(),
                    categories: state.categories.into_iter().collect(),
                };
                local.insert(server_id, mail);
            }
            Ok(local)
        })
    }

    /// The names of the folders here: a new one gets its id later, but keeps its name.
    fn names(&mut self) -> HashMap<String, String> {
        self.db(|db| {
            db.all("SELECT server_id, name FROM folders", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
        })
        .into_iter()
        .collect()
    }

    fn field(names: &HashMap<String, String>, mail: &Mail, field: Field) -> String {
        match field {
            Field::Read => mail.read.to_string(),
            Field::Flag => format!("{:?}", mail.flag),
            Field::Focus => format!("{:?}", mail.focus),
            // Another device's category stays beside what the user gives and takes here.
            Field::Categories => {
                let ours = |name: &&String| *name != ELSEWHERE;
                format!(
                    "{:?}",
                    mail.categories.iter().filter(ours).collect::<Vec<_>>()
                )
            }
            _ => names[&mail.folder].clone(),
        }
    }

    /// What the user did stays shown, whatever pages come in.
    fn check_expected(&mut self) {
        let (local, names) = (self.local(), self.names());
        for ((id, field), value) in &self.expected {
            if let Some(mail) = local.get(id) {
                assert_eq!(&Self::field(&names, mail, *field), value, "{id} {field:?}");
            }
        }
    }

    fn act(&mut self, chosen: &[u8], action: &MailAction) {
        let now = self.now;
        let before = self.local();
        let names_before = self.names();
        let ids: Vec<(MessageId, String)> = chosen
            .iter()
            .filter_map(|number| {
                let server = format!("m{number}");
                let account = self.account.to_string();
                let id = self.db(|db| overlay::find(db, &account, &server))?;
                Some((MessageId::from_raw(id).unwrap(), server))
            })
            .collect();
        let chosen = Chosen::Messages(ids.iter().map(|(id, _)| *id).collect());
        let acted = self.db(|db| act(db, &chosen, action, now));
        if let Some(deletion) = acted.ask {
            for (_, server) in &ids {
                self.may_be_gone.insert(server.clone());
                self.expected.retain(|(id, _), _| id != server);
            }
            self.db(|db| delete_forever(db, &deletion));
            let left = self.local();
            assert!(ids.iter().all(|(_, server)| !left.contains_key(server)));
            return;
        }
        let (after, names) = (self.local(), self.names());
        assert_eq!(
            before.keys().collect::<Vec<_>>(),
            after.keys().collect::<Vec<_>>(),
            "an action that can be undone never takes a message away"
        );
        for (_, server) in &ids {
            for field in [
                Field::Read,
                Field::Flag,
                Field::Focus,
                Field::Categories,
                Field::Place,
            ] {
                let value = Self::field(&names, &after[server], field);
                if value == Self::field(&names_before, &before[server], field) {
                    continue;
                }
                // Back to what the server last said is no change at all: whatever another device
                // did meanwhile holds then.
                let taken_back = self
                    .last_said
                    .get(server)
                    .is_some_and(|mail| Self::field(&names, mail, field) == value);
                if taken_back {
                    self.expected.remove(&(server.clone(), field));
                } else {
                    self.expected.insert((server.clone(), field), value);
                }
            }
        }
    }

    /// Does one piece of work, which goes as `fate` says. Answers whether there was any.
    fn work(&mut self, fate: Fate) -> bool {
        let (account, now) = (self.account, self.now);
        let key = account.to_string();
        let Some(work) = self.db(|db| queue::next(db, &key, now)) else {
            return false;
        };
        let arrives = !matches!(fate, Fate::RequestLost);
        let answered = !matches!(fate, Fate::RequestLost | Fate::AnswerLost);
        match work {
            Work::Ask(ids) => {
                for id in ids {
                    if !answered {
                        continue;
                    }
                    let answer = self.look(&id);
                    if let Some(mail) = self.mails.get(id.as_str()) {
                        self.last_said.insert(id.as_str().to_owned(), mail.clone());
                    }
                    self.db(|db| {
                        queue::learn(db, account, &id, &answer, now, &mut Touched::default())
                    });
                }
            }
            Work::Messages(work) => {
                let mut report = Vec::new();
                for one in work {
                    let mut outcomes = Vec::new();
                    for send in &one.sends {
                        outcomes.push(self.send(&one.server_id, send, fate, arrives));
                    }
                    if answered
                        && outcomes.contains(&Sent::Done)
                        && let Some(mail) = self.mails.get(one.server_id.as_str())
                    {
                        self.last_said
                            .insert(one.server_id.as_str().to_owned(), mail.clone());
                    }
                    report.push((one, outcomes));
                }
                if answered {
                    self.db(|db| queue::sent(db, &report, now, &mut Touched::default()));
                }
            }
            Work::Deletions(work) => {
                for one in work {
                    let there = self.look(&one.server_id);
                    let result = match &there {
                        Answer::Gone => DeletionResult::Gone,
                        Answer::There(_, folder)
                            if one.folders.iter().all(|seen| seen.folder != *folder) =>
                        {
                            DeletionResult::MovedElsewhere(there)
                        }
                        Answer::There(..) if fate == Fate::Refused => {
                            DeletionResult::Refused(FailureReason::NotAllowed, None, there)
                        }
                        Answer::There(..) if fate == Fate::Failing => {
                            DeletionResult::Failing(Some(there))
                        }
                        Answer::There(..) => {
                            if arrives {
                                let id = one.server_id.as_str();
                                assert!(self.may_be_gone.contains(id), "{id} was not confirmed");
                                self.mails.remove(id);
                            }
                            DeletionResult::Gone
                        }
                    };
                    if answered {
                        self.db(|db| {
                            let touched = &mut Touched::default();
                            queue::deleted(db, account, &one.server_id, &result, now, touched)
                        });
                    }
                }
            }
            Work::Folder(work) => {
                let result = self.folder(&work, fate, arrives);
                if answered {
                    self.db(|db| {
                        let touched = &mut Touched::default();
                        organise::folder_done(db, work.folder, result, now, touched)
                    });
                }
            }
            Work::Category(_) | Work::Sender(_) => unreachable!("not in these histories"),
        }
        true
    }

    fn look(&self, id: &my_mail_model::ServerId) -> Answer {
        self.mails.get(id.as_str()).map_or(Answer::Gone, |mail| {
            Answer::There(
                Box::new(Self::message(id.as_str(), mail)),
                mail.folder.parse().unwrap(),
            )
        })
    }

    fn send(
        &mut self,
        id: &my_mail_model::ServerId,
        send: &Send,
        fate: Fate,
        arrives: bool,
    ) -> Sent {
        if fate == Fate::Failing {
            return Sent::Failing;
        }
        if fate == Fate::Refused {
            self.expected.retain(|(mail, _), _| mail != id.as_str());
            return Sent::Refused(FailureReason::NotAllowed, None);
        }
        if let Send::Move { server_id, .. } = send {
            assert!(self.folders.contains_key(server_id.as_str()));
        }
        let Some(mail) = self.mails.get_mut(id.as_str()) else {
            return Sent::Unknown;
        };
        if arrives {
            *self.versions.entry(id.as_str().to_owned()).or_default() += 1;
            match send {
                Send::Read(read) => mail.read = *read,
                Send::Flag { status, .. } => mail.flag = *status,
                Send::Focus(to) => mail.focus = *to,
                Send::Categories(names) => {
                    mail.categories = names.iter().map(|name| name.as_str().to_owned()).collect();
                }
                Send::Move { server_id, .. } => mail.folder = server_id.as_str().to_owned(),
            }
        }
        Sent::Done
    }

    fn folder(&mut self, work: &FolderWork, fate: Fate, arrives: bool) -> FolderResult {
        let FolderTask::Create { parent, name } = &work.task else {
            unreachable!("not in these histories");
        };
        match fate {
            Fate::Failing => return FolderResult::Failing,
            Fate::Refused => {
                self.expected.retain(|(_, field), _| *field != Field::Place);
                return FolderResult::Refused(FailureReason::NotAllowed, None);
            }
            _ => {}
        }
        let parent = parent.as_ref().map(|id| id.as_str().to_owned());
        let there = self
            .folders
            .iter()
            .find(|(_, (known, place, _))| known == name.as_str() && *place == parent)
            .map(|(id, _)| id.clone());
        let id = there.unwrap_or_else(|| {
            self.made += 1;
            let id = format!("made{}", self.made);
            if arrives {
                self.folders.insert(
                    id.clone(),
                    (name.as_str().to_owned(), parent, FolderRole::Regular),
                );
            }
            id
        });
        if arrives {
            FolderResult::Now(self.remote(&id))
        } else {
            FolderResult::Failing
        }
    }

    fn wait(&mut self, millis: i64) {
        self.now = Timestamp::from_unix_millis(self.now.unix_millis() + millis);
    }

    /// Everything goes well from here on; in the end both sides are the same.
    fn settle(&mut self) {
        for _ in 0..12 {
            for _ in 0..100 {
                if !self.work(Fate::Done) {
                    break;
                }
                self.check_expected();
            }
            self.sync_everything();
            self.check_expected();
            self.wait(3_600_000);
        }
        let folders: BTreeSet<String> = self
            .mails
            .values()
            .map(|mail| mail.folder.clone())
            .collect();
        for folder in folders {
            assert!(self.folders.contains_key(&folder));
        }
        assert_eq!(self.local(), self.mails);
        let names = self.names();
        for ((id, field), value) in &self.expected {
            if let Some(mail) = self.mails.get(id) {
                assert_eq!(&Self::field(&names, mail, *field), value, "{id} {field:?}");
            }
        }
        for number in 0..MAILS {
            let id = format!("m{number}");
            assert!(self.mails.contains_key(&id) || self.may_be_gone.contains(&id));
        }
        for table in [
            "message_shadows",
            "message_changes",
            "message_deletions",
            "folder_changes",
        ] {
            let left = self.db(|db| db.count(&format!("SELECT count(*) FROM {table}"), []));
            assert_eq!(left, 0, "{table}");
        }
        assert_eq!(self.db(steps::waiting), 0);
    }
}

#[derive(Debug, Clone)]
enum Event {
    Act(Vec<u8>, MailAction),
    MoveToWork(Vec<u8>),
    Undo,
    Work(Fate),
    Page(u8, usize),
    Folders,
    Restart(u8),
    /// Another device: a message is moved, read, or destroyed.
    Elsewhere(u8, u8),
    Wait,
    NewRun,
}

fn event() -> impl Strategy<Value = Event> {
    let chosen = proptest::collection::vec(0..MAILS, 1..4);
    let name = |name: &str| CategoryName::new(name).unwrap();
    let action = prop_oneof![
        1 => any::<bool>().prop_map(MailAction::Read),
        1 => Just(MailAction::Flag(my_mail_model::FlagChange::Set)),
        1 => Just(MailAction::Flag(my_mail_model::FlagChange::Clear)),
        1 => Just(MailAction::Flag(my_mail_model::FlagChange::Complete)),
        1 => Just(MailAction::Categories {
            add: vec![name("Red")],
            remove: vec![name("Blue")]
        }),
        1 => Just(MailAction::Categories {
            add: vec![name("Blue")],
            remove: vec![]
        }),
        1 => Just(MailAction::Focus(Classification::Other)),
        1 => Just(MailAction::Archive),
        3 => Just(MailAction::Delete),
        1 => Just(MailAction::DeleteForever),
        1 => Just(MailAction::Junk),
        1 => Just(MailAction::NotJunk),
        1 => Just(MailAction::Snooze(Timestamp::from_unix_millis(4_000_000_000_000))),
        1 => Just(MailAction::Unsnooze),
    ];
    let fate = prop_oneof![
        4 => Just(Fate::Done),
        2 => Just(Fate::AnswerLost),
        2 => Just(Fate::RequestLost),
        1 => Just(Fate::Refused),
        2 => Just(Fate::Failing),
    ];
    prop_oneof![
        5 => (chosen.clone(), action).prop_map(|(chosen, action)| Event::Act(chosen, action)),
        1 => chosen.prop_map(Event::MoveToWork),
        2 => Just(Event::Undo),
        6 => fate.prop_map(Event::Work),
        5 => (0_u8..8, 1_usize..4).prop_map(|(folder, size)| Event::Page(folder, size)),
        1 => Just(Event::Folders),
        1 => (0_u8..8).prop_map(Event::Restart),
        2 => (0..MAILS, 0_u8..6).prop_map(|(mail, what)| Event::Elsewhere(mail, what)),
        1 => Just(Event::Wait),
        1 => Just(Event::NewRun),
    ]
}

impl World {
    fn nth_folder(&self, number: u8) -> Option<String> {
        self.folders.keys().nth(usize::from(number)).cloned()
    }

    fn run(&mut self, event: Event) {
        match event {
            Event::Act(chosen, action) => self.act(&chosen, &action),
            Event::MoveToWork(chosen) => {
                let work = self.db(|db| {
                    db.first(
                        "SELECT id FROM folders WHERE server_id = 'work'",
                        [],
                        |row| row.get(0),
                    )
                });
                let work = work.and_then(FolderId::from_raw).unwrap();
                self.act(&chosen, &MailAction::MoveTo(work));
            }
            Event::Undo => {
                self.expected.clear();
                self.db(|db| undo(db, None));
            }
            Event::Work(fate) => {
                self.work(fate);
            }
            Event::Page(folder, size) => {
                if let Some(folder) = self.nth_folder(folder) {
                    self.sync_folder(&folder, size);
                }
            }
            Event::Folders => self.sync_folders(),
            Event::Restart(folder) => {
                if let Some(folder) = self.nth_folder(folder) {
                    self.restart(&folder);
                }
            }
            Event::Elsewhere(number, what) => {
                let id = format!("m{number}");
                if what == 0 {
                    self.mails.remove(&id);
                    self.may_be_gone.insert(id.clone());
                } else if let Some(mail) = self.mails.get_mut(&id) {
                    *self.versions.entry(id.clone()).or_default() += 1;
                    match what {
                        1 => mail.read = !mail.read,
                        2 => mail.folder = "trash".to_owned(),
                        3 => mail.folder = "work".to_owned(),
                        4 => {
                            mail.categories.insert(ELSEWHERE.to_owned());
                        }
                        _ => mail.folder = "inbox".to_owned(),
                    }
                }
                self.expected.retain(|(mail, _), _| *mail != id);
            }
            Event::Wait => self.wait(300_000),
            Event::NewRun => self.db(steps::new_run),
        }
        self.check_expected();
    }
}

proptest! {
    // A history takes long: a quarter of the usual number, which PROPTEST_CASES still scales.
    #![proptest_config(ProptestConfig {
        cases: (ProptestConfig::default().cases / 4).max(1),
        ..ProptestConfig::default()
    })]

    #[test]
    fn both_sides_agree_in_the_end(events in proptest::collection::vec(event(), 1..40)) {
        let mut world = World::new();
        for event in events {
            world.run(event);
        }
        world.settle();
    }
}

#[test]
fn the_flagged_list_and_the_inbox_can_be_marked_as_read() {
    let mut world = World::new();
    let now = world.now;
    let acted = world.db(|db| mark_all_read(db, ListScope::AllInboxes, now));
    assert_eq!(acted.done.unwrap().messages, 1);
    world.settle();
}

#[test]
fn a_message_deleted_elsewhere_between_an_answer_and_a_full_pass_goes() {
    let mut world = World::new();
    let work = world.folders.keys().position(|id| id == "work").unwrap();
    for event in [
        Event::Restart(u8::try_from(work).unwrap()),
        Event::Act(vec![3], MailAction::Read(true)),
        Event::Work(Fate::AnswerLost),
        Event::Work(Fate::Done),
        Event::Elsewhere(3, 0),
    ] {
        world.run(event);
    }
    world.settle();
}

#[test]
fn a_message_deleted_elsewhere_right_after_an_answer_placed_it_goes() {
    let mut world = World::new();
    world.act(&[0], &MailAction::Delete);
    // The move arrives and its answer is lost, so the server is asked where the message is.
    assert!(world.work(Fate::AnswerLost));
    assert!(world.work(Fate::Done));
    // It goes before a page of Deleted Items ever named it: no page will say that it went.
    world.run(Event::Elsewhere(0, 0));
    world.settle();
    assert!(!world.local().contains_key("m0"));
}
