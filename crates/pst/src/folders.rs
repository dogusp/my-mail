//! The folders of a file, how much is in each, and the messages in one ([MS-PST] 2.4.4 and 2.4.8).
//!
//! In a whole file the tables of each folder say it all. Where a table is broken, and for what no folder knows any
//! more, all nodes of the file are gone through instead: each says which folder it belongs to.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read, Seek};
use std::sync::Arc;

use my_mail_model::Timestamp;

use crate::entry_id::node_of;
use crate::error::{Damage, Fault, whole};
use crate::ids::{
    FOLDER, FolderId, MESSAGE, MessageId, ROOT, STORE, folders_in, kind, messages_in,
};
use crate::kinds::{FolderKind, ItemKind};
use crate::ltp::{MAX_VALUE, Props, Table, Value};
use crate::ndb::{Listed, Ndb};
use crate::pst::read_error;
use crate::text::subject;
use crate::time::timestamp;
use crate::{Pst, PstError};

const MAX_FOLDERS: usize = 100_000;
const MAX_ITEMS: u64 = 50_000_000;
/// Folders in each other. What is deeper is shown at the top.
const MAX_DEPTH: usize = 64;

/// The bytes of a folder's name, and the characters of a subject in a list.
const MAX_NAME: usize = 2048;
const MAX_SUBJECT: usize = 1000;

/// `PidTagDisplayName`, `PidTagContainerClass`, `PidTagAdditionalRenEntryIds`.
const NAME: u16 = 0x3001;
const CLASS: u16 = 0x3613;
const MORE_FOLDERS: u16 = 0x36d8;
/// Which of those is the one for junk ([MS-OXOSFLD] 2.2.4).
const JUNK: usize = 4;
/// The properties of a store that name its folders ([MS-PST] 2.4.3.1, [MS-OXOSFLD]).
const TOP: u16 = 0x35e0;
const ROLES: [(u16, Role); 3] = [
    (0x35e2, Role::Outbox),
    (0x35e3, Role::Deleted),
    (0x35e4, Role::Sent),
];

/// What a folder is used for, when the file says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Role {
    /// Deleted mail.
    Deleted,
    /// Junk.
    Junk,
    /// Sent mail.
    Sent,
    /// Mail that was to be sent.
    Outbox,
    /// No folder of the file: messages whose folder is not known any more ([`FolderId::FOUND`]). It has no name.
    Found,
}

/// A folder.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Folder {
    /// Its number.
    pub id: FolderId,
    /// The folder it is in; `None` at the top.
    pub parent: Option<FolderId>,
    /// Its name, as it stands in the file: it can be empty, and hold anything.
    pub name: String,
    /// What it holds.
    pub kind: FolderKind,
    /// What it is used for.
    pub role: Option<Role>,
    /// How many items are in it, without those in its folders. In a folder of mail some can be something else,
    /// such as an appointment that was deleted ([`Entry::kind`]).
    pub items: u64,
    /// Whether its name, its folders or the list of its messages is damaged. What could be found was.
    pub is_damaged: bool,
}

impl fmt::Debug for Folder {
    /// Without the name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Folder")
            .field("id", &self.id)
            .field("parent", &self.parent)
            .field("kind", &self.kind)
            .field("role", &self.role)
            .field("items", &self.items)
            .field("is_damaged", &self.is_damaged)
            .finish_non_exhaustive()
    }
}

/// How many items are in folders that hold no mail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LeftOut {
    /// Appointments.
    pub calendar: u64,
    /// Contacts.
    pub contacts: u64,
    /// Tasks.
    pub tasks: u64,
    /// Notes.
    pub notes: u64,
    /// Entries of journals.
    pub journal: u64,
    /// Everything else.
    pub other: u64,
}

