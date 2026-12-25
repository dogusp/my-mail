//! An Outlook file as a source: the words of `my-mail-pst-helper` made those of this crate.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Seek as _, SeekFrom};
use std::path::PathBuf;

use my_mail_model::{FolderName, Timestamp};
use my_mail_pst::{Contents, FolderKind, ItemKind, MessageId};
use my_mail_pst_helper::{Error as HelperError, PstFile};

use crate::account::Ledger;
use crate::archive::number_of;
use crate::error::{OpenError, ReadError};
use crate::found::{
    Entry, FolderId, Found, Given, GivenItem, Key, Loss, Losses, Message, Role, ShelfFound, State,
    What, Why,
};
use crate::items;
use crate::record::{FileRecord, Print, SavedPath, Stamp};
use crate::shelves::ItemNow;
use crate::system;
use crate::tree::{Node, TOP, Tree};

/// The folder of messages whose own is not known (DESIGN, "Import and export").
const FOUND: &str = "Found without a folder";

/// See the module.
pub(crate) struct Outlook {
    path: PathBuf,
    pst: PstFile,
    /// Open here too, to see whether somebody writes into it.
    file: File,
    stamp: Stamp,
    print: Print,
}

impl Outlook {
    /// Opens it; with a `known` print only if it is the same file.
    pub(crate) async fn open(
        path: PathBuf,
        options: my_mail_pst_helper::Options,
        known: Option<Print>,
    ) -> Result<Self, OpenError> {
        let opened = {
            let path = path.clone();
            blocking(move || {
                let (file, metadata) = system::open_chosen(&path)?;
                let print = Print::of(&file)?;
                Ok::<_, OpenError>((file.try_clone()?, file, Stamp::of(&metadata), print))
            })
        };
        let (handed, file, stamp, print) = opened.await?;
        if known.is_some_and(|known| !known.is_untouched(&print)) {
            return Err(OpenError::Changed);
        }
        let pst = PstFile::open(handed, options).await?;
        if pst.about().is_working_copy {
            return Err(OpenError::WorkingCopy);
        }
        Ok(Self {
            path,
            pst,
            file,
            stamp,
            print,
        })
    }

    pub(crate) fn has_password(&self) -> bool {
        self.pst.about().has_password
    }

    pub(crate) async fn unlock(&mut self, password: &str) -> Result<bool, OpenError> {
        Ok(self.pst.unlock(password).await?)
    }

    pub(crate) fn files(&self) -> (Vec<SavedPath>, Vec<FileRecord>) {
        let file = FileRecord {
            root: 0,
            inside: SavedPath::Text(String::new()),
            is_message: false,
            cut: None,
            print: self.print,
        };
        (vec![SavedPath::new(&self.path)], vec![file])
    }

    /// Whether the file is still the one that was opened.
    async fn check(&mut self) -> Result<(), OpenError> {
        let (file, stamp, print) = (self.file.try_clone()?, self.stamp, self.print);
        self.stamp = blocking(move || {
            let now = Stamp::of(&file.metadata()?);
            if now != stamp && !print.has_same_content(&Print::of(&file)?) {
                return Err(OpenError::Changed);
            }
            Ok(now)
        })
        .await?;
        Ok(())
    }

    pub(crate) async fn read(&mut self, key: Key, out: &File) -> Result<Given, ReadError> {
        let id = u32::try_from(key.at).map_err(|_| ReadError::Damaged)?;
        let id = MessageId::from_number(id);
        let result = self.write(id, out).await;
        // What came out of a file that somebody wrote into is of no use, and neither is its failure.
        self.check().await?;
        let message = result?;
        let out = out.try_clone().map_err(ReadError::Output)?;
        let (number, has_date_line) = blocking(move || number_of(&out))
            .await
            .map_err(ReadError::Output)?;
        let mut losses = message
            .losses
            .into_iter()
            .map(|loss| Loss {
                what: Why::Outlook(loss.what),
                name: loss.name,
            })
            .collect::<Vec<_>>();
        if message.date.is_none() {
            losses.push(Loss {
                what: Why::Date,
                name: None,
            });
        }
        let own = Message {
            date: message
                .date
                .unwrap_or_else(|| Timestamp::from(self.stamp.changed())),
            number,
            size: message.size,
            state: State {
                is_read: message.is_read,
                is_draft: message.is_draft,
                ..State::default()
            },
            also_in: Vec::new(),
            has_date_line,
        };
        Ok(Given::new(own, losses))
    }

