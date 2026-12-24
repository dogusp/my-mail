//! The folders: which there are, what they are for, what they are called, and their tokens.
//!
//! A server has no news of its folders, only the whole list, so every round is one. What did not change is not told again.
//!
//! **Roles.** The server's word first (`SPECIAL-USE`), then well-known names in several languages at the top level. Every
//! role has one folder at most. What the user confirmed stands over both, in the store.
//!
//! **The inbox as the root.** Some servers put every folder inside the inbox (`INBOX.Sent`). When all are there, they are shown
//! beside it, as the user's other programs do.

use std::collections::{HashMap, HashSet};

use my_mail_imap::{Connection, Feature, FolderStatus, ImapError, MailboxName, Role, ServerFolder};
use my_mail_model::{
    DeltaCursor, DeltaLink, Folder, FolderName, FolderRole, RemoteFolder, ServerId,
};
use my_mail_store::FolderChange;

use super::{ImapMailbox, NAME, ids};
use crate::error::ProviderError;
use crate::sync::{FolderChanges, Roles};

/// The cursor of the list, which says only that there was a round.
const CURSOR: &str = "list";
/// How many folders are asked for their counts in one round, where the server does not give them with the list.
const COUNTED_AT_ONCE: usize = 10;

/// Names folders have on servers that do not say what they are for, in small letters. The first folder in the order here gets the
/// role, so what is commonest comes first.
const NAMES: [(FolderRole, &[&str]); 5] = [
    (
        FolderRole::SentItems,
        &[
            "sent",
            "sent items",
            "sent messages",
            "sent mail",
            "gesendet",
            "gesendete elemente",
            "gesendete objekte",
            "envoyés",
            "éléments envoyés",
            "messages envoyés",
            "enviados",
            "elementos enviados",
            "itens enviados",
            "inviata",
            "posta inviata",
            "verzonden",
            "verzonden items",
            "wysłane",
            "отправленные",
            "gönderilmiş öğeler",
            "gönderilenler",
            "skickat",
            "sendt",
            "lähetetyt",
            "odeslané",
            "elküldött",
            "送信済み",
            "已发送",
        ],
    ),
    (
        FolderRole::Drafts,
        &[
            "drafts",
            "draft",
            "entwürfe",
            "brouillons",
            "borradores",
            "rascunhos",
            "bozze",
            "concepten",
            "szkice",
            "kopie robocze",
            "черновики",
            "taslaklar",
            "utkast",
            "kladder",
            "luonnokset",
            "koncepty",
            "piszkozatok",
            "下書き",
            "草稿",
        ],
    ),
    (
        FolderRole::DeletedItems,
        &[
            "trash",
            "deleted items",
            "deleted messages",
            "deleted",
            "bin",
            "papierkorb",
            "gelöscht",
            "gelöschte elemente",
            "corbeille",
            "éléments supprimés",
            "papelera",
            "elementos eliminados",
            "lixeira",
            "itens excluídos",
            "cestino",
            "prullenbak",
            "verwijderde items",
            "kosz",
            "корзина",
            "удаленные",
            "çöp kutusu",
            "silinmiş öğeler",
            "papperskorgen",
            "papirkurv",
            "roskakori",
            "koš",
            "ゴミ箱",
            "已删除",
        ],
    ),
    (
        FolderRole::JunkEmail,
        &[
            "junk",
            "spam",
            "junk e-mail",
            "junk email",
            "bulk mail",
            "bulk",
            "spamverdacht",
            "junk-e-mail",
            "courrier indésirable",
            "indésirables",
            "correo no deseado",
            "lixo eletrônico",
            "posta indesiderata",
            "ongewenste e-mail",
            "wiadomości-śmieci",
            "спам",
            "gereksiz e-posta",
            "skräppost",
            "søppelpost",
            "roskaposti",
            "迷惑メール",
            "垃圾邮件",
        ],
    ),
    (
        FolderRole::Archive,
        &[
            "archive",
            "archives",
            "archiv",
            "archivo",
            "arquivo",
            "archivio",
            "archief",
            "archiwum",
            "архив",
            "arşiv",
            "arkiv",
            "arkisto",
        ],
    ),
];

/// The list as the server gave it.
#[derive(Debug)]
pub struct ListedFolders {
    folders: Vec<ServerFolder>,
    /// Nothing was known before: everything is told.
    is_first: bool,
    /// Whether the folder with all mail is where mail goes that is put away: at Gmail.
    archives_in_all: bool,
}