/// What is in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contents {
    /// All folders, each after the one it is in.
    pub folders: Vec<Folder>,
    /// What is in those that hold no mail.
    pub left_out: LeftOut,
    /// Whether some of the file is damaged, as far as was seen.
    pub is_damaged: bool,
    /// Whether all of it was gone through. If not, the file asks for more than any real one, in folders or in work:
    /// folders can be missing and more messages can come out than were counted. That is a loss to be told.
    pub is_complete: bool,
}

impl Contents {
    /// How many items are in the folders of mail.
    #[must_use]
    pub fn mail(&self) -> u64 {
        let mail = self
            .folders
            .iter()
            .filter(|folder| folder.kind == FolderKind::Mail);
        mail.map(|folder| folder.items).sum()
    }

    /// The names from the top down to a folder, or nothing when there is no such folder.
    #[must_use]
    pub fn path(&self, folder: FolderId) -> Vec<&str> {
        let mut path = Vec::new();
        let mut wanted = Some(folder);
        // A folder comes after the one it is in, so this goes up once.
        for own in self.folders.iter().rev() {
            if Some(own.id) == wanted {
                path.push(own.name.as_str());
                wanted = own.parent;
            }
        }
        path.reverse();
        path
    }
}

/// What comes after a place in a folder ([`Pst::next_message`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A message.
    Message(Entry),
    /// None yet, and one call may not do more work. There may be more: go on after this number. It is not that of a
    /// message of this folder, and larger than the one that was given, so going on ends.
    Pause(MessageId),
    /// There is no other.
    End,
}

/// A message in a folder, as its list shows it. Together with the folder's path it names the message when it cannot
/// be read.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its number: where to go on after it.
    pub id: MessageId,
    /// Its subject, or the first 1000 characters of it.
    pub subject: Option<String>,
    /// When it came, or was sent.
    pub date: Option<Timestamp>,
    /// How large it is, about.
    pub size: Option<u64>,
    /// What it is. Only [`ItemKind::Mail`] can be written.
    pub kind: ItemKind,
}

impl fmt::Debug for Entry {
    /// Without the subject.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Entry")
            .field("id", &self.id)
            .field("size", &self.size)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// How the messages of a folder are found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    /// By its table.
    Table,
    /// By going through all nodes.
    Nodes,
}

/// A folder that was seen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Known {
    list: List,
    depth: usize,
    /// Whether it belongs to what the owner of the file sees.
    is_inside: bool,
}

/// Rows of the table a caller is going through, read ahead.
#[derive(Debug, Default)]
pub(crate) struct NextRows {
    folder: u32,
    /// The number they were looked for from.
    from: u64,
    rows: Vec<(u32, u32)>,
}

/// What is collected while going through the folders.
struct Survey {
    folders: Vec<Folder>,
    /// The numbers of those.
    shown: HashSet<u32>,
    known: HashMap<u32, Known>,
    /// The folders that were named so far. A real file names each once ([MS-PST] 2.4.4.4), so a second time is damage.
    named: HashSet<u32>,
    /// The folder everything the owner sees is in.
    top: Option<u32>,
    roles: HashMap<u32, Role>,
    is_damaged: bool,
    is_complete: bool,
}

/// A folder still to be looked at.
struct Next {
    nid: u32,
    parent: Option<u32>,
    depth: usize,
    is_inside: bool,
}