    /// Reads an appointment or a contact.
    pub(crate) async fn read_item(
        &mut self,
        at: u64,
        now: &ItemNow,
    ) -> Result<GivenItem, ReadError> {
        let id = u32::try_from(at).map_err(|_| ReadError::Damaged)?;
        let mut out = std::io::Cursor::new(Vec::new());
        let result = self
            .pst
            .write_item(MessageId::from_number(id), &mut out)
            .await;
        self.check().await?;
        let thing = result?;
        let mut text = out.into_inner();
        // A first try can have been longer.
        text.truncate(usize::try_from(thing.size).unwrap_or(usize::MAX));
        let now = now.clone();
        let item = tokio::task::spawn_blocking(move || match thing.kind {
            ItemKind::Calendar => items::Item::event(&text, &now.as_now()),
            _ => items::Item::contact(&text, false),
        });
        let item = item.await.map_err(std::io::Error::other);
        let item = item.map_err(OpenError::from)??;
        let losses = thing.losses.into_iter().map(|loss| Loss {
            what: Why::Outlook(loss.what),
            name: loss.name,
        });
        Ok(GivenItem::new(item, losses.collect()))
    }

    async fn write(
        &mut self,
        id: MessageId,
        out: &File,
    ) -> Result<my_mail_pst_helper::Message, ReadError> {
        let out = out.try_clone().map_err(ReadError::Output)?;
        let out = blocking(move || {
            let mut out = out;
            out.set_len(0)?;
            out.seek(SeekFrom::Start(0))?;
            Ok::<_, std::io::Error>(out)
        });
        let mut out = tokio::fs::File::from_std(out.await.map_err(ReadError::Output)?);
        let message = self.pst.write_message(id, &mut out).await?;
        // A first try can have been longer.
        out.set_len(message.size).await.map_err(ReadError::Output)?;
        Ok(message)
    }
}

/// Runs what blocks where it may.
async fn blocking<T: Send + 'static, E: From<std::io::Error> + Send + 'static>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, E> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        // The runtime ends, or it panicked: what it held is gone.
        Err(error) => Err(std::io::Error::other(error).into()),
    }
}

/// What a folder of the file is here.
#[derive(Clone, Copy)]
enum Place {
    Folder(FolderId),
    /// A calendar or contacts, by its number.
    Shelf(u32, items::ItemKind),
}

impl Place {
    /// The folder of messages it is.
    const fn folder(self) -> Option<FolderId> {
        match self {
            Self::Folder(folder) => Some(folder),
            Self::Shelf(..) => None,
        }
    }
}

/// A folder that is gone through.
#[derive(Clone, Copy)]
struct Open {
    theirs: my_mail_pst::FolderId,
    own: Place,
    /// How many items are said to be in it, and how many came.
    items: u64,
    came: u64,
}

/// What a look gives next.
pub(crate) enum Next {
    Found(Found),
    End(Losses),
}

/// A first look at an Outlook file, going on step by step.
pub(crate) struct Look {
    /// Found, and not told yet.
    ready: VecDeque<Found>,
    /// The folders still to be gone through.
    folders: VecDeque<Open>,
    ledger: Ledger,
    is_started: bool,
    /// The number to go on after in the first of those.
    after: Option<MessageId>,
    done: u64,
    of: u64,
}

impl Look {
    pub(crate) fn new() -> Self {
        Self {
            ready: VecDeque::new(),
            folders: VecDeque::new(),
            ledger: Ledger::default(),
            is_started: false,
            after: None,
            done: 0,
            of: 0,
        }
    }

    pub(crate) async fn next(&mut self, source: &mut Outlook) -> Result<Next, OpenError> {
        loop {
            if let Some(found) = self.ready.pop_front() {
                return Ok(Next::Found(found));
            }
            if !self.is_started {
                let contents = source.pst.contents().await?;
                self.start(contents, source.pst.about().is_cut_off);
                self.is_started = true;
                continue;
            }
            let Some(mut folder) = self.folders.pop_front() else {
                source.check().await?;
                return Ok(Next::End(std::mem::take(&mut self.ledger).close()));
            };
            let is_whole = match source.pst.list(folder.theirs, self.after).await {
                Ok(list) => {
                    self.messages(&mut folder, &list.items, source.stamp.size());
                    self.after = list.next;
                    true
                }
                // What is left of this folder is lost, the others are not.
                Err(HelperError::Stopped(_) | HelperError::File(_)) => {
                    self.after = None;
                    false
                }
                Err(error) => return Err(error.into()),
            };
            if self.after.is_some() {
                self.folders.push_front(folder);
            } else {
                self.end(folder, is_whole);
            }
            self.ready.push_back(Found::Progress {
                done: self.done,
                of: self.of.max(self.done),
            });
        }
    }

