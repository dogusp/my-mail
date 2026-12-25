//! Against the scripted server of `crates/imap`, with a holder that does with the news what the engine and the store do.

mod acting;
mod begun;
#[path = "../../../../imap/tests/common/mod.rs"]
mod common;
mod folders;
mod gmail_ids;
mod keeping;
mod labelled;
mod numbering;
mod organising;
mod outgoing;
mod pages;
mod putting;
pub(crate) mod reading;
#[path = "../../../../imap/tests/common/real.rs"]
mod real;
mod renumbered;
mod searching;
mod sent;
mod servers;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use my_mail_model::{
    AccountId, DeltaCursor, Folder, FolderId, FolderRole, Places, RemoteMessage, ServerId,
    Whereabouts,
};
use my_mail_store::FolderChange;

use super::*;
use crate::sync::{MessageNews, NewsPage, Roles};
use common::{Fake, PASSWORD, Passwords};

/// A new start of my-mail: nothing is in memory.
async fn mailbox(fake: &Fake) -> ImapMailbox {
    let passwords = Arc::new(Passwords::new(&[PASSWORD]));
    let client = fake.client_with(AnyCredentials::new(passwords)).await;
    ImapMailbox::new(client, Capabilities::IMAP)
}

/// What the store would have.
#[derive(Default, Clone)]
struct Holder {
    folders: Vec<Folder>,
    paths: HashMap<ServerId, String>,
    messages: BTreeMap<String, RemoteMessage>,
    /// Where they are, in a mailbox whose labels are followed.
    places: BTreeMap<String, Places>,
    cursor: Option<DeltaCursor>,
    /// While everything is read: what was named by now.
    pass: Option<Vec<String>>,
}

impl Holder {
    /// A round of the folder list; how many folders it told of.
    async fn folders(&mut self, mailbox: &ImapMailbox) -> Result<usize, ProviderError> {
        let link = (!self.folders.is_empty()).then(|| "list".parse().unwrap());
        let (_, round) = mailbox.folder_round(link.as_ref()).await?;
        let mut roles = Roles::stored(&self.folders);
        let changes = mailbox
            .folder_changes(&round, &self.folders, &mut roles)?
            .changes;
        let count = changes.len();
        for change in changes {
            match change {
                FolderChange::UpsertAt(folder, path) => {
                    self.folders
                        .retain(|known| known.server_id != folder.server_id);
                    self.paths.retain(|_, known| *known != path);
                    self.paths.insert(folder.server_id.clone(), path);
                    self.folders.push(Folder {
                        id: FolderId::from_raw(1).unwrap(),
                        account: AccountId::from_bytes([1; 16]).unwrap(),
                        server_id: folder.server_id,
                        parent: folder.parent,
                        name: folder.name,
                        role: folder.role,
                        unread: folder.unread,
                        total: folder.total,
                        hidden: folder.hidden,
                    });
                }
                FolderChange::Remove(id) | FolderChange::BecameLabel(id, _) => {
                    self.folders.retain(|known| known.server_id != id);
                    self.paths.remove(&id);
                }
                FolderChange::Upsert(_) => panic!("a folder without its path"),
            }
        }
        mailbox.paths().renew(self.paths.clone());
        Ok(count)
    }

    fn named(&self, name: &str) -> &Folder {
        self.folders
            .iter()
            .find(|folder| folder.name.as_str() == name)
            .unwrap_or_else(|| panic!("there is no {name}"))
    }

    fn token(&self, name: &str) -> ServerId {
        self.named(name).server_id.clone()
    }

    fn role(&self, name: &str) -> FolderRole {
        self.named(name).role
    }

    /// Reads a page and stores it. Whether there is more at once.
    async fn page(&mut self, mailbox: &ImapMailbox, folder: &ServerId) -> Result<bool, NewsError> {
        let cursor = self.cursor.as_ref();
        let page = if mailbox.is_labelled() {
            mailbox.mailbox_page(cursor).await?
        } else {
            mailbox.message_page(folder, cursor).await?
        };
        self.store(mailbox, page).await
    }