impl<R: Read + Seek> Pst<R> {
    /// What is in the file: its folders and how much is in each. The messages are not read, so this takes a
    /// moment even for a large file; a damaged one is read from its beginning to its end once.
    ///
    /// # Errors
    /// When the file has a password, cannot be read, or has no folders.
    pub fn contents(&mut self) -> Result<Contents, PstError> {
        if self.is_locked() {
            return Err(PstError::PasswordNeeded);
        }
        self.allow_work(64);
        let mut survey = Survey {
            folders: Vec::new(),
            shown: HashSet::new(),
            known: HashMap::new(),
            named: HashSet::new(),
            top: None,
            roles: HashMap::new(),
            is_damaged: self.about().is_cut_off || self.ndb.header().is_doubtful,
            is_complete: true,
        };
        match self.survey(&mut survey) {
            Err(Fault::Spent | Fault::Damaged(_)) => survey.is_complete = false,
            other => other.map_err(read_error)?,
        }
        survey.is_complete &= !self.ndb.is_incomplete;
        if survey.folders.is_empty() {
            if !survey.is_complete {
                return Err(PstError::TooMuchWork);
            }
            return Err(PstError::NoFolders);
        }
        let mut left_out = LeftOut::default();
        for folder in &mut survey.folders {
            folder.role = folder.role.or(survey.roles.get(&folder.id.0).copied());
            let count = match folder.kind {
                FolderKind::Mail => continue,
                FolderKind::Calendar => &mut left_out.calendar,
                FolderKind::Contacts => &mut left_out.contacts,
                FolderKind::Tasks => &mut left_out.tasks,
                FolderKind::Notes => &mut left_out.notes,
                FolderKind::Journal => &mut left_out.journal,
                FolderKind::Other => &mut left_out.other,
            };
            *count += folder.items;
        }
        self.known = Some(survey.known);
        self.is_complete = survey.is_complete;
        Ok(Contents {
            folders: survey.folders,
            left_out,
            is_damaged: survey.is_damaged || self.ndb.is_broken || !survey.is_complete,
            is_complete: survey.is_complete,
        })
    }

    fn survey(&mut self, survey: &mut Survey) -> Result<(), Fault> {
        self.read_store(survey)?;
        let root = Next {
            nid: ROOT,
            parent: None,
            depth: 0,
            is_inside: survey.top.is_none(),
        };
        self.walk(survey, root)?;
        if survey.is_damaged || self.ndb.is_broken {
            self.find_folders(survey)?;
            self.count_by_nodes(survey)?;
        }
        Ok(())
    }

    /// Which folders the store names.
    fn read_store(&mut self, survey: &mut Survey) -> Result<(), Fault> {
        let ndb = &mut self.ndb;
        let props = match whole(ndb.node(STORE))? {
            Ok(Some(store)) => whole(Props::open(ndb, store.node))?,
            Ok(None) => Err(Damage::MissingNode),
            Err(damage) => Err(damage),
        };
        let Ok(props) = props else {
            survey.is_damaged = true;
            return Ok(());
        };
        let mut folder = |id| {
            let value = whole(props.get(ndb, id))?.unwrap_or_default();
            Ok::<_, Fault>(value.and_then(Value::bytes).as_deref().and_then(node_of))
        };
        survey.top = folder(TOP)?;
        for (id, role) in ROLES {
            if let Some(nid) = folder(id)? {
                survey.roles.insert(nid, role);
            }
        }
        // A top that is no folder would hide them all.
        if let Some(top) = survey.top
            && !matches!(whole(self.ndb.node(top))?, Ok(Some(_)) if kind(top) == FOLDER)
        {
            survey.top = None;
            survey.is_damaged = true;
        }
        Ok(())
    }

    /// Goes through a folder and all below it.
    fn walk(&mut self, survey: &mut Survey, first: Next) -> Result<(), Fault> {
        survey.named.insert(first.nid);
        let mut waiting = vec![first];
        while let Some(mut next) = waiting.pop() {
            if survey.known.len() >= MAX_FOLDERS {
                survey.is_complete = false;
                break;
            }
            let is_top = survey.top == Some(next.nid);
            if next.depth > MAX_DEPTH {
                next.parent = None;
                next.depth = 0;
            }
            let (folder, list) = self.folder(survey, &next)?;
            survey.is_damaged |= folder.is_damaged;
            survey.known.insert(
                next.nid,
                Known {
                    list,
                    depth: next.depth,
                    is_inside: next.is_inside || is_top,
                },
            );
            let children = whole(self.folders_in(next.nid))?;
            let children = children.unwrap_or_else(|_| {
                survey.is_damaged = true;
                Vec::new()
            });
            // The top itself is not shown, unless somebody put mail into it.
            let is_hidden = !next.is_inside || (next.nid == ROOT && folder.items == 0);
            let is_shown = !is_hidden || (is_top && folder.items > 0);
            if is_shown {
                survey.shown.insert(next.nid);
                survey.folders.push(folder);
            }
            // Each has one parent (2.2.2.7.7.4.1), so what is named again is not another folder.
            let count = children.len();
            let children = children
                .into_iter()
                .filter(|child| survey.named.insert(*child));
            let children = children.collect::<Vec<_>>();
            survey.is_damaged |= children.len() < count;
            for child in children.into_iter().rev() {
                waiting.push(Next {
                    nid: child,
                    parent: is_shown.then_some(next.nid),
                    depth: next.depth + 1,
                    is_inside: next.is_inside || is_top,
                });
            }
        }
        Ok(())
    }