/// What was told of the folders last.
#[derive(Debug, Default)]
pub(super) struct Listed {
    told: HashMap<ServerId, (RemoteFolder, String)>,
    /// The folder counted last, where they are counted one by one.
    counted: Option<MailboxName>,
}

impl ImapMailbox {
    /// Reads the list of folders with their counts.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn folder_round(
        &self,
        since: Option<&DeltaLink>,
    ) -> Result<(DeltaCursor, ListedFolders), ProviderError> {
        let link: DeltaLink = CURSOR
            .parse()
            .map_err(|_| ProviderError::UnusableCursor(NAME))?;
        let mut connection = self.connection().await?;
        let mut folders = connection.folders().await?;
        self.count(&mut connection, &mut folders, since.is_none())
            .await?;
        let archives_in_all = connection.can(Feature::Gmail);
        Ok((
            DeltaCursor::Done(link),
            ListedFolders {
                folders,
                is_first: since.is_none(),
                archives_in_all,
            },
        ))
    }

    /// Asks for the counts that did not come with the list: of every folder the first time, later of the inbox and of some of
    /// the others in turn. The rest keep what they had.
    async fn count(
        &self,
        connection: &mut Connection,
        folders: &mut [ServerFolder],
        everything: bool,
    ) -> Result<(), ProviderError> {
        let missing: Vec<usize> = (0..folders.len())
            .filter(|&at| folders[at].selectable && folders[at].status.is_none())
            .collect();
        let last = self.known().listed.counted.clone();
        let (inbox, others): (Vec<usize>, Vec<usize>) = missing
            .into_iter()
            .partition(|&at| folders[at].name.is_inbox());
        let others = if everything {
            others
        } else {
            // Those behind the one that was counted last, then from the beginning. They are in order of their names.
            let begin = last.map_or(0, |last| {
                others.partition_point(|&at| folders[at].name <= last)
            });
            let turned = others[begin..].iter().chain(&others[..begin]);
            turned.copied().take(COUNTED_AT_ONCE).collect()
        };
        for at in inbox.into_iter().chain(others) {
            let name = folders[at].name.clone();
            match connection.folder_status(&name).await {
                Ok(status) => folders[at].status = Some(status),
                // Listed, and gone or closed to this user: the list goes on without its counts.
                Err(
                    ImapError::NotFound(_)
                    | ImapError::NoContent
                    | ImapError::AccessDenied(_)
                    | ImapError::Refused(_)
                    | ImapError::Unavailable(_),
                ) => {}
                Err(error) => return Err(error.into()),
            }
            if !name.is_inbox() {
                self.known().listed.counted = Some(name);
            }
        }
        Ok(())
    }

    /// What a round changes in the folders that are `stored`.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::ServiceUnavailable`](crate::ErrorKind::ServiceUnavailable) while nobody told where the stored folders are:
    /// every one of them would look like a new one. The same when the server lists nothing at all, or the system has no random
    /// numbers.
    pub fn folder_changes(
        &self,
        round: &ListedFolders,
        stored: &[Folder],
        roles: &mut Roles,
    ) -> Result<FolderChanges, ProviderError> {
        let stored: HashMap<&ServerId, &Folder> = stored
            .iter()
            .filter(|folder| !folder.server_id.is_provisional())
            .map(|folder| (&folder.server_id, folder))
            .collect();
        if !stored.is_empty() && stored.keys().all(|token| self.paths.path(token).is_none()) {
            return Err(ImapError::NotReady.into());
        }
        // Every mailbox has an inbox. A list without one is not the whole of it, and would remove all that is kept.
        if !round.folders.iter().any(|folder| folder.name.is_inbox()) {
            return Err(ImapError::Incomplete.into());
        }
        let folders = self.described(round, &stored)?;
        let mut known = self.known();
        let mut changes = Vec::new();
        roles.ids.clear();
        for (folder, path) in &folders {
            if folder.role != FolderRole::Regular {
                roles.ids.insert(folder.server_id.clone(), folder.role);
            }
            let is_told = match known.listed.told.get(&folder.server_id) {
                Some((told, at)) => told == folder && at == path,
                None => stored
                    .get(&folder.server_id)
                    .is_some_and(|stored| is_same(folder, stored)),
            };
            let is_there = stored.contains_key(&folder.server_id)
                && self.paths.path(&folder.server_id).as_ref() == Some(path);
            if round.is_first || !is_told || !is_there {
                changes.push(FolderChange::UpsertAt(folder.clone(), path.clone()));
            }
        }
        roles.asked = true;
        let there: HashSet<&ServerId> = folders
            .iter()
            .map(|(folder, _)| &folder.server_id)
            .collect();
        for token in stored.keys().filter(|token| !there.contains(*token)) {
            changes.push(FolderChange::Remove((*token).clone()));
            known.folders.remove(*token);
        }
        known.listed.told = folders
            .into_iter()
            .map(|(folder, path)| (folder.server_id.clone(), (folder, path)))
            .collect();
        Ok(FolderChanges {
            changes,
            left_out: false,
        })
    }

    /// The token of a folder that is known.
    pub(super) fn token_of(&self, name: &MailboxName) -> Option<ServerId> {
        let known = self.known();
        let mut told = known.listed.told.iter();
        told.find(|(_, (_, path))| ids::read_path(path).is_some_and(|place| place.name == *name))
            .map(|(token, _)| token.clone())
    }

    /// One folder of a list, as my-mail keeps it, with its path.
    pub(super) fn described_one(
        &self,
        folders: Vec<ServerFolder>,
        archives_in_all: bool,
        name: &MailboxName,
    ) -> Result<Option<(RemoteFolder, String)>, ProviderError> {
        let round = ListedFolders {
            folders,
            is_first: false,
            archives_in_all,
        };
        let all = self.described(&round, &HashMap::new())?;
        Ok(all
            .into_iter()
            .find(|(_, path)| ids::read_path(path).is_some_and(|place| place.name == *name)))
    }

    /// The folders as my-mail keeps them, with their paths.
    fn described(
        &self,
        round: &ListedFolders,
        stored: &HashMap<&ServerId, &Folder>,
    ) -> Result<Vec<(RemoteFolder, String)>, ProviderError> {
        let mut tokens: HashMap<&MailboxName, ServerId> = HashMap::new();
        let mut used: HashSet<ServerId> = HashSet::new();
        let mut kept: Vec<(&ServerFolder, String)> = Vec::new();
        for folder in &round.folders {
            let Some(path) = ids::path_of(folder) else {
                tracing::warn!("a folder's name is too long to be kept; it is left out");
                continue;
            };
            let token = self
                .token(folder, &path, &used)
                .ok_or(ImapError::NotReady)?;
            used.insert(token.clone());
            tokens.insert(&folder.name, token);
            kept.push((folder, path));
        }
        let below_inbox = is_inbox_the_root(&round.folders);
        let roles = roles_of(&round.folders, round.archives_in_all, below_inbox);
        let mut described = Vec::with_capacity(kept.len());
        for (folder, path) in kept {
            let Some(token) = tokens.get(&folder.name) else {
                continue;
            };
            let (parent, name) = above(folder, &tokens, below_inbox);
            let counts = counts(folder, stored.get(token).copied());
            let role = roles.get(&folder.name).copied();
            described.push((
                RemoteFolder {
                    server_id: token.clone(),
                    parent,
                    name: FolderName::new(&name),
                    role: role.unwrap_or(FolderRole::Regular),
                    unread: counts.0,
                    total: counts.1,
                    // Mail that lies in other folders already, shown a second time.
                    hidden: role.is_none() && is_view(folder),
                },
                path,
            ));
        }
        Ok(described)
    }

    /// The folder's token: the one its path has, unless the server says that this is another folder by now; or the one its lasting id
    /// makes; or a new one.
    fn token(
        &self,
        folder: &ServerFolder,
        path: &str,
        used: &HashSet<ServerId>,
    ) -> Option<ServerId> {
        let lasting = folder
            .status
            .as_ref()
            .and_then(|status| status.mailbox_id.as_ref())
            .and_then(ids::lasting_token)
            .filter(|token| !used.contains(token));
        // The same folder may have held no messages before, or hold none now.
        let other = ids::write_path(&folder.name, folder.delimiter, !folder.selectable);
        let known = self
            .paths
            .token(path)
            .or_else(|| self.paths.token(&other?))
            .filter(|token| !used.contains(token));
        match (known, lasting) {
            (Some(known), Some(lasting)) if ids::is_lasting(&known) => Some(lasting),
            (Some(known), _) => Some(known),
            (None, Some(lasting)) => Some(lasting),
            (None, None) => ids::new_token(),
        }
    }
}

