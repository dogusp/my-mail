//! Folders: the list with roles and counts, making, renaming, removing.

use std::collections::BTreeMap;

use crate::capability::Feature;
use crate::connection::{Connection, Incoming, keep_nothing};
use crate::error::ImapError;
use crate::mutf7::{self, MailboxName};
use crate::response::{FolderStatus, Listed, Namespaces, Untagged};
use crate::scan::Until;

/// The most folders of one mailbox; more, and the list ends the connection.
const MAX_FOLDERS: usize = 100_000;

/// What a folder is for, as the server says (RFC 6154).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// Where new mail arrives. Every server has it.
    Inbox,
    /// Everything, wherever else it lies (Gmail).
    All,
    /// Mail put away.
    Archive,
    /// Mail being written.
    Drafts,
    /// Flagged mail, wherever it lies.
    Flagged,
    /// Mail the server finds important.
    Important,
    /// Junk.
    Junk,
    /// Mail that was sent.
    Sent,
    /// The bin.
    Trash,
}

impl Role {
    /// The attribute of the protocol, for the roles a folder can be made with.
    fn attribute(self) -> Option<&'static str> {
        match self {
            Self::Archive => Some("\\Archive"),
            Self::Drafts => Some("\\Drafts"),
            Self::Junk => Some("\\Junk"),
            Self::Sent => Some("\\Sent"),
            Self::Trash => Some("\\Trash"),
            Self::Inbox | Self::All | Self::Flagged | Self::Important => None,
        }
    }

    fn of(attribute: &str) -> Option<Self> {
        Some(match attribute {
            "\\all" => Self::All,
            "\\archive" => Self::Archive,
            "\\drafts" => Self::Drafts,
            "\\flagged" => Self::Flagged,
            "\\important" => Self::Important,
            "\\junk" => Self::Junk,
            "\\sent" => Self::Sent,
            "\\trash" => Self::Trash,
            _ => return None,
        })
    }
}

/// A folder on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerFolder {
    /// Its name, the whole path.
    pub name: MailboxName,
    /// What separates the levels of the name.
    pub delimiter: Option<char>,
    /// What it is for, when the server says so. Other servers need names or the user.
    pub role: Option<Role>,
    /// Whether it holds messages; some are only levels of the tree.
    pub selectable: bool,
    /// Whether folders can be made inside it.
    pub can_have_children: bool,
    /// Whether the user subscribed to it, when the server says so.
    pub subscribed: Option<bool>,
    /// Its counts, when they came with the list. Otherwise [`Connection::folder_status`] asks, folder
    /// by folder.
    pub status: Option<FolderStatus>,
}

impl ServerFolder {
    fn new(listed: Listed, extended: bool) -> Self {
        let has = |attribute: &str| listed.attributes.iter().any(|known| known == attribute);
        Self {
            role: if listed.name.is_inbox() {
                Some(Role::Inbox)
            } else {
                listed.attributes.iter().find_map(|name| Role::of(name))
            },
            selectable: !has("\\noselect") && !has("\\nonexistent"),
            can_have_children: listed.delimiter.is_some() && !has("\\noinferiors"),
            subscribed: extended.then(|| has("\\subscribed")),
            status: None,
            name: listed.name,
            delimiter: listed.delimiter,
        }
    }
}

impl Connection {
    /// The user's own folders, in order of their names; shared folders and other people's are left
    /// out. With their counts, if the server gives them in one go.
    ///
    /// # Errors
    ///
    /// The connection's own errors.
    pub async fn folders(&mut self) -> Result<Vec<ServerFolder>, ImapError> {
        let foreign = self.foreign_prefixes().await?;
        let extended = self.can(Feature::ListExtended) && !self.plain_list;
        let mut found = match self.list(extended).await {
            // Announced but not understood: the plain list says enough.
            Err(ImapError::Refused(_)) if extended => {
                self.plain_list = true;
                self.list(false).await?
            }
            other => other?,
        };
        let utf8 = self.utf8();
        found.retain(|name, _| {
            let wire = name.to_wire(utf8);
            name.is_inbox() || !foreign.iter().any(|prefix| wire.starts_with(prefix))
        });
        Ok(found.into_values().collect())
    }