    /// Reads what a folder says of itself, and counts its messages.
    fn folder(&mut self, survey: &mut Survey, next: &Next) -> Result<(Folder, List), Fault> {
        let mut folder = Folder {
            id: FolderId(next.nid),
            parent: next.parent.map(FolderId),
            name: String::new(),
            kind: FolderKind::Mail,
            role: None,
            items: 0,
            is_damaged: false,
        };
        let (page, ndb) = (self.options.code_page, &mut self.ndb);
        let props = match whole(ndb.node(next.nid))? {
            Ok(Some(node)) => whole(Props::open(ndb, node.node))?.ok(),
            _ => None,
        };
        if let Some(props) = props {
            let mut get = |id| {
                // A name is far shorter; 100,000 of the longest have to fit into the memory.
                let most = if id == MORE_FOLDERS {
                    MAX_VALUE
                } else {
                    MAX_NAME
                };
                let value = whole(props.get_up_to(ndb, id, most))?;
                folder.is_damaged |= value.is_err();
                Ok::<_, Fault>(value.unwrap_or_default())
            };
            let name = get(NAME)?.and_then(|name| name.text(page));
            let class = get(CLASS)?.and_then(|class| class.text(page));
            if let Some(Value::ManyBytes(ids)) = get(MORE_FOLDERS)?
                && let Some(junk) = ids.get(JUNK).and_then(|id| node_of(id))
            {
                survey.roles.entry(junk).or_insert(Role::Junk);
            }
            folder.name = name.unwrap_or_default();
            folder.kind = FolderKind::of(&class.unwrap_or_default());
        } else {
            folder.is_damaged = true;
        }
        let list = if let Ok(items) = whole(self.count(next.nid))? {
            folder.items = items;
            List::Table
        } else {
            folder.is_damaged = true;
            List::Nodes
        };
        Ok((folder, list))
    }

    /// The table with this number.
    fn table(&mut self, nid: u32) -> Result<Arc<Table>, Fault> {
        if let Some(table) = self.tables.get(&nid) {
            return Ok(table);
        }
        let node = self.ndb.node(nid)?.ok_or(Damage::MissingNode)?;
        let table = Arc::new(Table::open(&mut self.ndb, node.node)?);
        self.tables.put(nid, table.clone());
        Ok(table)
    }

    /// How many messages the table of a folder names.
    fn count(&mut self, folder: u32) -> Result<u64, Fault> {
        let table = self.table(messages_in(folder))?;
        let (mut count, mut first) = (0, 0);
        loop {
            let rows = table.row_ids(&mut self.ndb, first)?;
            let Some((last, _)) = rows.last() else {
                return Ok(count);
            };
            first = u64::from(*last) + 1;
            count += rows.iter().filter(|(id, _)| kind(*id) == MESSAGE).count() as u64;
            if count > MAX_ITEMS {
                return Err(Damage::Limit.into());
            }
        }
    }