    async fn store(&mut self, mailbox: &ImapMailbox, page: NewsPage) -> Result<bool, NewsError> {
        if self.cursor.is_none() {
            self.pass = Some(Vec::new());
        }
        for news in page.news {
            let mut at = None;
            let (id, message) = match news {
                MessageNews::Whole(placed) => {
                    at = placed.place;
                    (placed.message.server_id.clone(), Some(placed.message))
                }
                MessageNews::Removed(id) => (id, None),
                MessageNews::Part { id, patch, place } => {
                    at = place;
                    let message = if let Some(known) = self.messages.get(id.as_str()) {
                        let mut known = known.clone();
                        patch.apply_to(&mut known);
                        Some(known)
                    } else {
                        let found = mailbox.message(&id).await?;
                        found.map(|placed| {
                            at = placed.place;
                            placed.message
                        })
                    };
                    (id, message)
                }
                other => panic!("only a mailbox says {other:?}"),
            };
            if let Some(places) = at.as_ref().and_then(Whereabouts::places) {
                self.places.insert(id.as_str().to_owned(), places);
            }
            match message {
                Some(message) => {
                    if let Some(pass) = &mut self.pass {
                        pass.push(id.as_str().to_owned());
                    }
                    self.messages.insert(id.as_str().to_owned(), message);
                }
                None => {
                    self.messages.remove(id.as_str());
                    self.places.remove(id.as_str());
                }
            }
        }
        let more = !page.cursor.is_done();
        self.cursor = Some(page.cursor);
        if !more && let Some(pass) = self.pass.take() {
            self.messages.retain(|id, _| pass.contains(id));
        }
        Ok(more)
    }

    /// Reads until there is nothing more; every cursor of the round has to be another one, as the engine demands.
    async fn round(
        &mut self,
        mailbox: &ImapMailbox,
        folder: &ServerId,
    ) -> Result<usize, NewsError> {
        let mut seen = Vec::new();
        while self.page(mailbox, folder).await? {
            let text = self.cursor.as_ref().unwrap().link().as_str().to_owned();
            assert!(text.len() <= 16 * 1024);
            assert!(!seen.contains(&text), "the round goes in a circle");
            seen.push(text);
        }
        Ok(seen.len() + 1)
    }

    /// What is held, by number: read, flagged, and the categories.
    fn state(&self) -> Vec<(u32, bool, bool, Vec<String>)> {
        let mut all: Vec<_> = self
            .messages
            .values()
            .map(|message| {
                let mut names: Vec<String> = message
                    .categories
                    .iter()
                    .map(|name| name.as_str().to_owned())
                    .collect();
                names.sort();
                (
                    MessageAt::read(&message.server_id).unwrap().uid.get(),
                    message.read,
                    message.flag == my_mail_model::FlagStatus::Flagged,
                    names,
                )
            })
            .collect();
        all.sort();
        all
    }
}

/// The same as the server has it. A message marked as deleted is not there.
fn truth(fake: &Fake) -> Vec<(u32, bool, bool, Vec<String>)> {
    fake.inbox(|inbox| {
        inbox
            .mails
            .iter()
            .filter(|mail| !mail.flags.contains("\\Deleted"))
            .map(|mail| {
                let names = mail
                    .flags
                    .iter()
                    .filter(|flag| !flag.starts_with(['\\', '$']))
                    .map(|word| word.replace('_', " "))
                    .collect();
                (
                    mail.uid,
                    mail.flags.contains("\\Seen"),
                    mail.flags.contains("\\Flagged"),
                    names,
                )
            })
            .collect()
    })
}

/// A mailbox whose folders are known, and the inbox's token.
async fn ready(fake: &Fake) -> (ImapMailbox, Holder, ServerId) {
    let mailbox = mailbox(fake).await;
    let mut holder = Holder::default();
    holder.folders(&mailbox).await.unwrap();
    let inbox = holder.token("Inbox");
    (mailbox, holder, inbox)
}