/// Whether the stored folder is what a round would write.
fn is_same(folder: &RemoteFolder, stored: &Folder) -> bool {
    folder.parent == stored.parent
        && folder.name == stored.name
        && folder.role == stored.role
        && (folder.unread, folder.total) == (stored.unread, stored.total)
        && folder.hidden == stored.hidden
}

/// How many are unread, and how many there are. A folder nobody counted this time keeps its numbers.
fn counts(folder: &ServerFolder, stored: Option<&Folder>) -> (u32, u32) {
    let before = stored.map_or((0, 0), |stored| (stored.unread, stored.total));
    match &folder.status {
        _ if !folder.selectable => (0, 0),
        Some(FolderStatus {
            unseen, messages, ..
        }) => (unseen.unwrap_or(before.0), messages.unwrap_or(before.1)),
        None => before,
    }
}

/// Whether every other folder lies inside the inbox.
fn is_inbox_the_root(folders: &[ServerFolder]) -> bool {
    let mut others = folders.iter().filter(|folder| !folder.name.is_inbox());
    others.clone().next().is_some()
        && others.all(|folder| {
            let mut at = folder.name.clone();
            while let (Some(parent), _) = at.split_leaf(folder.delimiter) {
                at = parent;
            }
            at.is_inbox()
        })
}