    /// The folders in a folder.
    fn folders_in(&mut self, folder: u32) -> Result<Vec<u32>, Fault> {
        let table = self.table(folders_in(folder))?;
        let (mut found, mut first) = (Vec::new(), 0);
        loop {
            let rows = table.row_ids(&mut self.ndb, first)?;
            let Some((last, _)) = rows.last() else {
                return Ok(found);
            };
            first = u64::from(*last) + 1;
            // Folders that hold the results of a search have another kind.
            found.extend(
                rows.iter()
                    .map(|(id, _)| *id)
                    .filter(|id| kind(*id) == FOLDER),
            );
            if found.len() > MAX_FOLDERS {
                // They are looked for by nodes then, which says that there are too many.
                return Err(Damage::Limit.into());
            }
        }
    }

    /// Finds the folders no table named.
    fn find_folders(&mut self, survey: &mut Survey) -> Result<(), Fault> {
        let mut lost = Vec::new();
        let mut after = None;
        while let Some(node) = self.ndb.next_node(after)? {
            after = Some(node.nid);
            if kind(node.nid) == FOLDER && !survey.known.contains_key(&node.nid) {
                if lost.len() >= MAX_FOLDERS {
                    survey.is_complete = false;
                    break;
                }
                lost.push(node);
            }
        }
        let numbers = lost.iter().map(|node| node.nid).collect::<HashSet<_>>();
        // First those that hang on one that is known, or on nothing: the others are below them.
        lost.sort_by_key(|node| numbers.contains(&node.parent));
        for node in lost {
            // Another one that was lost may have named it.
            if survey.known.contains_key(&node.nid) {
                continue;
            }
            let above = survey.known.get(&node.parent).copied();
            let is_shown = survey.shown.contains(&node.parent);
            let next = Next {
                nid: node.nid,
                parent: is_shown.then_some(node.parent),
                depth: above.map_or(0, |above| above.depth + 1),
                is_inside: above.is_none_or(|above| above.is_inside),
            };
            self.walk(survey, next)?;
        }
        Ok(())
    }

    /// Counts the messages of the folders whose table is broken, and those no folder knows.
    fn count_by_nodes(&mut self, survey: &mut Survey) -> Result<(), Fault> {
        let mut counts = HashMap::<u32, u64>::new();
        let result = self.count_nodes(&survey.known, &mut counts);
        if result.is_err() {
            // What was found so far is shown, and this folder is where the rest may be.
            counts.entry(FolderId::FOUND.0).or_default();
        }
        for folder in &mut survey.folders {
            if let Some(count) = counts.remove(&folder.id.0) {
                folder.items = count;
            }
        }
        if let Some(items) = counts.remove(&FolderId::FOUND.0) {
            survey.folders.push(Folder {
                id: FolderId::FOUND,
                parent: None,
                name: String::new(),
                kind: FolderKind::Mail,
                role: Some(Role::Found),
                items,
                is_damaged: false,
            });
        }
        result
    }

    fn count_nodes(
        &mut self,
        known: &HashMap<u32, Known>,
        counts: &mut HashMap<u32, u64>,
    ) -> Result<(), Fault> {
        let mut after = None;
        while let Some(node) = self.ndb.next_node(after)? {
            after = Some(node.nid);
            if kind(node.nid) == MESSAGE
                && let Some(folder) = self.folder_of(known, node)?
            {
                *counts.entry(folder.0).or_default() += 1;
            }
        }
        Ok(())
    }

    /// The folder a message is listed in because no table does it.
    fn folder_of(
        &mut self,
        known: &HashMap<u32, Known>,
        message: Listed,
    ) -> Result<Option<FolderId>, Fault> {
        let Some(folder) = known.get(&message.parent) else {
            return Ok(Some(FolderId::FOUND));
        };
        if !folder.is_inside {
            return Ok(None);
        }
        if folder.list == List::Nodes {
            return Ok(Some(FolderId(message.parent)));
        }
        let table = whole(self.table(messages_in(message.parent)))?;
        let has_row = match table {
            Ok(table) => whole(table.has_row(&mut self.ndb, message.nid))?,
            Err(damage) => Err(damage),
        };
        Ok(matches!(has_row, Ok(false)).then_some(FolderId::FOUND))
    }