    /// Compares what came out of a folder with what was said to be in it.
    fn end(&mut self, folder: Open, is_whole: bool) {
        let own = folder.own.folder();
        let missing = folder.items.saturating_sub(folder.came);
        if missing > 0 {
            self.ledger.left_out(What::Rest, Some(missing), own, None);
        } else if !is_whole {
            self.ledger.left_out(What::Rest, None, own, None);
        }
    }

    /// The folders of mail, and those others are in.
    fn start(&mut self, contents: Contents, is_cut_off: bool) {
        self.of = contents.mail();
        let mut tree = Tree::default();
        let mut shelves = 0;
        let mut nodes: HashMap<my_mail_pst::FolderId, Node> = HashMap::new();
        let is_damaged = is_cut_off || contents.is_damaged;
        for folder in contents.folders {
            let parent = folder.parent.and_then(|parent| nodes.get(&parent).copied());
            let role = match folder.role {
                Some(my_mail_pst::Role::Deleted) => Some(Role::Deleted),
                Some(my_mail_pst::Role::Junk) => Some(Role::Junk),
                Some(my_mail_pst::Role::Sent) => Some(Role::Sent),
                Some(my_mail_pst::Role::Outbox) => Some(Role::Outbox),
                Some(my_mail_pst::Role::Found) => Some(Role::Found),
                _ => None,
            };
            let kind = match folder.kind {
                FolderKind::Calendar => Some(items::ItemKind::Calendar),
                FolderKind::Contacts => Some(items::ItemKind::Contacts),
                _ => None,
            };
            if let Some(kind) = kind {
                self.shelf(shelves, kind, &folder);
                shelves += 1;
            }
            let name = if role == Some(Role::Found) {
                FOUND
            } else {
                &folder.name
            };
            let exact = folder.id.number().to_le_bytes();
            let parent = parent.unwrap_or(TOP);
            let role = role.or_else(|| tree.passed_on(parent));
            let node = tree.node(parent, &exact, name, role);
            nodes.insert(folder.id, node);
            if folder.kind == FolderKind::Mail {
                let ready = &mut self.ready;
                let id = tree.tell(node, &mut |folder| ready.push_back(Found::Folder(folder)));
                self.folders.push_back(Open {
                    theirs: folder.id,
                    own: Place::Folder(id),
                    items: folder.items,
                    came: 0,
                });
                self.ledger.saw(folder.items);
                if folder.is_damaged {
                    self.ledger.left_out(What::Damaged, None, Some(id), None);
                }
            }
        }
        for (what, count) in [
            (What::Tasks, contents.left_out.tasks),
            (What::Notes, contents.left_out.notes),
            (What::Journal, contents.left_out.journal),
            (What::Other, contents.left_out.other),
        ] {
            if count > 0 {
                self.ledger.saw(count);
                self.ledger.left_out(what, Some(count), None, None);
            }
        }
        if tree.too_many() > 0 {
            let count = Some(tree.too_many());
            self.ledger.left_out(What::Folders, count, None, None);
        }
        if is_damaged {
            self.ledger.left_out(What::Damaged, None, None, None);
        }
        if !contents.is_complete {
            self.ledger.left_out(What::Rest, None, None, None);
        }
    }

    /// A calendar or contacts, to be gone through like a folder of mail.
    fn shelf(&mut self, number: u32, kind: items::ItemKind, folder: &my_mail_pst::Folder) {
        self.ready.push_back(Found::Shelf(ShelfFound {
            number,
            name: FolderName::new(&folder.name),
            kind,
        }));
        self.folders.push_back(Open {
            theirs: folder.id,
            own: Place::Shelf(number, kind),
            items: folder.items,
            came: 0,
        });
        self.of = self.of.saturating_add(folder.items);
        self.ledger.saw(folder.items);
        if folder.is_damaged {
            self.ledger.left_out(What::Damaged, None, None, None);
        }
    }