/// The folder it is in, and its own name. A level the server does not list stays in the name.
fn above(
    folder: &ServerFolder,
    tokens: &HashMap<&MailboxName, ServerId>,
    below_inbox: bool,
) -> (Option<ServerId>, String) {
    if folder.name.is_inbox() {
        return (None, "Inbox".to_owned());
    }
    let (mut parent, mut name) = folder.name.split_leaf(folder.delimiter);
    while let Some(level) = parent {
        if below_inbox && level.is_inbox() {
            return (None, name);
        }
        if let Some(token) = tokens.get(&level) {
            return (Some(token.clone()), name);
        }
        let (next, leaf) = level.split_leaf(folder.delimiter);
        name = match folder.delimiter {
            Some(delimiter) => format!("{leaf}{delimiter}{name}"),
            None => name,
        };
        parent = next;
    }
    (None, name)
}

/// What separates the levels of the names, of which a mailbox has one.
pub(super) fn delimiter(folders: &[ServerFolder]) -> Option<char> {
    folders.iter().find_map(|folder| folder.delimiter)
}

/// Whether a folder is another, or lies in it at any depth.
pub(super) fn is_in(folder: &MailboxName, other: &MailboxName, delimiter: Option<char>) -> bool {
    let mut at = Some(folder.clone());
    while let Some(name) = at {
        if name == *other {
            return true;
        }
        at = name.split_leaf(delimiter).0;
    }
    false
}

/// The folder with sent mail.
pub(super) fn sent_folder(folders: &[ServerFolder]) -> Option<MailboxName> {
    roles_of(folders, false, is_inbox_the_root(folders))
        .into_iter()
        .find_map(|(name, role)| (role == FolderRole::SentItems).then_some(name))
}

/// Whether it shows mail that lies in other folders.
pub(super) const fn is_view(folder: &ServerFolder) -> bool {
    matches!(
        folder.role,
        Some(Role::All | Role::Flagged | Role::Important)
    )
}

/// Which folder has which role.
fn roles_of(
    folders: &[ServerFolder],
    archives_in_all: bool,
    below_inbox: bool,
) -> HashMap<MailboxName, FolderRole> {
    let mut roles: HashMap<MailboxName, FolderRole> = HashMap::new();
    let mut taken: HashSet<FolderRole> = HashSet::new();
    let mut give = |folder: &ServerFolder, role: FolderRole| {
        if folder.selectable && !roles.contains_key(&folder.name) && taken.insert(role) {
            roles.insert(folder.name.clone(), role);
        }
    };
    for folder in folders {
        let role = match folder.role {
            Some(Role::Inbox) => FolderRole::Inbox,
            Some(Role::Drafts) => FolderRole::Drafts,
            Some(Role::Sent) => FolderRole::SentItems,
            Some(Role::Trash) => FolderRole::DeletedItems,
            Some(Role::Junk) => FolderRole::JunkEmail,
            Some(Role::Archive) => FolderRole::Archive,
            Some(Role::All) if archives_in_all => FolderRole::Archive,
            _ => continue,
        };
        give(folder, role);
    }
    for (role, names) in NAMES {
        for name in names {
            let found = folders.iter().find(|folder| {
                let (parent, leaf) = folder.name.split_leaf(folder.delimiter);
                let is_at_top = parent.is_none_or(|parent| below_inbox && parent.is_inbox());
                folder.role.is_none() && is_at_top && leaf.to_lowercase() == *name
            });
            if let Some(folder) = found {
                give(folder, role);
            }
        }
    }
    roles
}