    /// The message in `folder` that comes after `after`; the first one for `None`.
    ///
    /// Messages come in the order of their numbers, so a place is remembered by [`Entry::id`] alone, and reading can
    /// go on there another day. A call does a bounded amount of work: in a damaged file it can end with
    /// [`Step::Pause`].
    ///
    /// # Errors
    /// When the file has a password or cannot be read; the same place can be asked for again then. When it cannot
    /// go on for the work that is allowed: [`PstError::TooMuchWork`], and what is left of the folder is lost. A folder
    /// that is not in [`Contents`] gives that too when those are not complete, and otherwise has no message.
    pub fn next_message(
        &mut self,
        folder: FolderId,
        after: Option<MessageId>,
    ) -> Result<Step, PstError> {
        if self.is_locked() {
            return Err(PstError::PasswordNeeded);
        }
        let known = if let Some(known) = self.known.take() {
            known
        } else {
            self.contents()?;
            self.known.take().unwrap_or_default()
        };
        let after = after.map(|after| after.0);
        self.allow_work(4);
        let mut next = self.next_in(&known, folder, after);
        if let Err(Fault::Spent) = next {
            // Not even one step further: that needs more than usual, as much as the list of folders may.
            self.allow_work(64);
            next = self.next_in(&known, folder, after);
        }
        self.known = Some(known);
        next.map_err(read_error)
    }

    /// One call's worth of [`Self::next_message`]. [`Fault::Spent`] only when it got nowhere.
    fn next_in(
        &mut self,
        known: &HashMap<u32, Known>,
        folder: FolderId,
        after: Option<u32>,
    ) -> Result<Step, Fault> {
        let list = known.get(&folder.0).map(|known| known.list);
        match list {
            // It may be one of those that were not reached.
            None if folder != FolderId::FOUND && !self.is_complete => Err(Fault::Spent),
            None if folder != FolderId::FOUND => Ok(Step::End),
            Some(List::Table) => self.next_row(folder.0, after),
            _ => self.next_of_nodes(known, folder, after),
        }
    }

    /// The next message of a folder without a table.
    fn next_of_nodes(
        &mut self,
        known: &HashMap<u32, Known>,
        folder: FolderId,
        after: Option<u32>,
    ) -> Result<Step, Fault> {
        let mut last = after;
        loop {
            let found = match self.ndb.next_node(last) {
                Ok(None) => return Ok(Step::End),
                Ok(Some(node)) => {
                    // Before the more costly question.
                    let is_possible = kind(node.nid) == MESSAGE
                        && (folder == FolderId::FOUND || node.parent == folder.0);
                    if is_possible {
                        self.folder_of(known, node)
                            .map(|own| (node.nid, own == Some(folder)))
                    } else {
                        Ok((node.nid, false))
                    }
                }
                Err(fault) => Err(fault),
            };
            match found {
                Ok((nid, true)) => return self.entry_of_message(nid).map(Step::Message),
                Ok((nid, false)) => last = Some(nid),
                Err(Fault::Spent) => return pause(after, last),
                Err(fault) => return Err(fault),
            }
        }
    }

    /// The next message in the table of a folder. Its rows are numbered like the messages ([MS-PST] 2.4.4.5.2), in
    /// rising order (2.3.4.3).
    fn next_row(&mut self, folder: u32, after: Option<u32>) -> Result<Step, Fault> {
        let mut last = after;
        loop {
            let first = last.map_or(0, |last| u64::from(last) + 1);
            let read = &self.next_rows;
            if read.folder == folder && read.from <= first {
                let index = read.rows.partition_point(|(id, _)| u64::from(*id) < first);
                if let Some((id, row)) = read.rows.get(index).copied() {
                    if kind(id) == MESSAGE {
                        return self.entry_in_table(folder, id, row).map(Step::Message);
                    }
                    last = Some(id);
                    continue;
                }
            }
            let rows = self
                .table(messages_in(folder))
                .and_then(|table| table.row_ids(&mut self.ndb, first));
            match rows {
                Ok(rows) if rows.is_empty() => return Ok(Step::End),
                Ok(rows) => {
                    self.next_rows = NextRows {
                        folder,
                        from: first,
                        rows,
                    };
                }
                Err(Fault::Spent) => return pause(after, last),
                Err(fault) => return Err(fault),
            }
        }
    }

