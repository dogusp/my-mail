//! A mailbox made up for the tests, and random histories against it: actions, undo, pages of the
//! sync, changes by another device, lost and refused requests, restarts. Whatever happened, in the
//! end both sides agree, what the user did last holds, and nothing was destroyed that nobody
//! confirmed.
//!
//! A third of the histories are at a server of the other kind (IMAP): a message that is moved has another id there, and now and then
//! a folder is numbered anew. Messages are then known by who they are (`m0`), and `ids` has what the server calls them.
//!
//! Others are at a server with one cursor for the whole mailbox, where a pass from the start proves nothing gone; and at one that has
//! labels besides (Gmail): a message is in several places at once, the history tells of marks only, and a label that is renamed or deleted
//! is so on every message without a word about any of them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use my_mail_model::{
    Capabilities, Classification, DeltaCursor, FlagStatus, FolderRole, InternetId, ListScope,
    Marks, MessagePatch, Place, Places, RemoteFolder, Whereabouts,
};
use proptest::prelude::*;

use super::*;
use crate::folders::{self, FolderChange, FolderPage};
use crate::ids::{self, Renumbered};
use crate::mailbox_sync::{self, MailboxChange, MailboxPage};
use crate::messages::{self, MessageChange, MessagePage};
use crate::sync;
use crate::testing::{add_account, database, path, remote_folder, remote_message};

/// A message as a side has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mail {
    folder: String,
    /// Where there are labels; `folder` is the one that shows them.
    places: Option<Places>,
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
    /// The server has no time for it, and says when to come back.
    Busy,
}

/// What a server says that does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pretence {
    /// OK, and whoever asks for the message sees that it is not so.
    Ok,
    /// OK, and the client looked before it told.
    Seen,
    /// Nothing.
    Silence,
}

/// The kinds of server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Usual,
    /// A message that is moved has another id.
    NewIds,
    /// The mailbox is followed as a whole.
    OneCursor,
    /// The same, and it has labels.
    Labels,
}

/// Something that changed on the server.
#[derive(Debug, Clone)]
struct Happened {
    name: String,
    field: Field,
    /// Which places and categories were put on or taken off.
    places: Places,
    categories: BTreeSet<String>,
}

struct World {
    connection: Connection,
    account: AccountId,
    /// The server: folders (name and parent) and messages.
    folders: BTreeMap<String, (String, Option<String>, FolderRole)>,
    mails: BTreeMap<String, Mail>,
    /// What the delta of each folder has told so far.
    told: HashMap<String, BTreeMap<String, (u32, Mail)>>,
    /// What changed on the server, one after the other, and the messages when that was looked at last.
    log: Vec<Happened>,
    logged: BTreeMap<String, Mail>,
    /// How far in the log the cursor of each folder is: a page tells of a message that is stored only what changed since.
    at_cursor: HashMap<String, usize>,
    /// How a page or an answer last had each message, whatever the server forgot since.
    last_said: HashMap<String, Mail>,
    /// How often each message was changed or moved on the server: its delta tells of every time.
    versions: HashMap<String, u32>,
    now: Timestamp,
    made: u32,
    /// What the user set last and nobody contradicted, by message and field.
    expected: HashMap<(String, Field), String>,
    /// Where a message can be two rows for a while: whether it should have a category, for each the user gave or took. What the other row was
    /// given holds beside it, so the whole list says too much.
    wanted: HashMap<(String, String), bool>,
    /// Messages somebody confirmed to delete, or another device destroyed.
    may_be_gone: BTreeSet<String>,
    /// Whether a message gets another id when it is moved.
    renames: bool,
    /// Whether the mailbox has one cursor for all of it.
    has_one_cursor: bool,
    /// The labels of the user by their ids, where there are any.
    labels: Option<BTreeMap<String, String>>,
    /// The names that the label only other devices give has got since.
    theirs_now: BTreeSet<String>,
    /// What the server calls each message now, and which message each id ever was.
    ids: HashMap<String, String>,
    was: HashMap<String, String>,
    /// The numbering of each folder, and the last number given.
    numbering: HashMap<String, u32>,
    last_number: u32,
    /// Messages the server never does anything to again, and what it says instead.
    stubborn: BTreeMap<String, Pretence>,
    /// Messages the server has no time for, whatever is asked about them, and whether it has none to make a folder.
    busy: BTreeSet<String>,
    is_busy_with_folders: bool,
    /// Where the server said it moved a message and did not: in the end it is there, or the user was told.
    promised: BTreeMap<String, String>,
    /// Those that nobody looked for since: they are shown there, whatever a page of the old folder says.
    awaited: BTreeMap<String, String>,
    /// Messages for which something was sent that did not arrive or was not done.
    tried_in_vain: BTreeSet<String>,
    /// Folders that were numbered anew since they were read last.
    renumbered: HashSet<String>,
    /// Messages whose id here can be an old one, as nobody told: moved by another device, or with an answer that was lost.
    lost_track: BTreeSet<String>,
    /// The ids of rows the user deleted when the server had the message under another one already.
    old_ids: BTreeSet<String>,
    /// Messages in a folder that was numbered anew, until the store was told of their new ids.
    not_found_yet: BTreeSet<String>,
    /// Messages the user confirmed to delete for good, unless something stood in the way.
    doomed: BTreeSet<String>,
    /// Messages of which a change was refused: they can stay in the Snoozed folder after their time, and the user hears of it.
    refused: BTreeSet<String>,
}

const MAILS: u8 = 5;
/// A snooze that ends while a history goes on, and one that outlasts it.
const SOON: Timestamp = Timestamp::from_unix_millis(1_000_000_600_000);
const LATE: Timestamp = Timestamp::from_unix_millis(4_000_000_000_000);
/// The category only another device gives.
const ELSEWHERE: &str = "Green";

fn internet_id(name: &str) -> InternetId {
    InternetId::new(&format!("<{name}@example.com>")).unwrap()
}