    async fn list(
        &mut self,
        extended: bool,
    ) -> Result<BTreeMap<MailboxName, ServerFolder>, ImapError> {
        let mut command = self.command("LIST").word("\"\" \"*\"");
        let with_status = extended && self.can(Feature::ListStatus);
        if extended {
            let mut wanted = vec!["SUBSCRIBED".to_owned()];
            if self.can(Feature::SpecialUse) {
                wanted.push("SPECIAL-USE".to_owned());
            }
            if with_status {
                wanted.push(format!("STATUS {}", self.status_items()));
            }
            command = command.word(format!("RETURN ({})", wanted.join(" ")));
        }
        let mut found: BTreeMap<MailboxName, ServerFolder> = BTreeMap::new();
        self.ask(
            // A folder and its counts are two answers.
            command.expecting(2 * MAX_FOLDERS + 1_000, 0),
            &mut |incoming| {
                match incoming {
                    Incoming::Data(Untagged::List(listed)) => {
                        let folder = ServerFolder::new(listed, extended);
                        found.entry(folder.name.clone()).or_insert(folder);
                    }
                    Incoming::Data(Untagged::FolderStatus(name, status)) => {
                        if let Some(folder) = found.get_mut(&name) {
                            folder.status = Some(status);
                        }
                    }
                    other => return keep_nothing(other),
                }
                None
            },
        )
        .await?;
        Ok(found)
    }

    fn status_items(&self) -> String {
        let mut items = vec!["MESSAGES", "UNSEEN", "UIDNEXT", "UIDVALIDITY"];
        for (feature, item) in [
            (Feature::CondStore, "HIGHESTMODSEQ"),
            (Feature::StatusSize, "SIZE"),
            (Feature::ObjectId, "MAILBOXID"),
        ] {
            if self.can(feature) {
                items.push(item);
            }
        }
        format!("({})", items.join(" "))
    }

    /// The prefixes of folders that are not the user's own.
    async fn foreign_prefixes(&mut self) -> Result<Vec<Vec<u8>>, ImapError> {
        let namespaces = self.namespaces().await?;
        let personal: Vec<&Vec<u8>> = namespaces.personal.iter().map(|(name, _)| name).collect();
        Ok(namespaces
            .others
            .iter()
            .chain(&namespaces.shared)
            .map(|(name, _)| name)
            .filter(|name| !name.is_empty() && !personal.contains(name))
            .cloned()
            .collect())
    }

    async fn namespaces(&mut self) -> Result<Namespaces, ImapError> {
        if let Some(known) = &self.namespaces {
            return Ok(known.clone());
        }
        let mut found = Namespaces::default();
        if self.can(Feature::Namespace) {
            let command = self.command("NAMESPACE");
            let asked = self
                .ask(command, &mut |incoming| match incoming {
                    Incoming::Data(Untagged::Namespace(namespaces)) => {
                        found = namespaces;
                        None
                    }
                    other => keep_nothing(other),
                })
                .await;
            match asked {
                Ok(_) | Err(ImapError::Refused(_)) => {}
                Err(error) => return Err(error),
            }
        }
        self.namespaces = Some(found.clone());
        Ok(found)
    }

    /// Whether the server says that the user's folders lie inside the inbox (`INBOX.`), so that this is where the top is. Shared folders can stand
    /// beside it, so the list alone does not tell.
    ///
    /// # Errors
    ///
    /// The connection's own errors.
    pub async fn is_top_in_inbox(&mut self) -> Result<bool, ImapError> {
        let namespaces = self.namespaces().await?;
        let Some((prefix, Some(delimiter))) = namespaces.personal.first() else {
            return Ok(false);
        };
        let mut end = [0; 4];
        let inbox = prefix.strip_suffix(delimiter.encode_utf8(&mut end).as_bytes());
        Ok(inbox.is_some_and(|name| name.eq_ignore_ascii_case(b"INBOX")))
    }

    /// The name of a new folder: `leaf` inside `parent`, or at the top, which on some servers is
    /// inside the inbox.
    ///
    /// # Errors
    ///
    /// [`ImapError::InvalidInput`] when the server's folders cannot be named so, or the
    /// connection's own errors.
    pub async fn new_folder_name(
        &mut self,
        parent: Option<&ServerFolder>,
        leaf: &str,
    ) -> Result<MailboxName, ImapError> {
        if let Some(parent) = parent {
            let delimiter = parent
                .delimiter
                .filter(|_| parent.can_have_children)
                .ok_or(ImapError::InvalidInput(
                    "the folder cannot have folders in it",
                ))?;
            return Ok(parent.name.child(delimiter, leaf)?);
        }
        let namespaces = self.namespaces().await?;
        let Some((prefix, delimiter)) = namespaces.personal.first() else {
            mutf7::check_leaf(None, leaf)?;
            return Ok(MailboxName::new(leaf)?);
        };
        mutf7::check_leaf(*delimiter, leaf)?;
        let utf8 = self.utf8();
        let mut wire = prefix.clone();
        wire.extend_from_slice(&MailboxName::new(leaf)?.to_wire(utf8));
        MailboxName::from_wire(&wire, utf8)
            .ok_or(ImapError::InvalidInput("not a usable folder name"))
    }