    fn messages(&mut self, folder: &mut Open, items: &[my_mail_pst_helper::Item], file: u64) {
        let mut entries = Vec::new();
        let mut at = Vec::new();
        for item in items {
            let what = match (item.kind, folder.own) {
                (ItemKind::Calendar, Place::Shelf(_, items::ItemKind::Calendar))
                | (ItemKind::Contact, Place::Shelf(_, items::ItemKind::Contacts)) => {
                    at.push(item.id.number().into());
                    continue;
                }
                (ItemKind::Mail, Place::Folder(own)) => {
                    entries.push(Entry {
                        key: Key {
                            file: 0,
                            at: item.id.number().into(),
                        },
                        folder: own,
                        date: item.date,
                        // Only a claim, so not more than there is.
                        size: item.size.unwrap_or(0).min(file),
                    });
                    continue;
                }
                (ItemKind::Calendar, _) => What::Calendar,
                (ItemKind::Contact, _) => What::Contacts,
                (ItemKind::Task, _) => What::Tasks,
                (ItemKind::Note, _) => What::Notes,
                (ItemKind::Journal, _) => What::Journal,
                _ => What::Other,
            };
            self.ledger
                .left_out(what, Some(1), folder.own.folder(), None);
        }
        let count = items.len() as u64;
        self.done += count;
        // More can come than was said: then those were there too.
        let more = (folder.came + count).saturating_sub(folder.items.max(folder.came));
        self.ledger.saw(more);
        folder.came += count;
        self.ledger.gave((entries.len() + at.len()) as u64);
        if let Place::Shelf(shelf, _) = folder.own
            && !at.is_empty()
        {
            self.ready.push_back(Found::Items { shelf, at });
        }
        if !entries.is_empty() {
            self.ready.push_back(Found::Messages(entries));
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_pst::Folder;
    use my_mail_pst_helper::Item;

    use super::*;

    fn folder(id: u32, parent: Option<u32>, items: u64) -> Folder {
        Folder {
            id: my_mail_pst::FolderId::from_number(id),
            parent: parent.map(my_mail_pst::FolderId::from_number),
            name: "Rome".to_owned(),
            kind: FolderKind::Mail,
            role: None,
            items,
            is_damaged: false,
        }
    }

    fn contents(folders: Vec<Folder>) -> Contents {
        Contents {
            folders,
            left_out: my_mail_pst::LeftOut::default(),
            is_damaged: false,
            is_complete: true,
        }
    }

    fn items(count: u32) -> Vec<Item> {
        let item = |id| Item {
            id: MessageId::from_number(id),
            date: None,
            size: None,
            kind: ItemKind::Mail,
        };
        (0..count).map(item).collect()
    }

    /// What is told of these folders, of which each gives so many messages.
    fn told(
        contents: Contents,
        is_cut_off: bool,
        came: &[(u32, bool)],
    ) -> Vec<(What, Option<u64>)> {
        let mut look = Look::new();
        look.start(contents, is_cut_off);
        for (count, is_whole) in came {
            let mut folder = look.folders.pop_front().unwrap();
            look.messages(&mut folder, &items(*count), 0);
            look.end(folder, *is_whole);
        }
        assert!(look.ledger.is_even());
        let losses = look.ledger.close();
        assert_eq!(
            losses.account.seen,
            losses.account.given + losses.account.left_out
        );
        let left_out = losses.left_out.iter();
        left_out.map(|own| (own.what, own.count)).collect()
    }

    #[test]
    fn what_was_said_to_be_there_and_did_not_come_is_told() {
        let one = |items| contents(vec![folder(1, None, items)]);
        assert_eq!(told(one(5), false, &[(5, true)]), []);
        assert_eq!(
            told(one(100), false, &[(2, true)]),
            [(What::Rest, Some(98))]
        );
        assert_eq!(
            told(one(100), false, &[(2, false)]),
            [(What::Rest, Some(98))]
        );
        // It ended early, and nobody knows what came after it.
        assert_eq!(told(one(5), false, &[(5, false)]), [(What::Rest, None)]);
        // More than was said.
        assert_eq!(told(one(5), false, &[(9, true)]), []);
    }

    #[test]
    fn damage_and_what_was_not_gone_through_are_told() {
        let damaged = |is_damaged, is_complete| Contents {
            is_damaged,
            is_complete,
            ..contents(vec![folder(1, None, 0)])
        };
        assert_eq!(
            told(damaged(true, true), false, &[]),
            [(What::Damaged, None)]
        );
        assert_eq!(
            told(damaged(false, true), true, &[]),
            [(What::Damaged, None)]
        );
        assert_eq!(
            told(damaged(false, false), false, &[]),
            [(What::Rest, None)]
        );
        let mut one = contents(vec![folder(1, None, 0)]);
        one.folders[0].is_damaged = true;
        assert_eq!(told(one, false, &[]), [(What::Damaged, None)]);
    }

    #[test]
    fn folders_too_deep_are_counted_and_deleted_ones_stay_deleted() {
        let mut deep = (0..70)
            .map(|id| folder(id + 1, (id > 0).then_some(id), 0))
            .collect::<Vec<_>>();
        deep[0].role = Some(my_mail_pst::Role::Deleted);
        let mut look = Look::new();
        look.start(contents(deep), false);
        for found in &look.ready {
            assert!(matches!(found, Found::Folder(folder) if folder.role == Some(Role::Deleted)));
        }
        let left_out = look.ledger.close().left_out;
        assert_eq!(
            (left_out[0].what, left_out[0].count),
            (What::Folders, Some(6))
        );
    }
}
