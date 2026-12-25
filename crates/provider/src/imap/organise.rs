//! What the user did to folders and categories.
//!
//! **A folder is its name here**, so a rename changes the names of all folders inside it, and a request whose answer was lost is
//! recognised by its result: the folder is where it was, or where it was to go, or nowhere. Its token, and so the ids of its
//! messages, stay the same.
//!
//! **Categories are keywords on messages.** There is no list of them at the server, and no colours: the list is my-mail's own,
//! and every change of it is done as soon as it is asked for. At Gmail they are its labels ([`super::labelled`]), and its folders are its own.

use my_mail_imap::{Connection, Feature, ImapError, MailboxName, ServerFolder};
use my_mail_model::{CategoryColour, FailureReason, FolderName, ServerId};
use my_mail_store::{
    CategoryResult, CategoryTask, CategoryWork, FolderResult, FolderTask, FolderWork, NewParent,
    RemoteCategory, SenderResult, SenderWork,
};

use super::act::{Verdict, verdict};
use super::{ImapMailbox, folders, ids};
use crate::changes::{CategorySent, FolderSent};
use crate::error::ProviderError;

/// How many names are tried for a folder that goes where its name is taken.
const NAMES_TRIED: u32 = 100;

const fn result(result: FolderResult) -> FolderSent {
    FolderSent::Result(result)
}

fn trouble(error: ImapError) -> Result<FolderSent, ProviderError> {
    Ok(result(match verdict(error) {
        Verdict::Refused(reason, details) => FolderResult::Refused(reason, details),
        Verdict::Failing | Verdict::Look => FolderResult::Failing,
        Verdict::Trouble(error) => return Err(error.into()),
    }))
}

fn named<'a>(folders: &'a [ServerFolder], name: &MailboxName) -> Option<&'a ServerFolder> {
    folders.iter().find(|folder| folder.name == *name)
}

/// The name a folder has after `from`, which it lies in, became `to`.
fn renamed(
    name: &MailboxName,
    from: &MailboxName,
    to: &MailboxName,
    delimiter: Option<char>,
) -> Option<MailboxName> {
    if name == from {
        return Some(to.clone());
    }
    let (parent, leaf) = name.split_leaf(delimiter);
    renamed(&parent?, from, to, delimiter)?
        .child(delimiter?, &leaf)
        .ok()
}

impl ImapMailbox {
    /// Sends one change of a folder.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] that is no refusal of this change.
    pub async fn change_folder(&self, work: &FolderWork) -> Result<FolderSent, ProviderError> {
        if self.is_labelled() {
            return self.change_place(work).await;
        }
        self.change_any_folder(work).await
    }

    /// The same for a folder as the server has it, which at Gmail is a label: an import makes those.
    pub(super) async fn change_any_folder(
        &self,
        work: &FolderWork,
    ) -> Result<FolderSent, ProviderError> {
        let mut connection = self.connection().await?;
        let folders = connection.folders().await?;
        match &work.task {
            FolderTask::Create { parent, name } => {
                self.make(&mut connection, &folders, parent.as_ref(), name)
                    .await
            }
            FolderTask::Change {
                server_id,
                name,
                parent,
                to_deleted_items,
            } => {
                let change = Change {
                    token: server_id,
                    name: name.as_ref(),
                    parent: parent.as_ref(),
                    finds_a_name: *to_deleted_items,
                    unsure: work.unsure,
                };
                self.rename(&mut connection, folders, change).await
            }
            FolderTask::DeleteForever { server_id, bin } => {
                self.delete_folder(&mut connection, folders, server_id, bin.as_ref())
                    .await
            }
        }
    }

    async fn make(
        &self,
        connection: &mut Connection,
        folders: &[ServerFolder],
        parent: Option<&ServerId>,
        name: &FolderName,
    ) -> Result<FolderSent, ProviderError> {
        let parent = match parent {
            Some(token) => match named(folders, &self.place(token)?.name) {
                Some(parent) => Some(parent),
                None => {
                    return Ok(result(FolderResult::Refused(
                        FailureReason::FolderGone,
                        None,
                    )));
                }
            },
            None => None,
        };
        // At the top nobody has said yet what the separator is.
        let splits = folders::delimiter(folders).is_some_and(|mark| name.as_str().contains(mark));
        if splits {
            return Ok(result(FolderResult::Refused(FailureReason::Refused, None)));
        }
        let new = match parent {
            Some(_) => connection.new_folder_name(parent, name.as_str()).await,
            None => folders::name_at_top(connection, folders, name.as_str()).await,
        };
        let new = match new {
            Ok(new) => new,
            Err(error) => return trouble(error),
        };
        if named(folders, &new).is_some() {
            return Ok(FolderSent::Taken(None));
        }
        match connection.create_folder(&new, None).await {
            Ok(()) => {}
            Err(ImapError::AlreadyExists(reply)) => {
                return Ok(FolderSent::Taken(Some(reply.to_string())));
            }
            Err(error) => return trouble(error),
        }
        // Whatever goes wrong from here on, the folder is there: the next attempt finds its name taken.
        let folders = connection.folders().await?;
        match self.now(connection, folders, &new).await? {
            Some((folder, path)) => {
                let at = vec![(folder.server_id.clone(), path)];
                Ok(FolderSent::At(FolderResult::Made(folder), at))
            }
            None => Ok(result(FolderResult::Failing)),
        }
    }