    /// The counts of one folder. `STATUS` is not for the open one, as servers may answer with old counts (RFC 9051, 6.3.11): that one is left
    /// first, or, where a server cannot do that, opened anew and searched for what is unread.
    ///
    /// # Errors
    ///
    /// [`ImapError::NotFound`], or the connection's own errors.
    pub async fn folder_status(&mut self, name: &MailboxName) -> Result<FolderStatus, ImapError> {
        if self.open.as_ref().is_some_and(|open| open.name == *name) {
            if !self.can(Feature::Unselect) {
                return self.counts_of_open(name).await;
            }
            self.leave(name).await?;
        }
        let command = self
            .command("STATUS")
            .folder(name)?
            .word(self.status_items());
        let mut found = None;
        self.ask(command, &mut |incoming| match incoming {
            Incoming::Data(Untagged::FolderStatus(which, status)) if which == *name => {
                found = Some(status);
                None
            }
            other => keep_nothing(other),
        })
        .await?;
        found.ok_or(ImapError::NoContent)
    }

    /// The counts as opening the folder tells them. Without `STATUS`, its size is not known.
    async fn counts_of_open(&mut self, name: &MailboxName) -> Result<FolderStatus, ImapError> {
        let open = self.open(name).await?.clone();
        let unread = match self.search_raw("UNSEEN", Until::default()).await {
            Ok(found) if found.said && found.whole => u32::try_from(found.uids.len()).ok(),
            Ok(_) | Err(ImapError::Refused(_) | ImapError::Unavailable(_)) => None,
            Err(error) => return Err(error),
        };
        Ok(FolderStatus {
            messages: Some(open.exists),
            unseen: unread,
            uid_next: open.uid_next,
            uid_validity: Some(open.validity),
            highest_modseq: open.highest_modseq,
            size: None,
            mailbox_id: open.mailbox_id,
        })
    }

    /// Makes a folder, with a role if the server can remember one, and subscribes to it so that other
    /// programs show it.
    ///
    /// # Errors
    ///
    /// [`ImapError::AlreadyExists`], [`ImapError::AccessDenied`], [`ImapError::OutcomeUnknown`], or
    /// the connection's own errors.
    pub async fn create_folder(
        &mut self,
        name: &MailboxName,
        role: Option<Role>,
    ) -> Result<(), ImapError> {
        let mut command = self.command("CREATE").folder(name)?;
        if self.can(Feature::CreateSpecialUse)
            && let Some(attribute) = role.and_then(Role::attribute)
        {
            command = command.word(format!("(USE ({attribute}))"));
        }
        self.change(command).await?;
        self.subscribe("SUBSCRIBE", name).await;
        Ok(())
    }

    /// Renames or moves a folder with everything in it.
    ///
    /// # Errors
    ///
    /// [`ImapError::InvalidInput`] for the inbox (a server would move its messages instead), and as
    /// [`Connection::create_folder`].
    pub async fn rename_folder(
        &mut self,
        from: &MailboxName,
        to: &MailboxName,
    ) -> Result<(), ImapError> {
        if from.is_inbox() || to.is_inbox() {
            return Err(ImapError::InvalidInput("the inbox keeps its name"));
        }
        self.leave(from).await?;
        let command = self.command("RENAME").folder(from)?.folder(to)?;
        self.change(command).await?;
        self.subscribe("UNSUBSCRIBE", from).await;
        self.subscribe("SUBSCRIBE", to).await;
        Ok(())
    }

    /// Removes a folder **and every message in it**, for good.
    ///
    /// # Errors
    ///
    /// [`ImapError::InvalidInput`] for the inbox, [`ImapError::NotFound`],
    /// [`ImapError::AccessDenied`], [`ImapError::OutcomeUnknown`], or the connection's own errors.
    pub async fn delete_folder(&mut self, name: &MailboxName) -> Result<(), ImapError> {
        if name.is_inbox() {
            return Err(ImapError::InvalidInput("the inbox cannot be removed"));
        }
        self.leave(name).await?;
        let command = self.command("DELETE").folder(name)?;
        self.change(command).await?;
        self.subscribe("UNSUBSCRIBE", name).await;
        Ok(())
    }

    /// Whether other programs show the folder is a courtesy: the folder itself is done, so a failure
    /// here is none.
    async fn subscribe(&mut self, what: &'static str, name: &MailboxName) {
        let Ok(command) = self.command(what).folder(name) else {
            return;
        };
        if self.ask(command, &mut keep_nothing).await.is_err() {
            tracing::debug!("the subscription to a folder could not be changed");
        }
    }

    /// Closes `name` if it is open, without removing the messages marked as deleted: never `CLOSE`.
    async fn leave(&mut self, name: &MailboxName) -> Result<(), ImapError> {
        if self.open.as_ref().is_none_or(|open| open.name != *name) {
            return Ok(());
        }
        if self.can(Feature::Unselect) {
            let command = self.command("UNSELECT");
            self.ask(command, &mut keep_nothing).await?;
            self.open = None;
        } else {
            self.open(&MailboxName::inbox()).await?;
        }
        Ok(())
    }
}