    /// What the row of a message says of it, or the message itself.
    fn entry_in_table(&mut self, folder: u32, id: u32, row: u32) -> Result<Entry, Fault> {
        let page = self.options.code_page;
        let entry = self
            .table(messages_in(folder))
            .and_then(|table| entry_of_row(&mut self.ndb, &table, id, row, page));
        match entry {
            Ok(entry) => Ok(entry),
            Err(Fault::Damaged(_) | Fault::Spent) => self.entry_of_message(id),
            Err(fault) => Err(fault),
        }
    }

    /// What a message says of itself. Of one that cannot be read, or not with the work that is left, only the number
    /// is known.
    fn entry_of_message(&mut self, id: u32) -> Result<Entry, Fault> {
        let mut entry = Entry::unknown(id);
        match self.fill_from_message(&mut entry) {
            Ok(()) | Err(Fault::Damaged(_) | Fault::Spent) => Ok(entry),
            Err(fault) => Err(fault),
        }
    }

    fn fill_from_message(&mut self, entry: &mut Entry) -> Result<(), Fault> {
        let ndb = &mut self.ndb;
        let node = ndb.node(entry.id.0)?.ok_or(Damage::MissingNode)?;
        let props = Props::open(ndb, node.node)?;
        entry.fill(self.options.code_page, |id| {
            Ok(whole(props.get(ndb, id))?.unwrap_or_default())
        })
    }
}

/// Where to go on when the work is used up. Without a step made there is no such place.
fn pause(after: Option<u32>, last: Option<u32>) -> Result<Step, Fault> {
    match last {
        Some(last) if after != Some(last) => Ok(Step::Pause(MessageId(last))),
        _ => Err(Fault::Spent),
    }
}

fn entry_of_row<R: Read + Seek>(
    ndb: &mut Ndb<R>,
    table: &Table,
    id: u32,
    row: u32,
    page: Option<u32>,
) -> Result<Entry, Fault> {
    let row = table.row(ndb, row)?;
    let mut entry = Entry::unknown(id);
    entry.fill(page, |id| table.cell(ndb, &row, id))?;
    Ok(entry)
}

impl Entry {
    const fn unknown(id: u32) -> Self {
        Self {
            id: MessageId(id),
            subject: None,
            date: None,
            size: None,
            kind: ItemKind::Mail,
        }
    }

    fn fill(
        &mut self,
        page: Option<u32>,
        mut get: impl FnMut(u16) -> Result<Option<Value>, Fault>,
    ) -> Result<(), Fault> {
        // PidTagSubject, PidTagMessageDeliveryTime, PidTagClientSubmitTime, PidTagMessageSize, PidTagMessageClass.
        let text = get(0x0037)?.and_then(|text| text.text(page));
        self.subject = text.map(|text| subject(&text).chars().take(MAX_SUBJECT).collect());
        for id in [0x0e06, 0x0039] {
            if let Some(Value::Time(ticks)) = get(id)? {
                self.date = self.date.or(timestamp(ticks));
            }
        }
        let size = get(0x0e08)?.and_then(|size| size.number());
        self.size = size.and_then(|size| u64::try_from(size).ok());
        let class = get(0x001a)?.and_then(|class| class.text(page));
        self.kind = ItemKind::of(&class.unwrap_or_default());
        Ok(())
    }
}