    /// A folder of the list as my-mail keeps it, with its counts and its path.
    async fn now(
        &self,
        connection: &mut Connection,
        mut folders: Vec<ServerFolder>,
        name: &MailboxName,
    ) -> Result<Option<(my_mail_model::RemoteFolder, String)>, ProviderError> {
        let Some(folder) = folders.iter_mut().find(|folder| folder.name == *name) else {
            return Ok(None);
        };
        let is_open = connection
            .open_folder()
            .is_some_and(|open| open.name == *name);
        if folder.selectable && folder.status.is_none() && !is_open {
            folder.status = match connection.folder_status(name).await {
                Ok(status) => Some(status),
                Err(error) => match verdict(error) {
                    // The next round counts it.
                    Verdict::Trouble(ImapError::Unavailable(_)) => None,
                    Verdict::Trouble(error) => return Err(error.into()),
                    _ => None,
                },
            };
        }
        let below_inbox = folders::is_inbox_the_top(connection, &folders).await?;
        self.described_one(folders, (connection.can(Feature::Gmail), below_inbox), name)
    }

    async fn rename(
        &self,
        connection: &mut Connection,
        folders: Vec<ServerFolder>,
        change: Change<'_>,
    ) -> Result<FolderSent, ProviderError> {
        let old = self.place(change.token)?.name;
        let delimiter = folders::delimiter(&folders);
        let (was_in, leaf) = old.split_leaf(delimiter);
        let leaf = change.name.map_or(leaf.as_str(), FolderName::as_str);
        let parent = match change.parent {
            Some(NewParent::Folder(token)) => Some(self.place(token)?.name),
            Some(NewParent::Top) => None,
            None => was_in,
        };
        let new = |leaf: &str| match (&parent, delimiter) {
            (Some(parent), Some(delimiter)) => parent.child(delimiter, leaf).ok(),
            (Some(_), None) => None,
            // At the top the separator would put it into another folder.
            (None, Some(delimiter)) if leaf.contains(delimiter) => None,
            (None, _) => MailboxName::new(leaf).ok(),
        };
        let to = if change.parent == Some(&NewParent::Top) {
            match folders::name_at_top(connection, &folders, leaf).await {
                Ok(name) => Some(name),
                Err(ImapError::InvalidInput(_)) => None,
                Err(error) => return trouble(error),
            }
        } else {
            new(leaf)
        };
        let Some(mut to) = to else {
            return Ok(result(FolderResult::Refused(FailureReason::Refused, None)));
        };
        if named(&folders, &old).is_none() {
            // The last request arrived and its answer did not, or somebody else renamed it so.
            return if change.unsure && named(&folders, &to).is_some() {
                self.at(connection, folders, change.token, &old, &to).await
            } else {
                Ok(result(FolderResult::Gone))
            };
        }
        if to == old || change.unsure {
            // What is left to do, the store finds out.
            return self.at(connection, folders, change.token, &old, &old).await;
        }
        if let Some(parent) = &parent
            && let Some(NewParent::Folder(gone)) = change.parent
            && named(&folders, parent).is_none()
        {
            tracing::debug!(folder = %gone, "the folder another was to go to is gone");
            return Ok(result(FolderResult::Refused(
                FailureReason::FolderGone,
                None,
            )));
        }
        if change.finds_a_name {
            let free = (2..NAMES_TRIED)
                .filter_map(|number| new(&format!("{leaf} {number}")))
                .find(|name| named(&folders, name).is_none());
            if named(&folders, &to).is_some()
                && let Some(free) = free
            {
                to = free;
            }
        }
        if named(&folders, &to).is_some() {
            return Ok(result(FolderResult::Refused(
                FailureReason::NameTaken,
                None,
            )));
        }
        if let Err(error) = connection.rename_folder(&old, &to).await {
            return trouble(error);
        }
        let folders = connection.folders().await?;
        self.at(connection, folders, change.token, &old, &to).await
    }