impl World {
    fn new(kind: Kind) -> Self {
        let renames = kind == Kind::NewIds;
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let has_labels = kind == Kind::Labels;
        let mut folders = BTreeMap::new();
        for (id, role) in [
            ("inbox", FolderRole::Inbox),
            ("trash", FolderRole::DeletedItems),
            ("junk", FolderRole::JunkEmail),
            if has_labels {
                ("work", FolderRole::Archive)
            } else {
                ("work", FolderRole::Regular)
            },
        ]
        .into_iter()
        .chain(has_labels.then_some(("sent", FolderRole::SentItems)))
        {
            folders.insert(id.to_owned(), (id.to_owned(), Some("top".to_owned()), role));
        }
        let mails = (0..MAILS)
            .map(|number| {
                let mail = Mail {
                    folder: if number < 3 { "inbox" } else { "work" }.to_owned(),
                    // The second was sent to oneself.
                    places: has_labels.then(|| match number {
                        1 => [Place::Inbox, Place::Sent].into_iter().collect(),
                        0 | 2 => Places::from_iter([Place::Inbox]),
                        _ => Places::default(),
                    }),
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
            log: Vec::new(),
            logged: BTreeMap::new(),
            at_cursor: HashMap::new(),
            last_said: HashMap::new(),
            versions: HashMap::new(),
            now: Timestamp::from_unix_millis(1_000_000_000_000),
            made: 0,
            expected: HashMap::new(),
            wanted: HashMap::new(),
            may_be_gone: BTreeSet::new(),
            renames,
            has_one_cursor: matches!(kind, Kind::OneCursor | Kind::Labels),
            labels: has_labels.then(|| {
                ["Red", "Blue", ELSEWHERE]
                    .into_iter()
                    .map(|name| (format!("label-{name}"), name.to_owned()))
                    .collect()
            }),
            theirs_now: BTreeSet::new(),
            ids: HashMap::new(),
            was: HashMap::new(),
            numbering: HashMap::new(),
            last_number: 0,
            stubborn: BTreeMap::new(),
            busy: BTreeSet::new(),
            is_busy_with_folders: false,
            promised: BTreeMap::new(),
            awaited: BTreeMap::new(),
            tried_in_vain: BTreeSet::new(),
            renumbered: HashSet::new(),
            lost_track: BTreeSet::new(),
            old_ids: BTreeSet::new(),
            not_found_yet: BTreeSet::new(),
            doomed: BTreeSet::new(),
            refused: BTreeSet::new(),
        };
        for number in 0..MAILS {
            let name = format!("m{number}");
            if renames {
                world.name_anew(&name);
            } else {
                world.ids.insert(name.clone(), name.clone());
                world.was.insert(name.clone(), name);
            }
        }
        if has_labels {
            world.db(|db| crate::providers::write_capabilities(db, account, &Capabilities::GMAIL));
        }
        world.sync_everything();
        world
    }

    /// Which place folder `id` shows; `None` is the archive.
    fn place_of(id: &str) -> Option<Place> {
        match id {
            "inbox" => Some(Place::Inbox),
            "trash" => Some(Place::Bin),
            "junk" => Some(Place::Spam),
            "sent" => Some(Place::Sent),
            "work" => None,
            _ => Some(Place::Snoozed),
        }
    }

    /// The folder that shows a message in `places`.
    fn folder_of(&self, places: Places) -> String {
        match places.shown_in() {
            Some(Place::Inbox) => "inbox".to_owned(),
            Some(Place::Bin) => "trash".to_owned(),
            Some(Place::Spam) => "junk".to_owned(),
            Some(Place::Sent) => "sent".to_owned(),
            None => "work".to_owned(),
            Some(Place::Snoozed) => self
                .folders
                .iter()
                .find(|(_, (name, ..))| name == "Snoozed")
                .map(|(id, _)| id.clone())
                .unwrap(),
            Some(Place::Drafts) => unreachable!("no drafts in these histories"),
        }
    }

    /// Moves `mail` into `folder`, as the server does.
    fn put_into(&self, mail: &mut Mail, folder: &str, exactly: Option<Places>) {
        folder.clone_into(&mut mail.folder);
        if let Some(places) = mail.places {
            let moved = exactly.map_or_else(
                || places.moved_into(Self::place_of(folder)),
                |exactly| {
                    let (on, off) = Places::of_return(exactly);
                    places.without(off).with(on)
                },
            );
            mail.places = Some(moved);
            mail.folder = self.folder_of(moved);
        }
    }

    fn whereabouts(mail: &Mail) -> Whereabouts {
        mail.places.map_or_else(
            || Whereabouts::Folder(mail.folder.parse().unwrap()),
            Whereabouts::Places,
        )
    }

    /// Everything `mail` is marked with, where there are labels.
    fn marks(mail: &Mail) -> Marks {
        Marks {
            places: mail.places.unwrap(),
            unread: !mail.read,
            flagged: mail.flag == FlagStatus::Flagged,
            categories: mail
                .categories
                .iter()
                .filter_map(|name| CategoryName::new(name))
                .collect(),
        }
    }

    /// Another device gives label number `which` another name, or deletes it. Nothing is said of the messages.
    fn relabel(&mut self, which: u8, to: Option<&str>) {
        let Some(labels) = &mut self.labels else {
            return;
        };
        let Some(id) = labels
            .keys()
            .nth(usize::from(which) % labels.len().max(1))
            .cloned()
        else {
            return;
        };
        if to.is_some_and(|to| labels.values().any(|name| name == to)) {
            return;
        }
        let old = labels.remove(&id).unwrap();
        if let Some(to) = to {
            labels.insert(id, to.to_owned());
        }
        let is_theirs = self.theirs_now.remove(&old) || old == ELSEWHERE;
        if let Some(to) = to.filter(|_| is_theirs) {
            self.theirs_now.insert(to.to_owned());
        }
        let told = self.told.values_mut().flat_map(|told| told.values_mut());
        for mail in self
            .mails
            .values_mut()
            .chain(self.logged.values_mut())
            .chain(self.last_said.values_mut())
            .chain(told.map(|(_, mail)| mail))
        {
            if mail.categories.remove(&old)
                && let Some(to) = to
            {
                mail.categories.insert(to.to_owned());
            }
        }
        // The history has the ids of labels, so it tells of them by the name they have now.
        for happened in &mut self.log {
            if happened.categories.remove(&old)
                && let Some(to) = to
            {
                happened.categories.insert(to.to_owned());
            }
        }
        self.expected
            .retain(|(_, field), _| *field != Field::Categories);
    }

    /// The list of labels is read.
    fn sync_labels(&mut self) {
        let Some(labels) = &self.labels else {
            return;
        };
        let list: Vec<organise::RemoteCategory> = labels
            .iter()
            .map(|(id, name)| organise::RemoteCategory {
                server_id: id.parse().unwrap(),
                name: CategoryName::new(name).unwrap(),
                colour: my_mail_model::CategoryColour::NONE,
            })
            .collect();
        let account = self.account.to_string();
        self.db(|db| organise::heard_categories(db, &account, &list));
        // What the user meant by the old name is the label with the new one.
        self.expected
            .retain(|(_, field), _| *field != Field::Categories);
    }

    /// The server gives message `name` a new id, by where it is.
    fn name_anew(&mut self, name: &str) -> String {
        let folder = &self.mails[name].folder;
        let numbering = self.numbering.get(folder).copied().unwrap_or(1);
        self.last_number += 1;
        let id = format!("{folder}.{numbering}.{}", self.last_number);
        self.ids.insert(name.to_owned(), id.clone());
        self.was.insert(id.clone(), name.to_owned());
        id
    }

    /// The server moves message `name`. Answers its new id, when it has one.
    fn moved(&mut self, name: &str, folder: &str, exactly: Option<Places>) -> Option<String> {
        let mut mail = self.mails.get(name)?.clone();
        let changes = mail.folder != folder;
        self.put_into(&mut mail, folder, exactly);
        self.mails.insert(name.to_owned(), mail);
        (changes && self.renames).then(|| self.name_anew(name))
    }

    /// The server numbers `folder` anew: every id in it is another one.
    fn renumber(&mut self, folder: &str) {
        if !self.renames {
            return;
        }
        *self.numbering.entry(folder.to_owned()).or_insert(1) += 1;
        let inside: Vec<String> = self
            .mails
            .iter()
            .filter(|(_, mail)| mail.folder == folder)
            .map(|(name, _)| name.clone())
            .collect();
        for name in inside {
            self.name_anew(&name);
            self.not_found_yet.insert(name);
        }
        self.renumbered.insert(folder.to_owned());
    }

    /// `folder` turns out to be numbered anew: what is stored of it is found again, `size` at a time. One at a time stands for being cut
    /// off after the first.
    fn find_again(&mut self, folder: &str, size: usize) {
        self.restart(folder);
        let Some(id) = self.folder_id(folder) else {
            return;
        };
        let found: Vec<Renumbered> = self
            .mails
            .iter()
            .filter(|(_, mail)| mail.folder == folder)
            .map(|(name, mail)| {
                let message = Self::message(&self.ids[name], mail);
                Renumbered {
                    server_id: message.server_id,
                    internet_id: internet_id(name),
                    received_at: message.received_at,
                    size: message.size.unwrap(),
                }
            })
            .collect();
        let numbering = format!("{folder}.{}.", self.numbering[folder]);
        for part in found.chunks(size.min(1000)) {
            self.db(|db| ids::match_renumbered(db, id, &numbering, part, &mut Touched::default()));
            for one in part {
                let name = self.was[one.server_id.as_str()].clone();
                self.not_found_yet.remove(&name);
                // One that was deleted for good while nobody knew where the server had it is not looked for in other folders: somebody can
                // have put it back there. Its deletion keeps the id that is no more.
                let left = self.db(|db| {
                    db.all(
                        "SELECT server_id FROM message_deletions WHERE was_in IS NULL",
                        [],
                        |row| row.get::<_, String>(0),
                    )
                });
                let current = one.server_id.as_str();
                let had = left
                    .into_iter()
                    .filter(|id| id != current && self.was[id] == name);
                self.old_ids.extend(had);
            }
            if size == 1 {
                return;
            }
        }
        // All of it was looked through: what waits under an older id is told.
        let waiting = |world: &mut Self| -> BTreeSet<String> {
            let ids = world.db(|db| {
                db.all("SELECT server_id FROM message_deletions", [], |row| {
                    row.get::<_, String>(0)
                })
            });
            ids.into_iter().collect()
        };
        let before = waiting(self);
        let every = format!("{folder}.");
        self.db(|db| ids::numbered_anew(db, id, &every, &numbering, &mut Touched::default()));
        for ended in before.difference(&waiting(self)) {
            assert!(ended.starts_with(&every) && !ended.starts_with(&numbering));
            let is_told = self.db(|db| {
                db.exists(
                    "SELECT 1 FROM step_changes WHERE server_id = ?1 AND failed = 'moved_elsewhere'",
                    [ended],
                )
            });
            assert!(is_told, "nobody hears that {ended} was not deleted");
            self.doomed.remove(&self.was[ended]);
        }
    }

    /// Whether `id` is of a numbering its folder has no more. Any other id a mail has no more is one it had before a move.
    fn is_of_an_older_numbering(&self, id: &str) -> bool {
        let mut parts = id.rsplitn(3, '.').skip(1);
        let (Some(numbering), Some(folder)) = (parts.next(), parts.next()) else {
            return false;
        };
        let now = self.numbering.get(folder).copied().unwrap_or(1);
        self.renames && numbering != now.to_string()
    }

    fn folder_id(&mut self, folder: &str) -> Option<FolderId> {
        self.db(|db| {
            db.first(
                "SELECT id FROM folders WHERE server_id = ?1",
                [folder],
                |row| row.get::<_, i64>(0),
            )
        })
        .and_then(FolderId::from_raw)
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

    /// Notes what changed on the server since the last time.
    fn note_changes(&mut self) {
        for (name, mail) in &self.mails {
            if let Some(before) = self.logged.get(name) {
                let changed = [
                    (
                        Field::Place,
                        before.folder != mail.folder || before.places != mail.places,
                    ),
                    (Field::Read, before.read != mail.read),
                    (Field::Flag, before.flag != mail.flag),
                    (Field::Focus, before.focus != mail.focus),
                    (Field::Categories, before.categories != mail.categories),
                ];
                let changed = changed.into_iter().filter(|(_, is)| *is);
                let places = |mail: &Mail| mail.places.unwrap_or_default();
                let (was, is) = (places(before), places(mail));
                self.log.extend(changed.map(|(field, _)| {
                    Happened {
                        name: name.clone(),
                        field,
                        places: was.without(is).with(is.without(was)),
                        categories: before
                            .categories
                            .symmetric_difference(&mail.categories)
                            .cloned()
                            .collect(),
                    }
                }));
            }
        }
        self.logged.clone_from(&self.mails);
    }

    /// What of message `name` changed since `cursor`, whether its folder did, and what the server has said of it with that.
    fn part(&self, name: &str, cursor: usize) -> (MessagePatch, bool, Mail) {
        let mail = &self.mails[name];
        let whole = Self::message(name, mail);
        let mut said = self.last_said.get(name).unwrap_or(mail).clone();
        let mut patch = MessagePatch::default();
        let mut has_moved = false;
        for happened in self.log[cursor..].iter().filter(|one| one.name == name) {
            match happened.field {
                Field::Read => patch.read = Some(whole.read),
                Field::Flag => patch.flag = Some(whole.flag),
                Field::Focus => patch.classification = Some(whole.classification),
                Field::Categories => patch.categories = Some(whole.categories.clone()),
                _ => has_moved = true,
            }
        }
        said.folder.clone_from(&mail.folder);
        said.read = patch.read.unwrap_or(said.read);
        said.flag = patch.flag.unwrap_or(said.flag);
        said.focus = patch.classification.unwrap_or(said.focus);
        if patch.categories.is_some() {
            said.categories.clone_from(&mail.categories);
        }
        (patch, has_moved, said)
    }

    /// The marks that were put on message `name` since `cursor` and are on it, and those that are not any more, and what the server has
    /// said of it with that.
    fn marked(&self, name: &str, cursor: usize) -> (Marks, Marks, Mail) {
        let (mut on, mut off) = (Marks::default(), Marks::default());
        let now = Self::marks(&self.mails[name]);
        for happened in self.log[cursor..].iter().filter(|one| one.name == name) {
            match happened.field {
                Field::Read => on.unread = true,
                Field::Flag => on.flagged = true,
                Field::Place => on.places = on.places.with(happened.places),
                Field::Categories => on.put(&Marks {
                    categories: happened
                        .categories
                        .iter()
                        .filter_map(|name| CategoryName::new(name))
                        .collect(),
                    ..Marks::default()
                }),
                _ => unreachable!("no other marks"),
            }
        }
        off.put(&on);
        off.take(&now);
        on.take(&off);
        let said = self.last_said.get(name).unwrap_or(&self.mails[name]);
        let mut marks = Self::marks(said);
        marks.put(&on);
        marks.take(&off);
        (on, off, self.with_marks(said, &marks))
    }

    fn with_marks(&self, mail: &Mail, marks: &Marks) -> Mail {
        Mail {
            folder: self.folder_of(marks.places),
            places: Some(marks.places),
            read: !marks.unread,
            flag: if marks.flagged {
                FlagStatus::Flagged
            } else {
                FlagStatus::NotFlagged
            },
            focus: mail.focus,
            categories: marks
                .categories
                .iter()
                .map(|name| name.as_str().to_owned())
                .collect(),
        }
    }

    /// Whether message `name` is stored in `folder`, as far as the server said.
    fn is_stored_in(&mut self, name: &str, folder: FolderId) -> bool {
        let account = self.account.to_string();
        self.db(|db| {
            let Some(id) = overlay::find(db, &account, name)? else {
                return Ok(false);
            };
            Ok(messages::as_the_server_has_it(db, id)?
                .is_some_and(|there| there.folder == Some(folder)))
        })
    }

    /// One page of a folder's delta, with at most `size` of what is new. Answers whether that was
    /// all.
    fn sync_folder(&mut self, folder: &str, size: usize) -> bool {
        if self.has_one_cursor {
            return self.sync_mailbox(size);
        }
        let Some(store_id) = self.folder_id(folder) else {
            return true;
        };
        // One that was cut off begins anew the next time.
        if self.renumbered.contains(folder) {
            if size != 1 {
                self.renumbered.remove(folder);
            }
            self.find_again(folder, size);
        }
        let mut told = self.told.remove(folder).unwrap_or_default();
        self.note_changes();
        let at_cursor = self.at_cursor.get(folder).copied();
        let mut news = Vec::new();
        for (name, mail) in &self.mails {
            let now = (self.versions.get(name).copied().unwrap_or(0), mail.clone());
            let id = &self.ids[name];
            if mail.folder == folder && told.get(id) != Some(&now) {
                news.push((id.clone(), Some(now)));
            }
        }
        for id in told.keys() {
            let name = &self.was[id];
            let is_there = self.ids[name] == *id
                && self
                    .mails
                    .get(name)
                    .is_some_and(|mail| mail.folder == folder);
            if !is_there {
                news.push((id.clone(), None));
            }
        }
        let whole = news.len() <= size;
        news.truncate(size);
        let mut changes = Vec::new();
        for (id, mail) in news {
            if let Some(mail) = mail {
                let name = self.was[&id].clone();
                if let Some(cursor) = at_cursor
                    && !self.renames
                    && self.is_stored_in(&name, store_id)
                {
                    let (patch, _, said) = self.part(&name, cursor);
                    changes.push(MessageChange::Update {
                        server_id: id.parse().unwrap(),
                        patch,
                    });
                    self.last_said.insert(name, said);
                    told.insert(id, mail);
                    continue;
                }
                let name = &name;
                let message = Self::message(&id, &mail.1);
                changes.push(if self.renames {
                    MessageChange::UpsertNamed(message, Some(internet_id(name)).into())
                } else {
                    MessageChange::Upsert(message)
                });
                self.last_said.insert(name.clone(), mail.1.clone());
                told.insert(id, mail);
            } else {
                told.remove(&id);
                changes.push(MessageChange::Remove(id.parse().unwrap()));
            }
        }
        self.told.insert(folder.to_owned(), told);
        if whole {
            self.at_cursor.insert(folder.to_owned(), self.log.len());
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
        messages::apply(&mut self.connection, path(), store_id, page, self.now).unwrap();
        whole
    }

    /// The list of a mailbox with labels names a message, with what it has.
    fn listed(&mut self, name: &str, mail: &Mail) -> MailboxChange {
        let marks = Self::marks(mail);
        let said = self.last_said[name].clone();
        let mut all = Self::marks(&said);
        all.put(&marks);
        let said = self.with_marks(&said, &all);
        self.last_said.insert(name.to_owned(), said);
        MailboxChange::Listed {
            server_id: name.parse().unwrap(),
            marks,
        }
    }

    /// One page of what is new in the mailbox, with at most `size` of it. Answers whether that was all.
    fn sync_mailbox(&mut self, size: usize) -> bool {
        let (account, now) = (self.account, self.now);
        let key = account.to_string();
        // It is all told under one name.
        let mut told = self.told.remove("").unwrap_or_default();
        self.note_changes();
        let at_cursor = self.at_cursor.get("").copied();
        for missing in self.db(|db| mailbox_sync::due(db, account, now, 100)) {
            told.remove(missing.server_id.as_str());
        }
        let row = sync::read(&self.connection, path(), sync::Scope::Mailbox, &key).unwrap();
        // The state says "full pass" from the first page on.
        let from_the_start =
            row.is_none_or(|row| row.state.full_pass || row.state.cursor.is_none());
        let mut news = Vec::new();
        for (name, mail) in &self.mails {
            let now = (self.versions.get(name).copied().unwrap_or(0), mail.clone());
            if told.get(name) != Some(&now) {
                news.push((name.clone(), Some(now)));
            }
        }
        for name in told.keys().filter(|name| !self.mails.contains_key(*name)) {
            news.push((name.clone(), None));
        }
        let whole = news.len() <= size;
        news.truncate(size);
        let mut changes = Vec::new();
        for (name, mail) in news {
            let id = name.parse().unwrap();
            let Some(mail) = mail else {
                told.remove(&name);
                changes.push(MailboxChange::Remove(id));
                continue;
            };
            let is_stored = self.db(|db| overlay::find(db, &key, &name)).is_some();
            // Labels come with the lists that name it.
            let is_known = self.labels.is_none() && self.last_said.get(&name) == Some(&mail.1);
            // A list names a message and says little of it.
            if from_the_start && is_stored && is_known {
                changes.push(MailboxChange::Seen(id));
            } else if from_the_start && is_stored && size == 1 {
                changes.push(MailboxChange::Doubt(id));
            } else if from_the_start && is_stored && self.labels.is_some() {
                changes.push(self.listed(&name, &mail.1));
            } else if let Some(cursor) = at_cursor
                && is_stored
                && told.contains_key(&name)
                && !from_the_start
                && self.labels.is_some()
            {
                let (on, off, said) = self.marked(&name, cursor);
                self.last_said.insert(name.clone(), said);
                changes.push(MailboxChange::Marked {
                    server_id: id,
                    on,
                    off,
                });
            } else if let Some(cursor) = at_cursor
                && is_stored
                && told.contains_key(&name)
                && !from_the_start
            {
                let (patch, has_moved, said) = self.part(&name, cursor);
                let place = Whereabouts::Folder(mail.1.folder.parse().unwrap());
                if self.folder_id(&mail.1.folder).is_some() {
                    self.last_said.insert(name.clone(), said);
                }
                changes.push(MailboxChange::Update {
                    server_id: id,
                    patch: Box::new(patch),
                    place: has_moved.then_some(place),
                });
            } else {
                // In a folder that is not known here it is left out for now.
                if self.folder_id(&mail.1.folder).is_some() {
                    self.last_said.insert(name.clone(), mail.1.clone());
                }
                changes.push(MailboxChange::Upsert {
                    message: Box::new(Self::message(&name, &mail.1)),
                    internet_id: None,
                    place: Self::whereabouts(&mail.1),
                });
            }
            told.insert(name, mail);
        }
        self.told.insert(String::new(), told);
        if whole {
            self.at_cursor.insert(String::new(), self.log.len());
        }
        let link = "history".parse().unwrap();
        let cursor = if whole {
            DeltaCursor::Done(link)
        } else {
            DeltaCursor::Next(link)
        };
        let page = MailboxPage { changes, cursor };
        mailbox_sync::apply(&mut self.connection, path(), account, page, now).unwrap();
        whole
    }

    fn sync_everything(&mut self) {
        self.sync_folders();
        self.sync_labels();
        for folder in self.folders.keys().cloned().collect::<Vec<_>>() {
            assert!(self.sync_folder(&folder, usize::MAX));
        }
    }

    /// The server forgets where this computer was: the folder is read again from the start.
    fn restart(&mut self, folder: &str) {
        if self.has_one_cursor {
            let account = self.account;
            self.db(|db| mailbox_sync::restart(db, account));
            self.told.clear();
            self.at_cursor.clear();
            return;
        }
        if let Some(id) = self.folder_id(folder) {
            messages::restart_sync(&mut self.connection, path(), id).unwrap();
            self.told.remove(folder);
            self.at_cursor.remove(folder);
        }
    }

    /// The folder that shows message `name`.
    fn shown_folder(&mut self, name: &str) -> String {
        let mut rows = self.rows().into_values();
        rows.find(|(one, _)| one == name).unwrap().1.folder
    }

    /// Every row, by our number: which message it is and how it is shown. Two can be one message for a while.
    fn rows(&mut self) -> BTreeMap<i64, (String, Mail)> {
        let was = std::mem::take(&mut self.was);
        let rows = self.db(|db| {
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
            let mut all = BTreeMap::new();
            for (id, server_id, folder) in rows {
                let state = overlay::shown(db, id)?.unwrap();
                // A move that waits is shown as it will be at the server.
                if let Some(shadow) = overlay::shadow(db, id)?
                    && let Some(change) = overlay::changes(db, id)?
                        .into_iter()
                        .find(|change| change.value.field() == Field::Place)
                    && shadow.state.folder.is_some()
                {
                    let mut then = shadow.state;
                    then.set(&change.value);
                    assert_eq!(state.labels, then.labels, "{server_id}");
                }
                let mail = Mail {
                    folder,
                    places: state.labels.map(|labels| labels.places),
                    read: state.read,
                    flag: state.flag.status().unwrap(),
                    focus: Value::classification(state.focus).unwrap(),
                    categories: state.categories.into_iter().collect(),
                };
                all.insert(id, (was[&server_id].clone(), mail));
            }
            Ok(all)
        });
        self.was = was;
        rows
    }

    /// What the server last said of row `id`, which is message `name`. While that one is there twice, each row goes by its own.
    fn said_of(
        &mut self,
        id: i64,
        name: &str,
        rows: &BTreeMap<i64, (String, Mail)>,
    ) -> Option<Mail> {
        if rows.values().filter(|(one, _)| one == name).count() < 2 {
            return self.last_said.get(name).cloned();
        }
        self.db(|db| {
            let Some(shadow) = overlay::shadow(db, id)? else {
                return Ok(Some(rows[&id].1.clone()));
            };
            let folder = db.first(
                "SELECT server_id FROM folders WHERE id = ?1",
                [shadow.state.folder],
                |row| row.get(0),
            )?;
            Ok(Some(Mail {
                // Nobody knows: no folder is that one.
                folder: folder.unwrap_or_default(),
                places: shadow.state.labels.map(|labels| labels.places),
                read: shadow.state.read,
                flag: shadow.state.flag.status().unwrap(),
                focus: Value::classification(shadow.state.focus).unwrap(),
                categories: shadow.state.categories.into_iter().collect(),
            }))
        })
    }

    /// Every message here, which has to be one row.
    fn local(&mut self) -> BTreeMap<String, Mail> {
        let rows = self.rows();
        let count = rows.len();
        let local: BTreeMap<String, Mail> = rows.into_values().collect();
        assert_eq!(local.len(), count, "a message is there twice");
        local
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

    /// Whether `field` of `mail` is `value`, which the user gave it. What another device put on meanwhile stays beside that, under the name its label
    /// has by now: the user never took it off.
    fn is_as_expected(
        &self,
        names: &HashMap<String, String>,
        mail: &Mail,
        field: Field,
        value: &str,
    ) -> bool {
        let mut ours = mail.clone();
        ours.categories
            .retain(|name| !self.theirs_now.contains(name));
        Self::field(names, mail, field) == value
            || field == Field::Categories && Self::field(names, &ours, field) == value
    }

    /// What the store gave up, as the server did not do it again and again, is not so any more. It has to say that it did.
    fn forget_what_was_given_up(&mut self) {
        let given_up = self.db(|db| {
            db.all(
                "SELECT DISTINCT c.message_id, m.server_id FROM step_changes AS c \
                 JOIN messages AS m ON m.id = c.message_id WHERE c.failed = 'no_answer'",
                [],
                |row| row.get::<_, String>(1),
            )
        });
        for id in given_up {
            let name = self.was[&id].clone();
            if self.stubborn.contains_key(&name) || self.tried_in_vain.contains(&name) {
                self.refused.insert(name.clone());
                self.expected.retain(|(mail, _), _| *mail != name);
                self.wanted.retain(|(mail, _), _| *mail != name);
            }
        }
    }

    /// What the user did stays shown, whatever pages come in.
    fn check_expected(&mut self) {
        self.forget_what_was_given_up();
        let (rows, names) = (self.rows(), self.names());
        for ((name, field), value) in &self.expected {
            if self.renames && !self.mails.contains_key(name) {
                // Destroyed by another device: the row the user changed can be answered for first, and the other goes with its page.
                continue;
            }
            // Where a page brought a message under its new id already, one of the two rows is the one the user changed.
            let shown: Vec<&Mail> = rows
                .values()
                .filter(|(one, _)| one == name)
                .map(|(_, mail)| mail)
                .collect();
            assert!(
                shown.is_empty()
                    || shown
                        .iter()
                        .any(|mail| self.is_as_expected(&names, mail, *field, value)),
                "{name} {field:?}: {shown:?} and not {value}"
            );
            assert!(self.renames || shown.len() < 2);
        }
        for (name, place) in &self.awaited {
            for (_, mail) in rows.values().filter(|(one, _)| one == name) {
                assert_eq!(&names[&mail.folder], place, "{name} was moved there");
            }
        }
        for ((name, category), is_wanted) in &self.wanted {
            let mut same = rows.values().filter(|(one, _)| one == name).peekable();
            assert!(
                !self.mails.contains_key(name)
                    || same.peek().is_none()
                    || same.any(|(_, mail)| mail.categories.contains(category) == *is_wanted),
                "{name} {category}: {is_wanted}"
            );
        }
    }

    /// The user gave message `name` categories, or took some.
    fn want(&mut self, name: &str, before: &Mail, after: &Mail, said: Option<&Mail>) {
        for category in before.categories.symmetric_difference(&after.categories) {
            let is_there = after.categories.contains(category);
            let taken_back =
                said.is_some_and(|mail| mail.categories.contains(category) == is_there);
            let key = (name.to_owned(), category.clone());
            if taken_back {
                self.wanted.remove(&key);
            } else {
                self.wanted.insert(key, is_there);
            }
        }
    }

    fn act(&mut self, chosen: &[u8], action: &MailAction) {
        let now = self.now;
        let before = self.rows();
        let names_before = self.names();
        // Of a message that is there twice, the older row or the newer one.
        let is_newer = chosen.len() == 2;
        let ids: Vec<(i64, String)> = chosen
            .iter()
            .filter_map(|number| {
                let name = format!("m{number}");
                let mut same = before.iter().filter(|(_, (one, _))| *one == name);
                let row = if is_newer {
                    same.next_back()
                } else {
                    same.next()
                };
                row.map(|(id, _)| (*id, name))
            })
            .collect();
        let chosen = Chosen::Messages(
            ids.iter()
                .filter_map(|(id, _)| MessageId::from_raw(*id))
                .collect(),
        );
        let said: Vec<Option<Mail>> = ids
            .iter()
            .map(|(id, name)| self.said_of(*id, name, &before))
            .collect();
        let acted = self.db(|db| act(db, &chosen, action, now));
        if let Some(deletion) = acted.ask {
            let account = self.account.to_string();
            for (id, server) in &ids {
                let now = self.ids[server].clone();
                // Not when it is a row of its old id: the server has the message under the new one.
                let is_current = self.db(|db| overlay::find(db, &account, &now)) == Some(*id);
                if is_current {
                    if self.lost_track.remove(server) {
                        // It can have been deleted before another device moved it: that waits under the id it had then.
                        let had = self
                            .was
                            .iter()
                            .filter(|(id, name)| *name == server && **id != now);
                        self.old_ids.extend(had.map(|(id, _)| id.clone()));
                    }
                } else if let Some(row) = self.db(|db| overlay::identity(db, *id)) {
                    self.old_ids.insert(row.server_id);
                }
                // While nobody knows where the server has it, it can turn out to be where the user did not see it, and then it stays.
                // The same when another device moved it and nobody told yet.
                let shadow = self.db(|db| overlay::shadow(db, *id));
                let is_there = |said: &Mail| {
                    let mail = self.mails.get(server);
                    mail.is_some_and(|mail| mail.folder == said.folder)
                };
                // A mail that is here twice stays when its other row is not where the user said yes to it, and the user hears of that.
                let is_one = before.values().filter(|(one, _)| one == server).count() == 1;
                if is_current
                    && is_one
                    && shadow.is_none_or(|shadow| !shadow.unsure)
                    && self.last_said.get(server).is_some_and(is_there)
                {
                    self.doomed.insert(server.clone());
                }
                self.may_be_gone.insert(server.clone());
                self.expected.retain(|(id, _), _| id != server);
                self.wanted.retain(|(id, _), _| id != server);
                // The deletion speaks for the message now: it says that it was not where the user saw it.
                self.promised.remove(server);
                self.awaited.remove(server);
            }
            self.db(|db| delete_forever(db, &deletion));
            let left = self.rows();
            assert!(ids.iter().all(|(id, _)| !left.contains_key(id)));
            return;
        }
        let after = self.rows();
        assert_eq!(
            before.keys().collect::<Vec<_>>(),
            after.keys().collect::<Vec<_>>(),
            "an action that can be undone never takes a message away"
        );
        self.expect(&ids, &before, &names_before, &said);
    }

    /// What is due comes back.
    fn wake(&mut self) {
        let (before, names_before, now) = (self.rows(), self.names(), self.now);
        let ids: Vec<(i64, String)> = before
            .iter()
            .map(|(id, (name, _))| (*id, name.clone()))
            .collect();
        let said: Vec<Option<Mail>> = ids
            .iter()
            .map(|(id, name)| self.said_of(*id, name, &before))
            .collect();
        self.db(|db| snooze::wake(db, now));
        self.expect(&ids, &before, &names_before, &said);
    }

    /// These rows were changed for the user: what is different now has to hold. `said` is what the server last said of each.
    fn expect(
        &mut self,
        ids: &[(i64, String)],
        before: &BTreeMap<i64, (String, Mail)>,
        names_before: &HashMap<String, String>,
        said: &[Option<Mail>],
    ) {
        let (after, names) = (self.rows(), self.names());
        for ((id, server), said) in ids.iter().zip(said) {
            for field in [
                Field::Read,
                Field::Flag,
                Field::Focus,
                Field::Categories,
                Field::Place,
            ] {
                if self.renames && field == Field::Categories {
                    self.want(server, &before[id].1, &after[id].1, said.as_ref());
                    continue;
                }
                let value = Self::field(&names, &after[id].1, field);
                if value == Self::field(names_before, &before[id].1, field) {
                    continue;
                }
                // Back to what the server last said is no change at all: whatever another device
                // did meanwhile holds then.
                let taken_back = said.as_ref().is_some_and(|mail| {
                    // A folder nobody knows has no name.
                    (field != Field::Place || !mail.folder.is_empty())
                        && Self::field(&names, mail, field) == value
                });
                if field == Field::Place {
                    self.promised.remove(server);
                    self.awaited.remove(server);
                }
                if taken_back {
                    self.expected.remove(&(server.clone(), field));
                } else {
                    self.expected.insert((server.clone(), field), value);
                }
            }
        }
    }

    fn is_busy(&self, id: &my_mail_model::ServerId) -> bool {
        self.busy.contains(&self.was[id.as_str()])
    }

    /// The server does the first `done` of `work`, and then it has no time for ten minutes.
    fn too_busy(&mut self, work: Vec<MessageWork>, done: usize) {
        let now = self.now;
        let mut report = Vec::new();
        for (index, one) in work.into_iter().enumerate() {
            let mut outcomes = vec![Sent::Unknown; one.sends.len()];
            if index < done {
                for (send, outcome) in one.sends.iter().zip(&mut outcomes) {
                    *outcome = self.send(&one.server_id, send, Fate::Done, true);
                    self.note_changes();
                }
                self.heard(&one, &outcomes);
            }
            report.push((one, outcomes));
        }
        let until = Timestamp::from_unix_millis(now.unix_millis() + 600_000);
        let stopped = Some(Stopped { until: Some(until) });
        self.db(|db| queue::sent(db, &report, stopped, now, &mut Touched::default()));
    }

    /// Does one piece of work, which goes as `fate` says. Answers whether there was any.
    fn work(&mut self, fate: Fate) -> bool {
        let (account, now) = (self.account, self.now);
        let key = account.to_string();
        let is_forgotten = self.db(|db| {
            db.exists(
                "SELECT 1 FROM message_shadows WHERE begun IS NOT NULL AND unsure = 0",
                [],
            )
        });
        assert!(!is_forgotten, "what was begun is asked about");
        let Some(work) = self.db(|db| queue::next(db, &key, now)) else {
            return false;
        };
        let arrives = !matches!(fate, Fate::RequestLost | Fate::Busy);
        let answered = !matches!(fate, Fate::RequestLost | Fate::AnswerLost | Fate::Busy);
        match work {
            Work::Messages(work) if fate == Fate::Busy => self.too_busy(work, 0),
            // The engine stops at the first one the server has no time for.
            Work::Messages(work) if work.iter().any(|one| self.is_busy(&one.server_id)) => {
                let first = work.iter().position(|one| self.is_busy(&one.server_id));
                self.too_busy(work, first.filter(|_| fate == Fate::Done).unwrap_or(0));
            }
            Work::Ask(ids) | Work::Check(ids) if ids.iter().any(|id| self.is_busy(id)) => {}
            Work::Deletions(mut work) if work.iter().any(|one| self.is_busy(&one.server_id)) => {
                let first = work.iter().position(|one| self.is_busy(&one.server_id));
                work.truncate(first.unwrap_or(0));
                self.delete(work, fate, arrives, answered);
            }
            Work::Folder(_) if self.is_busy_with_folders => {}
            Work::Ask(ids) | Work::Check(ids) => {
                for id in ids {
                    if !answered {
                        continue;
                    }
                    let answer = self.look(&id);
                    let begun = self.db(|db| begun::begun(db, account, vec![id.clone()]));
                    if let Some(text) = begun.get(&id) {
                        assert_eq!(self.was[text], self.was[id.as_str()], "of another mail");
                    }
                    let name = &self.was[id.as_str()];
                    self.awaited.remove(name);
                    if let Some(mail) = self.mails.get(name) {
                        self.last_said.insert(name.clone(), mail.clone());
                    }
                    self.db(|db| {
                        queue::learn(db, account, &id, &answer, now, &mut Touched::default())
                    });
                }
            }
            Work::Messages(work) => {
                let mut report = Vec::new();
                if self.renames {
                    // A server that moves in several steps: what is begun is written down first.
                    let is_move = |one: &&MessageWork| {
                        one.sends.iter().any(|one| matches!(one, Send::Move { .. }))
                    };
                    let moves = work.iter().filter(is_move);
                    let moves: Vec<_> = moves
                        .map(|one| (one.server_id.clone(), one.server_id.to_string()))
                        .collect();
                    assert!(self.db(|db| begun::begin(db, account, &moves)));
                }
                for one in work {
                    let mut outcomes = Vec::new();
                    for send in &one.sends {
                        outcomes.push(self.send(&one.server_id, send, fate, arrives));
                        self.note_changes();
                    }
                    if answered {
                        self.heard(&one, &outcomes);
                    }
                    report.push((one, outcomes));
                }
                if answered {
                    self.db(|db| queue::sent(db, &report, None, now, &mut Touched::default()));
                }
            }
            Work::Deletions(work) => self.delete(work, fate, arrives, answered),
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

    fn delete(
        &mut self,
        work: Vec<crate::DeletionWork>,
        fate: Fate,
        arrives: bool,
        answered: bool,
    ) {
        let (account, now) = (self.account, self.now);
        for one in work {
            let name = self.was[one.server_id.as_str()].clone();
            let is_current = self.ids[&name] == one.server_id.as_str();
            if !is_current && self.mails.contains_key(&name) {
                assert!(
                    self.lost_track.contains(&name)
                        || self.not_found_yet.contains(&name)
                        || self.old_ids.contains(one.server_id.as_str()),
                    "the deletion of {name} goes by an id it has no more"
                );
                self.doomed.remove(&name);
            }
            // Nothing is deleted for good under another id than the one that was confirmed.
            let there = if is_current {
                self.look(&one.server_id)
            } else {
                Answer::Gone
            };
            if !matches!(
                fate,
                Fate::Done | Fate::RequestLost | Fate::AnswerLost | Fate::Busy
            ) {
                self.doomed.remove(&name);
            }
            let result = match &there {
                // An id of an older numbering is no message's, and says nothing of the one that had it.
                Answer::Gone if self.is_of_an_older_numbering(one.server_id.as_str()) => {
                    DeletionResult::Failing(None)
                }
                Answer::Gone => DeletionResult::Gone,
                Answer::There(..)
                    if one
                        .folders
                        .iter()
                        .all(|seen| seen.folder.as_str() != self.mails[&name].folder) =>
                {
                    self.doomed.remove(&name);
                    DeletionResult::MovedElsewhere(there)
                }
                Answer::There(..) if fate == Fate::Refused => {
                    DeletionResult::Refused(FailureReason::NotAllowed, None, there)
                }
                Answer::There(..) if fate == Fate::Failing => DeletionResult::Failing(Some(there)),
                Answer::There(..) => {
                    if arrives {
                        let name = &self.was[one.server_id.as_str()];
                        assert!(self.may_be_gone.contains(name), "{name} was not confirmed");
                        self.mails.remove(name);
                    }
                    DeletionResult::Gone
                }
            };
            if answered {
                // Where it was found instead was said with all of the message.
                let name = &self.was[one.server_id.as_str()];
                if !matches!(result, DeletionResult::Gone)
                    && let Some(mail) = self.mails.get(name)
                {
                    self.last_said.insert(name.clone(), mail.clone());
                }
                self.db(|db| {
                    let touched = &mut Touched::default();
                    queue::deleted(db, account, &one.server_id, &result, now, touched)
                });
                self.check_told(one.server_id.as_str(), &result);
            }
        }
    }

    /// A deletion that ends though the server could not say where the mail is was not done, and the user hears of it.
    fn check_told(&mut self, id: &str, result: &DeletionResult) {
        if !matches!(result, DeletionResult::Failing(None)) {
            return;
        }
        let waits_or_is_told = self.db(|db| {
            db.exists(
                "SELECT 1 WHERE EXISTS (SELECT 1 FROM message_deletions WHERE server_id = ?1) \
                 OR EXISTS (SELECT 1 FROM step_changes WHERE server_id = ?1 AND failed = 'moved_elsewhere')",
                [id],
            )
        });
        assert!(waits_or_is_told, "nobody hears that {id} was not deleted");
    }

    /// The server said that it did these: that much of the message is known now, and no more.
    fn heard(&mut self, work: &crate::MessageWork, outcomes: &[Sent]) {
        let name = self.was[work.server_id.as_str()].clone();
        let (Some(mail), Some(mut said)) = (
            self.mails.get(&name).cloned(),
            self.last_said.get(&name).cloned(),
        ) else {
            return;
        };
        for (send, outcome) in work.sends.iter().zip(outcomes) {
            if !matches!(outcome, Sent::Done | Sent::Moved(_)) {
                continue;
            }
            match send {
                Send::Read(_) => said.read = mail.read,
                Send::Flag { .. } => said.flag = mail.flag,
                Send::Focus(_) => said.focus = mail.focus,
                Send::Categories { .. } => said.categories.clone_from(&mail.categories),
                // One that is not done says nothing of where the message is: another device can have moved it before, unheard of.
                Send::Move { .. } if self.stubborn.contains_key(&name) => {}
                Send::Move {
                    server_id, places, ..
                } => self.put_into(&mut said, server_id.as_str(), *places),
            }
        }
        self.last_said.insert(name, said);
    }

    fn look(&self, id: &my_mail_model::ServerId) -> Answer {
        // One that is not under this id is looked for by its `Message-ID`.
        let name = &self.was[id.as_str()];
        self.mails.get(name).map_or(Answer::Gone, |mail| {
            Answer::There(
                Box::new(Self::message(&self.ids[name], mail)),
                Self::whereabouts(mail),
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
        let name = self.was[id.as_str()].clone();
        if matches!(fate, Fate::Failing | Fate::RequestLost) {
            self.tried_in_vain.insert(name.clone());
        }
        if fate == Fate::Failing {
            return Sent::Failing;
        }
        if let Some(pretence) = self.stubborn.get(&name) {
            // What is given up can stay in the Snoozed folder, and the user hears of it.
            self.refused.insert(name.clone());
            return match (pretence, send) {
                // Only a move has a second witness, the page of the new folder; and a mailbox with one cursor tells of what
                // happened, and never of what did not.
                (Pretence::Ok, Send::Move { .. }) if !self.renames && !self.has_one_cursor => {
                    let is_heard = !matches!(fate, Fate::AnswerLost | Fate::RequestLost);
                    let place = self
                        .expected
                        .remove(&(name.clone(), Field::Place))
                        .filter(|_| is_heard);
                    // Moved by another device since the server last spoke of it, it can be anywhere, and nobody can tell what was not done.
                    let is_known = self.last_said.get(&name).map(|mail| &mail.folder)
                        == self.mails.get(&name).map(|mail| &mail.folder);
                    if let Some(place) = place.filter(|_| is_known) {
                        self.awaited.insert(name.clone(), place.clone());
                        self.promised.insert(name, place);
                    }
                    Sent::Done
                }
                (Pretence::Ok | Pretence::Seen, _) => Sent::Failing,
                (Pretence::Silence, _) => Sent::Unknown,
            };
        }
        if fate == Fate::Refused {
            self.refused.insert(name.clone());
            self.expected.retain(|(mail, _), _| *mail != name);
            self.wanted.retain(|(mail, _), _| *mail != name);
            return Sent::Refused(FailureReason::NotAllowed, None);
        }
        if let Send::Move { server_id, .. } = send {
            assert!(self.folders.contains_key(server_id.as_str()));
        }
        if self.ids[&name] != id.as_str() {
            return Sent::Unknown;
        }
        let Some(mail) = self.mails.get_mut(&name) else {
            return Sent::Unknown;
        };
        if arrives {
            *self.versions.entry(name.clone()).or_default() += 1;
            match send {
                Send::Read(read) => mail.read = *read,
                Send::Flag { status, .. } => mail.flag = *status,
                Send::Focus(to) => mail.focus = *to,
                Send::Categories { add, remove, all } => {
                    let texts = |names: &[CategoryName]| -> BTreeSet<String> {
                        names.iter().map(|name| name.as_str().to_owned()).collect()
                    };
                    if let Some(labels) = &mut self.labels {
                        for name in texts(add) {
                            if !labels.values().any(|one| *one == name) {
                                self.made += 1;
                                labels.insert(format!("label-{}", self.made), name.clone());
                            }
                            mail.categories.insert(name);
                        }
                        let off = texts(remove);
                        mail.categories.retain(|name| !off.contains(name));
                    } else {
                        mail.categories = texts(all);
                    }
                }
                Send::Move {
                    server_id, places, ..
                } => {
                    if let Some(new) = self.moved(&name, server_id.as_str(), *places) {
                        if fate == Fate::AnswerLost {
                            self.lost_track.insert(name);
                        }
                        return Sent::Moved(new.parse().unwrap());
                    }
                }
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

    /// Nothing sleeps for ever: what is in the Snoozed folder has a time that wakes it, whatever failed, was tried again or undone. That is the one
    /// the user gave, which has not passed, unless something was refused.
    fn check_snoozes(&mut self) {
        let account = self.account.to_string();
        for (name, mail) in &self.mails.clone() {
            if self.folders[&mail.folder].0 != "Snoozed" {
                continue;
            }
            let server_id = self.ids[name].clone();
            let time = self.db(|db| match overlay::find(db, &account, &server_id)? {
                Some(id) => snooze::time_of(db, id),
                None => Ok(None),
            });
            if self.refused.contains(name) {
                assert!(time.is_some(), "{name} sleeps for ever");
            } else {
                assert_eq!(time, Some(LATE), "{name}");
            }
        }
    }

    /// What the server never has time for holds up only what needs it: everything else ends.
    fn settle_the_healthy(&mut self) {
        for _ in 0..24 {
            for _ in 0..40 {
                if self.healthy_waiting().is_empty() || !self.work(Fate::Done) {
                    break;
                }
            }
            self.sync_everything();
            self.wait(3_600_000);
        }
        assert_eq!(self.healthy_waiting(), Vec::<String>::new());
        self.busy.clear();
        self.is_busy_with_folders = false;
    }

    /// The messages something waits of though the server has time for them and for all they need.
    fn healthy_waiting(&mut self) -> Vec<String> {
        let waiting = self.db(|db| {
            db.all(
                "SELECT m.server_id FROM message_changes AS c JOIN messages AS m ON m.id = c.message_id \
                 JOIN folders AS f ON f.id = m.folder_id WHERE f.server_id NOT LIKE 'my-mail:new:%' \
                 UNION SELECT server_id FROM message_deletions",
                [],
                |row| row.get::<_, String>(0),
            )
        });
        waiting
            .into_iter()
            .filter(|id| !self.busy.contains(&self.was[id.as_str()]))
            .collect()
    }

    /// Everything goes well from here on; in the end both sides are the same.
    fn settle(&mut self) {
        if !self.busy.is_empty() || self.is_busy_with_folders {
            self.settle_the_healthy();
        }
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
            self.wake();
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
                assert!(
                    self.is_as_expected(&names, mail, *field, value),
                    "{id} {field:?}: {mail:?} and not {value}"
                );
            }
        }
        for ((id, category), is_wanted) in &self.wanted {
            if let Some(mail) = self.mails.get(id) {
                let is_there = mail.categories.contains(category);
                assert_eq!(is_there, *is_wanted, "{id} {category}");
            }
        }
        for name in &self.doomed {
            assert!(!self.mails.contains_key(name), "{name} was to be deleted");
        }
        for (name, place) in self.promised.clone() {
            let Some(mail) = self.mails.get(&name) else {
                continue;
            };
            let account = self.account.to_string();
            let is_there = names[&mail.folder] == place;
            let is_told = self.db(|db| {
                let id = overlay::find(db, &account, &name)?;
                db.exists(
                    "SELECT 1 FROM step_changes WHERE message_id = ?1 AND field = 4 AND failed IS NOT NULL",
                    [id],
                )
            });
            assert!(
                is_there || is_told,
                "{name} is not in {place}, and nobody was told"
            );
        }
        self.check_snoozes();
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
    /// What failed is told, and the user tries it again.
    TryAgain,
    Work(Fate),
    Page(u8, usize),
    Folders,
    Restart(u8),
    /// Another device: a message is moved, read, or destroyed.
    Elsewhere(u8, u8),
    Wait,
    NewRun,
    /// From now on the server does nothing to a message.
    Stubborn(u8, Pretence),
    /// The server numbers a folder anew.
    Renumber(u8),
    /// Another device gives a label another name, or deletes it; and the list of labels is read.
    Relabel(u8, Option<&'static str>),
    Labels,
    /// From now on the server has no time for a message, or, with a number behind the last one, for folders.
    AlwaysBusy(u8),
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
        1 => Just(MailAction::Snooze(LATE)),
        1 => Just(MailAction::Snooze(SOON)),
        1 => Just(MailAction::Unsnooze),
    ];
    let fate = prop_oneof![
        4 => Just(Fate::Done),
        2 => Just(Fate::AnswerLost),
        2 => Just(Fate::RequestLost),
        1 => Just(Fate::Refused),
        2 => Just(Fate::Failing),
        1 => Just(Fate::Busy),
    ];
    let pretence = prop_oneof![
        Just(Pretence::Ok),
        Just(Pretence::Seen),
        Just(Pretence::Silence)
    ];
    prop_oneof![
        5 => (chosen.clone(), action).prop_map(|(chosen, action)| Event::Act(chosen, action)),
        1 => chosen.prop_map(Event::MoveToWork),
        2 => Just(Event::Undo),
        2 => Just(Event::TryAgain),
        6 => fate.prop_map(Event::Work),
        5 => (0_u8..8, 1_usize..4).prop_map(|(folder, size)| Event::Page(folder, size)),
        1 => Just(Event::Folders),
        1 => (0_u8..8).prop_map(Event::Restart),
        2 => (0..MAILS, 0_u8..6).prop_map(|(mail, what)| Event::Elsewhere(mail, what)),
        1 => (0..MAILS, pretence).prop_map(|(mail, pretence)| Event::Stubborn(mail, pretence)),
        1 => Just(Event::Wait),
        1 => Just(Event::NewRun),
        1 => (0_u8..8).prop_map(Event::Renumber),
        1 => (0_u8..4, prop_oneof![Just(None), Just(Some("Navy")), Just(Some("Blue"))])
            .prop_map(|(which, to)| Event::Relabel(which, to)),
        1 => Just(Event::Labels),
        1 => (0..=MAILS).prop_map(Event::AlwaysBusy),
    ]
}

impl World {
    fn nth_folder(&self, number: u8) -> Option<String> {
        self.folders.keys().nth(usize::from(number)).cloned()
    }

    /// Another device does something to a message.
    fn elsewhere(&mut self, number: u8, what: u8) {
        let id = format!("m{number}");
        self.promised.remove(&id);
        self.awaited.remove(&id);
        if what == 0 {
            self.mails.remove(&id);
            self.may_be_gone.insert(id.clone());
        } else if let Some(mail) = self.mails.get_mut(&id) {
            *self.versions.entry(id.clone()).or_default() += 1;
            let to = match what {
                1 => {
                    mail.read = !mail.read;
                    None
                }
                2 => Some("trash"),
                3 => Some("work"),
                4 => {
                    mail.categories.insert(ELSEWHERE.to_owned());
                    // A label that is not there is made for it.
                    if let Some(labels) = &mut self.labels
                        && !labels.values().any(|name| name == ELSEWHERE)
                    {
                        self.made += 1;
                        labels.insert(format!("label-{}", self.made), ELSEWHERE.to_owned());
                    }
                    None
                }
                _ => Some("inbox"),
            };
            if let Some(to) = to
                && self.moved(&id, to, None).is_some()
            {
                self.lost_track.insert(id.clone());
            }
        }
        self.doomed.remove(&id);
        self.expected.retain(|(mail, _), _| *mail != id);
        self.wanted.retain(|(mail, _), _| *mail != id);
    }

    fn run(&mut self, event: Event) {
        self.note_changes();
        match event {
            Event::Act(chosen, action) => {
                let action = match action {
                    // There a message is flagged or not, and not sorted; what cannot be is not offered.
                    MailAction::Flag(my_mail_model::FlagChange::Complete)
                    | MailAction::Focus(_)
                        if self.labels.is_some() =>
                    {
                        MailAction::Flag(my_mail_model::FlagChange::Clear)
                    }
                    action => action,
                };
                self.act(&chosen, &action);
            }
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
                self.wanted.clear();
                self.promised.clear();
                self.awaited.clear();
                self.db(|db| undo(db, None));
            }
            Event::TryAgain => {
                let told = self.db(steps::failures);
                if !told.is_empty() {
                    self.expected.clear();
                    self.wanted.clear();
                    self.promised.clear();
                    self.awaited.clear();
                }
                let now = self.now;
                for failure in told {
                    self.db(|db| try_again(db, failure.step, now));
                }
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
            Event::Relabel(which, to) => self.relabel(which, to),
            Event::Labels => self.sync_labels(),
            Event::Restart(folder) => {
                if let Some(folder) = self.nth_folder(folder) {
                    self.restart(&folder);
                }
            }
            Event::Elsewhere(number, what) => self.elsewhere(number, what),
            Event::Wait => {
                self.wait(300_000);
                self.wake();
            }
            Event::Stubborn(number, pretence) => {
                self.stubborn.insert(format!("m{number}"), pretence);
            }
            Event::AlwaysBusy(MAILS) => self.is_busy_with_folders = true,
            Event::AlwaysBusy(number) => {
                self.busy.insert(format!("m{number}"));
            }
            Event::NewRun => self.db(steps::new_run),
            Event::Renumber(folder) => {
                if let Some(folder) = self.nth_folder(folder) {
                    self.renumber(&folder);
                }
            }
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
    fn both_sides_agree_in_the_end(
        kind in prop_oneof![
            Just(Kind::Usual),
            Just(Kind::NewIds),
            Just(Kind::OneCursor),
            Just(Kind::Labels)
        ],
        events in proptest::collection::vec(event(), 1..40),
    ) {
        let mut world = World::new(kind);
        for event in events {
            world.run(event);
        }
        world.settle();
    }
}

/// The server says that it moved a mail and does not, and another device changed the mail, which nobody heard of. The user takes the move back
/// before that is known, and moves it again.
#[test]
fn a_mail_that_was_not_moved_and_is_moved_again_is_where_the_user_wants_it() {
    let mut world = World::new(Kind::Usual);
    for event in [
        Event::Stubborn(2, Pretence::Ok),
        Event::Elsewhere(2, 1),
        Event::MoveToWork(vec![2]),
        Event::Work(Fate::Done),
        Event::Undo,
        Event::MoveToWork(vec![2]),
    ] {
        world.run(event);
    }
    // The inbox still names it. That can be older than the move, so it is no answer.
    world.sync_folder("inbox", usize::MAX);
    assert_eq!(world.shown_folder("m2"), "work");
    world.settle();
    // Nor did it arrive, the server says when it is asked: now it is put back, and the user hears of it.
    assert_eq!(world.shown_folder("m2"), "inbox");
    let told = world.db(steps::failures);
    assert_eq!(told.len(), 1, "{told:?}");
}

/// The answer to a snooze was lost. The mail came in once more under its new id, and is then moved out of the Snoozed folder in both its rows, which
/// the server says it did and did not.
#[test]
fn a_mail_of_two_rows_that_did_not_leave_the_snoozed_folder_has_its_time() {
    let mut world = World::new(Kind::NewIds);
    for event in [
        Event::Act(vec![0], MailAction::Archive),
        Event::Act(vec![0], MailAction::Snooze(SOON)),
        Event::Work(Fate::Done),
        Event::Work(Fate::Done),
        Event::Work(Fate::AnswerLost),
        Event::Page(3, 1),
        Event::Stubborn(0, Pretence::Ok),
        Event::MoveToWork(vec![0, 0]),
    ] {
        world.run(event);
    }
    world.settle();
}

/// Another device puts its own label on a mail and gives it another name, while the user puts one on that mail too. Both are there.
#[test]
fn a_label_that_another_device_put_on_and_renamed_stays_beside_the_users() {
    let mut world = World::new(Kind::Labels);
    let red = MailAction::Categories {
        add: vec![CategoryName::new("Red").unwrap()],
        remove: vec![CategoryName::new("Blue").unwrap()],
    };
    for event in [
        Event::Relabel(0, None),
        Event::Elsewhere(2, 4),
        Event::Relabel(0, Some("Navy")),
        Event::Act(vec![2], red),
        Event::Work(Fate::AnswerLost),
    ] {
        world.run(event);
    }
    world.settle();
    assert_eq!(
        world.mails["m2"].categories,
        BTreeSet::from(["Navy".to_owned(), "Red".to_owned()])
    );
}

#[test]
fn the_flagged_list_and_the_inbox_can_be_marked_as_read() {
    let mut world = World::new(Kind::Usual);
    let now = world.now;
    let acted = world.db(|db| mark_all_read(db, ListScope::AllInboxes, now));
    assert_eq!(acted.done.unwrap().messages, 1);
    world.settle();
}

/// Another device had moved the mail, which nobody heard of, before the server said that it did two moves and did neither. From here that is the
/// same as if they had been done and the other device had moved it last: nothing is told, and the mail is where the server has it.
#[test]
fn a_mail_that_another_device_moved_before_is_where_it_put_it() {
    let mut world = World::new(Kind::Usual);
    for event in [
        Event::Act(vec![3], MailAction::Delete),
        Event::Stubborn(3, Pretence::Ok),
        Event::Elsewhere(3, 5),
        Event::Work(Fate::Done),
        Event::MoveToWork(vec![3]),
    ] {
        world.run(event);
    }
    world.settle();
    assert_eq!(world.mails["m3"].folder, "inbox");
    assert_eq!(world.db(steps::failures), []);
}

/// Another device moves a mail that waits to be deleted, and the user deletes it where it is then as well: both go, and nothing else.
#[test]
fn a_mail_can_be_deleted_under_its_old_id_and_its_new_one() {
    let mut world = World::new(Kind::NewIds);
    for event in [
        Event::Act(vec![1], MailAction::DeleteForever),
        Event::Elsewhere(1, 2),
        Event::Page(2, 1),
        Event::Page(3, 1),
        Event::Act(vec![1], MailAction::Delete),
    ] {
        world.run(event);
    }
    world.settle();
    assert!(!world.mails.contains_key("m1"));
    assert_eq!(world.mails.len(), usize::from(MAILS) - 1);
}

/// Another device moved a mail away and back, and only the first move was heard of: it is here twice. The user snoozes the older row and then marks the
/// newer one as junk. Both turn out to be one mail, and what the user did last holds.
#[test]
fn what_was_done_last_to_a_mail_that_is_here_twice_holds() {
    let mut world = World::new(Kind::NewIds);
    for event in [
        Event::Elsewhere(2, 2),
        Event::Page(2, 1),
        Event::Elsewhere(2, 5),
        Event::Act(vec![2], MailAction::Snooze(LATE)),
        // Of two, the newer rows.
        Event::Act(vec![0, 2], MailAction::Junk),
    ] {
        world.run(event);
    }
    world.settle();
    assert_eq!(world.mails["m2"].folder, "junk");
}

/// The server failed to say whether it moved a mail, the user deletes it for good where it is shown, the folder it was in is numbered anew, and
/// only a part of it is found again: whether somebody put the mail back there, nobody can say, so its deletion keeps the id that is no more.
#[test]
fn a_part_of_a_folder_found_again_leaves_such_a_deletion_alone() {
    let mut world = World::new(Kind::NewIds);
    for event in [
        Event::Act(vec![3, 1], MailAction::Delete),
        Event::Work(Fate::Failing),
        Event::Act(vec![3], MailAction::Delete),
        Event::Renumber(3),
        Event::Act(vec![0], MailAction::Read(false)),
        Event::Page(3, 1),
    ] {
        world.run(event);
    }
    world.settle();
}

/// A mail is deleted for good, the answer is lost, and its folder is numbered anew: nobody can say any more whether it is gone. That ends, and is
/// told.
#[test]
fn a_deletion_under_a_number_that_is_no_more_comes_to_an_end() {
    for fate in [Fate::AnswerLost, Fate::RequestLost] {
        let mut world = World::new(Kind::NewIds);
        for event in [
            Event::Act(vec![3], MailAction::DeleteForever),
            Event::Work(fate),
            Event::Renumber(3),
        ] {
            world.run(event);
        }
        world.settle();
    }
}

#[test]
fn a_message_deleted_elsewhere_between_an_answer_and_a_full_pass_goes() {
    let mut world = World::new(Kind::Usual);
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

/// The server does not delete a mail, and numbers its folder anew: the mail is known by its `Message-ID` still, and what the user does to it
/// goes with it.
#[test]
fn a_mail_that_was_not_deleted_after_all_is_found_again() {
    let mut world = World::new(Kind::NewIds);
    for event in [
        Event::Act(vec![1], MailAction::DeleteForever),
        Event::Work(Fate::Refused),
        Event::Renumber(0),
        Event::Act(vec![1], MailAction::Flag(my_mail_model::FlagChange::Set)),
    ] {
        world.run(event);
    }
    world.settle();
}

/// A server that says OK and does nothing: the work comes to an end, both sides agree, and the user hears of it.
#[test]
fn a_stubborn_server_is_given_up() {
    for kind in [Kind::Usual, Kind::NewIds, Kind::OneCursor, Kind::Labels] {
        for pretence in [Pretence::Ok, Pretence::Seen, Pretence::Silence] {
            let mut world = World::new(kind);
            world.run(Event::Stubborn(1, pretence));
            world.run(Event::Act(vec![1], MailAction::Delete));
            world.settle();
            assert_eq!(world.mails["m1"].folder, "inbox");
            let told = world.db(steps::failures);
            assert_eq!(told.len(), 1, "{kind:?} {pretence:?}");
        }
    }
}

/// The server said that it moved a message back and did not, and its folder tells of the time before: the message is nowhere else to be named
/// again, and yet it stays.
#[test]
fn a_message_that_only_seemed_to_come_back_is_not_lost() {
    let histories = [
        vec![
            Event::Act(vec![2], MailAction::Delete),
            Event::Work(Fate::Done),
            Event::Page(2, 1),
            Event::Undo,
            Event::Stubborn(2, Pretence::Ok),
        ],
        vec![
            Event::Stubborn(2, Pretence::Ok),
            Event::MoveToWork(vec![2]),
            Event::Work(Fate::Done),
            Event::Restart(3),
        ],
    ];
    for events in histories {
        let mut world = World::new(Kind::Usual);
        for event in events {
            world.run(event);
        }
        world.settle();
        assert!(world.mails.contains_key("m2"));
    }
}

/// One mail has two rows after a lost answer, and the older one gets its present id last: they are found to be one, and what the user did to
/// either of them goes on.
#[test]
fn two_rows_of_a_mail_that_was_moved_again_become_one() {
    let histories = [
        vec![
            Event::MoveToWork(vec![0]),
            Event::Work(Fate::AnswerLost),
            Event::Page(3, 1),
            Event::Elsewhere(0, 2),
            Event::Act(
                vec![0, 0],
                MailAction::Flag(my_mail_model::FlagChange::Complete),
            ),
        ],
        vec![
            Event::Act(vec![0], MailAction::Read(false)),
            Event::Act(
                vec![2],
                MailAction::Flag(my_mail_model::FlagChange::Complete),
            ),
            Event::Elsewhere(2, 3),
            Event::Page(3, 1),
            Event::Elsewhere(2, 2),
            Event::Act(vec![2, 0], MailAction::Snooze(LATE)),
        ],
    ];
    for events in histories {
        let mut world = World::new(Kind::NewIds);
        for event in events {
            world.run(event);
        }
        world.settle();
        assert_eq!(world.rows().len(), usize::from(MAILS));
        assert_eq!(world.db(steps::failures), []);
    }
}

/// Another device moved the message, the server told of that, and then it says that it did our move and does not: the user hears of it, although
/// the message is not where the user saw it before the first move.
#[test]
fn a_move_that_was_not_done_is_told_wherever_the_message_was() {
    let mut world = World::new(Kind::Usual);
    for event in [
        Event::MoveToWork(vec![1]),
        Event::Work(Fate::AnswerLost),
        Event::Elsewhere(1, 2),
        Event::Stubborn(1, Pretence::Ok),
        Event::Undo,
        Event::MoveToWork(vec![1]),
    ] {
        world.run(event);
    }
    world.settle();
    assert_eq!(world.mails["m1"].folder, "trash");
    assert_eq!(world.db(steps::failures).len(), 1);
}

/// Another device changes a message, a page of the folder it goes to is read, and it is moved there: that page's cursor is past the change.
#[test]
fn what_another_device_changed_before_a_move_is_not_lost() {
    for (events, kind) in [
        (
            vec![
                Event::Elsewhere(1, 4),
                Event::Page(3, 1),
                Event::MoveToWork(vec![1]),
            ],
            Kind::Usual,
        ),
        (
            vec![
                Event::Elsewhere(2, 1),
                Event::Page(2, 1),
                Event::Act(vec![2], MailAction::Delete),
            ],
            Kind::Usual,
        ),
        // One cursor for all of it: what is moved and moved back is where it was.
        (
            vec![
                Event::Act(vec![0], MailAction::Delete),
                Event::Work(Fate::Done),
                Event::Elsewhere(0, 5),
            ],
            Kind::OneCursor,
        ),
    ] {
        let mut world = World::new(kind);
        for event in events {
            world.run(event);
        }
        world.settle();
    }
}

/// The four histories that found it, in short: the mailbox is to be read anew, the server answers for a message, and another device
/// destroys it before the first page. No page names it and no history tells of it, and yet it has to go.
#[test]
fn a_message_destroyed_between_an_answer_and_the_pass_over_a_mailbox_goes() {
    let categories = MailAction::Categories {
        add: vec![CategoryName::new("Red").unwrap()],
        remove: vec![CategoryName::new("Blue").unwrap()],
    };
    let flag = MailAction::Flag(my_mail_model::FlagChange::Set);
    let histories = [
        (
            0,
            vec![
                Event::Act(vec![0], MailAction::Read(false)),
                Event::Act(vec![0], flag),
                Event::Restart(0),
                Event::Work(Fate::AnswerLost),
                Event::Work(Fate::Done),
            ],
        ),
        (
            2,
            vec![
                Event::Restart(0),
                Event::Act(vec![0], MailAction::Delete),
                Event::Act(vec![0], MailAction::Delete),
                Event::Act(vec![2], MailAction::Junk),
                Event::Work(Fate::Done),
            ],
        ),
        (
            2,
            vec![
                Event::Act(vec![2], categories.clone()),
                Event::Restart(0),
                Event::Work(Fate::Done),
                Event::Undo,
            ],
        ),
        (
            3,
            vec![
                Event::Restart(0),
                Event::Act(vec![3], categories),
                Event::Work(Fate::Done),
                Event::Undo,
            ],
        ),
    ];
    for (destroyed, events) in histories {
        let mut world = World::new(Kind::OneCursor);
        for event in events {
            world.run(event);
        }
        world.run(Event::Elsewhere(destroyed, 0));
        world.settle();
        assert!(!world.local().contains_key(&format!("m{destroyed}")));
    }
}

#[test]
fn a_message_deleted_elsewhere_right_after_an_answer_placed_it_goes() {
    let mut world = World::new(Kind::Usual);
    world.act(&[0], &MailAction::Delete);
    // The move arrives and its answer is lost, so the server is asked where the message is.
    assert!(world.work(Fate::AnswerLost));
    assert!(world.work(Fate::Done));
    // It goes before a page of Deleted Items ever named it: no page will say that it went.
    world.run(Event::Elsewhere(0, 0));
    world.settle();
    assert!(!world.local().contains_key("m0"));
}

/// Found under an id that no page had named, and gone again before one did: no page will say that it went.
#[test]
fn a_message_found_under_another_id_that_goes_before_a_page_named_it_is_there_once() {
    let mut world = World::new(Kind::NewIds);
    for event in [
        Event::MoveToWork(vec![2]),
        Event::Work(Fate::AnswerLost),
        Event::Elsewhere(2, 5),
        Event::Undo,
        Event::Work(Fate::Done),
        Event::Elsewhere(2, 2),
    ] {
        world.run(event);
    }
    world.settle();
}

/// The server says that it moved a message into the junk folder and does not, and the same when it is taken out again. It lies where another
/// device had put it, which is where the server had it last, and the user hears of it.
#[test]
fn two_moves_that_were_only_claimed_are_told() {
    let mut world = World::new(Kind::Usual);
    for event in [
        Event::Act(vec![2], MailAction::Delete),
        Event::Work(Fate::Done),
        Event::Elsewhere(2, 3),
        Event::Act(vec![2], MailAction::Junk),
        Event::Stubborn(2, Pretence::Ok),
        Event::Work(Fate::AnswerLost),
        Event::Work(Fate::Refused),
        Event::Work(Fate::Done),
        Event::Act(vec![2], MailAction::NotJunk),
    ] {
        world.run(event);
    }
    world.settle();
}