    /// Reports a folder that was at `old` and is at `to`, with the paths of those inside it.
    async fn at(
        &self,
        connection: &mut Connection,
        folders: Vec<ServerFolder>,
        token: &ServerId,
        old: &MailboxName,
        to: &MailboxName,
    ) -> Result<FolderSent, ProviderError> {
        let delimiter = folders::delimiter(&folders);
        let mut inside = Vec::new();
        for folder in &folders {
            if folder.name == *to || !folders::is_in(&folder.name, to, delimiter) {
                continue;
            }
            let known = renamed(&folder.name, to, old, delimiter)
                .and_then(|name| ids::write_path(&name, folder.delimiter, folder.selectable))
                .and_then(|path| self.paths.token(&path));
            if let Some((token, path)) = known.zip(ids::path_of(folder)) {
                inside.push((token, path));
            }
        }
        let Some((mut folder, path)) = self.now(connection, folders, to).await? else {
            // Its new name is too long to be kept, or it went a moment ago.
            return Ok(result(FolderResult::Failing));
        };
        folder.server_id = token.clone();
        inside.insert(0, (token.clone(), path));
        Ok(FolderSent::At(FolderResult::Now(folder), inside))
    }

    /// Deletes a folder for good, if it is empty and still in `bin`.
    async fn delete_folder(
        &self,
        connection: &mut Connection,
        folders: Vec<ServerFolder>,
        token: &ServerId,
        bin: Option<&ServerId>,
    ) -> Result<FolderSent, ProviderError> {
        let name = self.place(token)?.name;
        let Some(folder) = named(&folders, &name) else {
            return Ok(result(FolderResult::Gone));
        };
        let delimiter = folder.delimiter;
        let is_in_bin = bin.and_then(|bin| self.place(bin).ok()).is_some_and(|bin| {
            bin.name != name
                && named(&folders, &bin.name).is_some()
                && folders::is_in(&name, &bin.name, delimiter)
        });
        if !is_in_bin {
            let now = self.now(connection, folders, &name).await?;
            return Ok(result(now.map_or(FolderResult::Failing, |(mut now, _)| {
                now.server_id = token.clone();
                FolderResult::MovedElsewhere(now)
            })));
        }
        let not_empty = || {
            let reason = FailureReason::NotEmpty;
            Ok(result(FolderResult::Refused(reason, None)))
        };
        if folders
            .iter()
            .any(|one| one.name != name && folders::is_in(&one.name, &name, delimiter))
        {
            return not_empty();
        }
        if folder.selectable {
            // Opened, and not counted from outside: right before it goes, and from the messages themselves.
            match connection.open(&name).await {
                Ok(open) if open.exists > 0 => return not_empty(),
                Ok(_) => {}
                Err(error) => return trouble(error),
            }
        }
        let mut deleted = connection.delete_folder(&name).await;
        if deleted.is_ok() {
            // `OK` proves nothing: it is gone when it is not in the list any more.
            match connection.folders().await {
                Ok(now) if now.iter().any(|one| one.name == name && one.selectable) => {
                    return Ok(result(FolderResult::Failing));
                }
                Ok(_) => {}
                Err(error) => deleted = Err(error),
            }
        }
        match deleted {
            Ok(()) | Err(ImapError::NotFound(_)) => {
                self.known().folders.remove(token);
                Ok(result(FolderResult::Gone))
            }
            Err(error) => trouble(error),
        }
    }

    /// Does one change of the list of categories, which is my-mail's own, but for the labels of a Gmail account.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] that is no refusal of this change, and only about labels.
    pub async fn change_category(
        &self,
        work: &CategoryWork,
    ) -> Result<CategorySent, ProviderError> {
        if self.is_labelled() {
            return self.change_label(work).await;
        }
        let now = |colour| {
            let id = category_id(work)?;
            Some(CategoryResult::Now(RemoteCategory {
                server_id: id,
                name: work.name.clone(),
                colour,
            }))
        };
        let refused = || CategoryResult::Refused(FailureReason::Refused, None);
        Ok(CategorySent::Result(match &work.task {
            CategoryTask::Delete(_) => CategoryResult::Gone,
            CategoryTask::Create(colour) | CategoryTask::Recolour(_, colour) => {
                now(*colour).unwrap_or_else(refused)
            }
            CategoryTask::ReadList => now(CategoryColour::NONE).unwrap_or_else(refused),
        }))
    }

    /// There is no Focused and Other at such a server.
    #[must_use]
    pub const fn change_sender(&self, work: &SenderWork) -> SenderResult {
        if work.look_first {
            SenderResult::Had(None)
        } else {
            SenderResult::Refused(FailureReason::Refused, None)
        }
    }
}

/// A category's id: the keyword it is on messages.
fn category_id(work: &CategoryWork) -> Option<ServerId> {
    my_mail_imap::Keyword::of_name(work.name.as_str())?
        .as_str()
        .to_ascii_lowercase()
        .parse()
        .ok()
}

/// See [`FolderTask::Change`].
#[derive(Clone, Copy)]
struct Change<'a> {
    token: &'a ServerId,
    name: Option<&'a FolderName>,
    parent: Option<&'a NewParent>,
    finds_a_name: bool,
    unsure: bool,
}
