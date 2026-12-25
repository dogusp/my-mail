//! An account with an app password that is reached with the user's own Google client from now on. **The mailbox is the same**, and so is all
//! that is known of it here; what changes is what everything is called, and where a message is.
//!
//! | With an app password (IMAP) | With one's own client (Gmail's API) |
//! |---|---|
//! | a mail is several rows: one in All Mail, one in the Inbox, one for each label | it is one row, with its places and its labels |
//! | an id for each of them, by folder | one id |
//! | a folder for each label | a category of the list |
//! | a move into a label's folder | the label is put on, and the Inbox is taken off |
//!
//! So whoever changes the way in asks the old one first what everything is called at the new one ([`Store::own_client_needs`]), and says it
//! here ([`Store::use_own_client`]). **Everything happens in one transaction**: whenever my-mail is stopped, the account is the old one or the
//! new one, whole.
//!
//! - **Nothing is loaded again.** Rows, texts and files stay; of a mail that was several rows, whatever one of them had. Only the lists are read
//!   from their start, and they name what is here already.
//! - **What the user did goes on.** A change that waits is said in the new mailbox's words and sent there. One that was under way stays unsure:
//!   the new server is asked about the message before anything of it is sent again, as after any lost answer.
//! - **Not everything can go over at every moment.** While a mail may have left, or a folder or a draft is being made, only the old way in can
//!   say what became of it. Then nothing changes ([`OwnClientResult::NotYet`]), and the caller tries again once that is settled.
//! - **Where the old way in followed the labels already**, a mail is one row with its places and its labels, as at the new one. Then these stay as they
//!   are, with what the user did to them, and only the names change.
//! - A category that was a keyword at the old way in becomes a label: the user gave it, and Gmail doesn't show keywords.
//!
//! Folders that become labels lose their place among the favourites; a hidden one is a label the folder pane doesn't show.
//!
//! **The same happens without a new way in**, where an account with an app password was followed folder by folder and is followed by its labels from now
//! on ([`folders_became_labels`]): the user's own folders become labels, and what waits there is said in the new words. Only what the messages are
//! called has to be asked for then.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use my_mail_model::{
    AccountId, ActionKind, Capabilities, CategoryColour, CategoryName, ConversationId, DavServers,
    DraftId, EmailAddress, FailureReason, FolderId, FolderRole, Identity, IdentityProvider,
    MailAccess, MessageId, Permissions, Place, Places, RemoteFolder, RuleAction, RuleFolder,
    SNOOZED, ServerId, SyncScope, Timestamp,
};
use rusqlite::params;

use crate::actions::labels::Labels;
use crate::actions::organise::{self, Coloured, RemoteCategory};
use crate::actions::value::{Delta, Field, State, Value};
use crate::actions::{deletions, overlay, snooze, steps};
use crate::dav_servers::{DavDeclined, MovedServers};
use crate::db::Db;
use crate::ids;
use crate::{
    Store, StoreError, Touched, calendars, contacts, dav_servers, entries, folders, mailbox,
    mailbox_sync, messages, providers, roles, rules, writing,
};

/// What a folder of the old way in is at Gmail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderAtGmail {
    /// One of the mailbox's own places, or the label of snoozed messages.
    Place(Place),
    /// "All Mail".
    AllMail,
    /// A label of the user's, by its whole name (`Travel/Norway`).
    Label(CategoryName),
    /// Nothing a message is in: "Starred", "Important", or a name that only holds others.
    Nothing,
}

/// What a message is called at Gmail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdsAtGmail {
    /// Its id.
    pub message: ServerId,
    /// Its conversation's.
    pub conversation: Option<ConversationId>,
}

/// What the old way in has to be asked before an account can be reached by one's own client.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnClientNeeds {
    /// The folders of which it has to be known what they are at Gmail.
    pub folders: Vec<ServerId>,
    /// The messages of which it has to be known what they are called there.
    pub messages: Vec<ServerId>,
    /// The folder snoozed messages wait in, when there is one: its label is [`Place::Snoozed`] at Gmail, and the new way in has to be told
    /// that this label is ours before it lists its folders.
    pub snoozed: Option<ServerId>,
}

impl OwnClientNeeds {
    /// Whether nothing is missing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.messages.is_empty()
    }
}

/// One's own client for an account that had an app password.
#[derive(Debug, Clone)]
pub struct OwnClient {
    /// Whose mailbox it is, as Google says.
    pub identity: Identity,
    /// The address of that mailbox, as its profile says.
    pub address: EmailAddress,
    /// What the account can do with it.
    pub capabilities: Capabilities,
    /// What the user allowed with it.
    pub permissions: Permissions,
    /// Gmail's own folders and the one of snoozed messages ([`OwnClientNeeds::snoozed`]), as the new way in lists them.
    pub places: Vec<RemoteFolder>,
    /// The user's labels, as the new way in lists them.
    pub labels: Vec<RemoteCategory>,
    /// What the folders here are at Gmail.
    pub folders: HashMap<ServerId, FolderAtGmail>,
    /// What the messages here are called there; `None` for one the old way in was asked for and doesn't have.
    pub messages: HashMap<ServerId, Option<IdsAtGmail>>,
}

/// Why an account can't change its way in at this moment. The old one goes on, and it passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotYet {
    /// A mail of the Outbox may have left, and only the old way in can tell.
    MailMayBeOut,
    /// A folder, a category or a draft is being made or changed, a message that was being changed isn't where it was, or "Mark all as read"
    /// waits for the rest of a label's folder.
    ChangesUnderWay,
    /// Something in calendars or contacts at servers of the user's own has not reached them: it would be lost with them.
    ItemsUnderWay {
        /// Something in the calendars has not; otherwise it is only in the contacts.
        in_calendars: bool,
    },
}

/// What became of [`Store::use_own_client`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnClientResult {
    /// The account has its new way in.
    Done {
        /// What changed.
        touched: Touched,
        /// The servers its calendar and contacts were at, each with who named it. **An account at Google has none, so they are not kept**:
        /// whoever calls this tells the user, or keeps them in an account of their own. Their password was the account's.
        dav: DavServers,
        /// Whether calendars or contacts of those servers were here, which are gone now, so that everything of them is read anew.
        moved: MovedServers,
        /// Which of the two the user wanted none of. At Google they are asked for by permission, so nothing of it is kept: whoever calls this doesn't
        /// ask for those.
        declined: DavDeclined,
    },
    /// Nothing changed: these came in meanwhile, and nobody said what they are at Gmail.
    Missing(OwnClientNeeds),
    /// Nothing changed.
    NotYet(NotYet),
}

impl Store {
    /// What has to be known of `account`, which has an app password, before it can be reached by the user's own Google client.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoMailServers`] when it is no such account, and the read errors of [`Store::accounts`].
    pub async fn own_client_needs(&self, account: AccountId) -> Result<OwnClientNeeds, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            require_mail_server(db, account)?;
            needs(db, &account.to_string(), &HashMap::new(), &HashMap::new())
        })
        .await
    }

    /// Has `account`, which has an app password at Gmail, reached by the user's own Google client from now on. The mail, the drafts, what
    /// waits to be sent, the snoozed messages and the kept files stay. Whoever calls it has ended everything that works with the old
    /// way in.
    ///
    /// The old entry of the credential store is noted for removal, in the same transaction.
    ///
    /// **Calendars and contacts at servers of the user's own leave this account**, with the stars that only this computer keeps: whoever calls
    /// this has asked the user. What has not reached those servers is never lost with them ([`NotYet::ItemsUnderWay`]).
    ///
    /// # Errors
    ///
    /// [`StoreError::AnotherMailbox`] when who signed in has not the mailbox of the account; [`StoreError::AlreadyAdded`] when another account is this mailbox; [`StoreError::NoMailServers`] when it has no app password; the write
    /// errors of [`Store::add_account`]. Nothing is changed then.
    pub async fn use_own_client(
        &self,
        account: AccountId,
        with: OwnClient,
    ) -> Result<OwnClientResult, StoreError> {
        self.durable_step(move |db| change(db, account, &with))
            .await
    }
}

/// Only an account with a password at a mail server has another way in.
fn require_mail_server(db: Db<'_>, account: AccountId) -> Result<Identity, StoreError> {
    let (provider, key) = providers::identity_of(db, account)?;
    if providers::access(db, account)? != MailAccess::Imap
        || provider != IdentityProvider::MailServer.as_str()
    {
        return Err(StoreError::NoMailServers { id: account });
    }
    Identity::from_parts(&provider, &key).map_err(|_| db.invalid("accounts", "identity"))
}

/// The mail here is of one mailbox, and that of another must never get into it: who signed in has to be at Google, with the account's address.
fn require_the_same_mailbox(
    db: Db<'_>,
    account: AccountId,
    with: &OwnClient,
) -> Result<(), StoreError> {
    let address: Option<String> = db.first(
        "SELECT address FROM accounts WHERE id = ?1",
        [account.to_string()],
        |row| row.get(0),
    )?;
    let address = address.ok_or(StoreError::NotFound { id: account })?;
    let address: EmailAddress = address
        .parse()
        .map_err(|_| db.invalid("accounts", "address"))?;
    if with.identity.provider() == IdentityProvider::Google
        && address.is_same_at_google(&with.address)
    {
        Ok(())
    } else {
        Err(StoreError::AnotherMailbox { id: account })
    }
}

/// Every id of a message that has to be another one, but those of steps that are over. A row that stands for a draft of this computer has none.
const IDS: &str = "SELECT server_id AS id FROM messages WHERE account_id = ?1 \
     UNION SELECT server_id FROM message_deletions WHERE account_id = ?1 \
     UNION SELECT server_id FROM snoozes WHERE account_id = ?1 \
     UNION SELECT server_id FROM drafts WHERE account_id = ?1 AND server_id IS NOT NULL \
     UNION SELECT server_id FROM draft_answers WHERE account_id = ?1 \
     UNION SELECT server_id FROM draft_copies WHERE account_id = ?1 AND server_id IS NOT NULL \
     UNION SELECT origin_message FROM draft_files WHERE origin_account = ?1 AND origin_message IS NOT NULL \
     UNION SELECT copy_id FROM parcels WHERE account_id = ?1 AND copy_id IS NOT NULL \
     UNION SELECT json_extract(fields, '$.answers.server_id') FROM drafts WHERE json_valid(fields) \
       AND json_extract(fields, '$.answers.account') = ?1 \
       AND json_extract(fields, '$.answers.server_id') IS NOT NULL";

fn needs(
    db: Db<'_>,
    account: &str,
    folders: &HashMap<ServerId, FolderAtGmail>,
    messages: &HashMap<ServerId, Option<IdsAtGmail>>,
) -> Result<OwnClientNeeds, StoreError> {
    let text = |row: &rusqlite::Row<'_>| row.get::<_, String>(0);
    let missing = |ids: Vec<String>, table, is_known: &dyn Fn(&ServerId) -> bool| {
        let mut missing = Vec::new();
        for id in ids {
            let id: ServerId = id.parse().map_err(|_| db.invalid(table, "server_id"))?;
            if !id.is_provisional() && id.as_draft().is_none() && !is_known(&id) {
                missing.push(id);
            }
        }
        Ok::<_, StoreError>(missing)
    };
    let snoozed: Option<String> = db.first(
        "SELECT f.server_id FROM snoozed_folders AS s JOIN folders AS f ON f.id = s.folder_id WHERE s.account_id = ?1",
        [account],
        text,
    )?;
    let snoozed = snoozed.map(|id| id.parse()).transpose();
    Ok(OwnClientNeeds {
        snoozed: snoozed.map_err(|_| db.invalid("folders", "server_id"))?,
        folders: missing(
            db.all(
                "SELECT server_id FROM folders WHERE account_id = ?1 ORDER BY id",
                [account],
                text,
            )?,
            "folders",
            &|id| folders.contains_key(id),
        )?,
        messages: missing(
            db.all(&format!("{IDS} ORDER BY id"), [account], text)?,
            "messages",
            &|id| messages.contains_key(id),
        )?,
    })
}

/// What only the old way in can bring to an end.
fn not_yet(db: Db<'_>, account: &str, with: &OwnClient) -> Result<Option<NotYet>, StoreError> {
    let may_be_out = mailbox::losses(db, account)?.maybe_sent > 0
        || db.exists(
            "SELECT 1 FROM parcels WHERE account_id = ?1 AND done_at IS NULL \
             AND (state = 'unknown' OR marked_at IS NOT NULL OR may_be_out = 1 OR copy IN ('looking', 'putting'))",
            [account],
        )?;
    if may_be_out {
        return Ok(Some(NotYet::MailMayBeOut));
    }
    let in_calendars = calendars::waiting_steps(db, account)? > 0;
    if in_calendars || contacts::waiting_steps(db, account)? > 0 {
        return Ok(Some(NotYet::ItemsUnderWay { in_calendars }));
    }
    for sql in [
        "SELECT 1 FROM folder_changes AS c JOIN folders AS f ON f.id = c.folder_id WHERE f.account_id = ?1",
        "SELECT 1 FROM categories WHERE account_id = ?1 AND step_id IS NOT NULL",
        "SELECT 1 FROM drafts WHERE account_id = ?1 AND server_id IS NULL AND asked = 1",
        "SELECT 1 FROM draft_copies WHERE account_id = ?1 AND state = 'asked'",
    ] {
        if db.exists(sql, [account])? {
            return Ok(Some(NotYet::ChangesUnderWay));
        }
    }
    let read: Vec<String> = db.all(
        "SELECT f.server_id FROM read_marks AS r JOIN folders AS f ON f.id = r.folder_id WHERE f.account_id = ?1",
        [account],
        |row| row.get(0),
    )?;
    let changing: Vec<String> = db.all(
        "SELECT m.server_id FROM message_shadows AS s JOIN messages AS m ON m.id = s.message_id WHERE m.account_id = ?1",
        [account],
        |row| row.get(0),
    )?;
    let is_label = |id: &String| {
        id.parse::<ServerId>()
            .ok()
            .and_then(|id| with.folders.get(&id))
            .is_some_and(|at| matches!(at, FolderAtGmail::Label(_)))
    };
    let is_gone = |id: &String| {
        id.parse::<ServerId>()
            .ok()
            .and_then(|id| with.messages.get(&id))
            .is_some_and(Option::is_none)
    };
    Ok((read.iter().any(is_label) || changing.iter().any(is_gone))
        .then_some(NotYet::ChangesUnderWay))
}

fn change(db: Db<'_>, account: AccountId, with: &OwnClient) -> Result<OwnClientResult, StoreError> {
    let old = require_mail_server(db, account)?;
    let key = account.to_string();
    require_the_same_mailbox(db, account, with)?;
    let dav = dav_servers::read(db, account)?;
    let declined = dav_servers::declined(db, account)?;
    let missing = needs(db, &key, &with.folders, &with.messages)?;
    if !missing.is_empty() {
        return Ok(OwnClientResult::Missing(missing));
    }
    if let Some(why) = not_yet(db, &key, with)? {
        return Ok(OwnClientResult::NotYet(why));
    }
    let mut touched = Touched::default();
    touched.account(&key);
    // What the user confirmed was about folders of the old way in.
    roles::forget(db, account)?;
    let were_places = providers::capabilities(db, account)?.sync_scope == SyncScope::Mailbox;
    let folders = Folders::change(db, &key, with, were_places)?;
    // Before anything is written over it: in which folder of the old way in the server has each.
    let mails = Mails::read(db, &key, with, &folders)?;
    let had_their_turn = rules::had_their_turn(db, &key)?;
    folders.translate(db, &key)?;
    folders.in_the_rules(db, &key)?;
    folders.place(db, &key)?;
    let keywords = mails.change(db, &key, &mut touched)?;
    rest_of_the_ids(db, &key, with)?;
    messages_that_are_gone(db, &key, with, &mut touched)?;
    folders.drop_old(db)?;
    // The list of the old way in had other ids.
    db.run("DELETE FROM categories WHERE account_id = ?1", [&key])?;
    organise::heard_categories(db, &key, &with.labels)?;
    folders.hide_labels(db, &key)?;
    give_keywords(db, &key, keywords)?;
    crate::labels::tidy(db, &key)?;
    let moved = way_in(db, account, &old, with)?;
    turns(db, &key, with, had_their_turn)?;
    Ok(OwnClientResult::Done {
        touched,
        dav,
        moved,
        declined,
    })
}

/// What had its turn with the rules that run here has had it: marks are made of ids here, and of other things in the old way in.
fn turns(
    db: Db<'_>,
    account: &str,
    with: &OwnClient,
    had: Vec<rules::Had>,
) -> Result<(), StoreError> {
    let mut rows = Vec::with_capacity(had.len());
    let mut elsewhere = Vec::new();
    for had in had {
        let old: ServerId = had
            .server_id
            .parse()
            .map_err(|_| db.invalid("messages", "server_id"))?;
        if let Some(Some(now)) = with.messages.get(&old)
            && let Some(id) = overlay::find(db, account, now.message.as_str())?
        {
            let id = MessageId::from_raw(id).ok_or_else(|| db.invalid("messages", "id"))?;
            rows.push((id, had.at));
        } else {
            // It is somewhere else by now, and nobody can say what it is called there.
            elsewhere.push((had.by_content, had.at));
        }
    }
    rules::mark_anew(db, account, rows.into_iter(), elsewhere.into_iter())
}

/// The account's own rows: who it is, how it is reached, and that everything is to be listed from the start.
fn way_in(
    db: Db<'_>,
    account: AccountId,
    old: &Identity,
    with: &OwnClient,
) -> Result<MovedServers, StoreError> {
    let key = account.to_string();
    let (provider, identity) = (with.identity.provider(), with.identity.key());
    let other: Option<String> = db.first(
        "SELECT id FROM accounts WHERE provider = ?1 AND identity = ?2 AND id <> ?3",
        params![provider.as_str(), identity, key],
        |row| row.get(0),
    )?;
    if let Some(other) = other {
        let existing = other.parse().map_err(|_| db.invalid("accounts", "id"))?;
        return Err(StoreError::AlreadyAdded { existing });
    }
    // What is only a copy of those servers goes. Nothing waits for them (`not_yet`).
    let moved = dav_servers::write(db, account, &DavServers::default(), true)?;
    for table in [
        "account_servers",
        "account_dav_declined",
        "account_sending",
        "sending_pace",
    ] {
        db.run(
            &format!("DELETE FROM {table} WHERE account_id = ?1"),
            [&key],
        )?;
    }
    db.run(
        "UPDATE accounts SET provider = ?2, identity = ?3, access = ?4 WHERE id = ?1",
        params![key, provider.as_str(), identity, MailAccess::Gmail.as_str()],
    )?;
    providers::write_capabilities(db, account, &with.capabilities)?;
    providers::write_permissions(db, account, &with.permissions)?;
    entries::note(db, old)?;
    entries::forget(db, &with.identity)?;
    db.run("DELETE FROM folder_list_sync WHERE account_id = ?1", [&key])?;
    mailbox_sync::forget(db, &key)?;
    Ok(moved)
}

// ----- Folders -----

/// What a folder that was here is now.
struct Was {
    at: FolderAtGmail,
    /// The folder that shows its messages now.
    into: i64,
    hidden: bool,
    /// Its list named whom the messages went to.
    showed_recipients: bool,
}

/// The folders of the account, before and after.
struct Folders {
    was: BTreeMap<i64, Was>,
    archive: i64,
    /// The place each of the new ones shows, as [`Places::bits`].
    bits: HashMap<i64, u8>,
    /// Whether the old way in followed the labels: then every row says itself where its message is.
    were_places: bool,
    /// The folders that became something else, where the others stay what they are; `None` where all of them did.
    only: Option<BTreeSet<i64>>,
}

impl Folders {
    /// Gives the folders of the mailbox's own places their new names and ids, and makes those that are missing. The others stay until nothing is in them.
    fn change(
        db: Db<'_>,
        account: &str,
        with: &OwnClient,
        were_places: bool,
    ) -> Result<Self, StoreError> {
        let rows = db.all(
            "SELECT id, server_id, is_hidden, role FROM folders WHERE account_id = ?1 ORDER BY id",
            [account],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )?;
        let mut here = Vec::with_capacity(rows.len());
        for (id, server_id, hidden, role) in rows {
            let server_id: ServerId = server_id
                .parse()
                .map_err(|_| db.invalid("folders", "server_id"))?;
            let at = with.folders.get(&server_id).cloned();
            let recipients = folders::shows_recipients(&role);
            here.push((id, at.unwrap_or(FolderAtGmail::Nothing), hidden, recipients));
        }
        // No name of the old way in is in the way of a new one.
        db.run(
            "UPDATE folders SET role = 'regular', address = NULL, parent_server_id = NULL, server_id = 'before:' || id \
             WHERE account_id = ?1",
            [account],
        )?;
        db.run(
            "DELETE FROM snoozed_folders WHERE account_id = ?1",
            [account],
        )?;
        let mut shown = HashMap::new();
        for remote in &with.places {
            let at = place_of(remote);
            let known = here
                .iter()
                .find(|(_, one, ..)| *one == at)
                .map(|(id, ..)| *id);
            let id = write_folder(db, account, known, remote)?;
            if let Some(bits) = bits_of(&at) {
                shown.insert(bits, id);
            }
        }
        let archive = *shown.get(&0).ok_or(StoreError::NoAllMail)?;
        if let Some(snoozed) = shown.get(&Places::from_iter([Place::Snoozed]).bits()) {
            db.run(
                "INSERT INTO snoozed_folders (account_id, folder_id) VALUES (?1, ?2)",
                params![account, snoozed],
            )?;
        }
        let was = here
            .into_iter()
            .map(|(id, at, hidden, showed_recipients)| {
                let into = bits_of(&at).and_then(|bits| shown.get(&bits).copied());
                let into = into.unwrap_or(archive);
                let was = Was {
                    at,
                    into,
                    hidden,
                    showed_recipients,
                };
                (id, was)
            })
            .collect();
        let bits = shown.into_iter().map(|(bits, id)| (id, bits)).collect();
        Ok(Self {
            was,
            archive,
            bits,
            were_places,
            only: None,
        })
    }

    /// The folders of an account that is followed by its labels from now on, and by the same way in: `labels` are those that became one. All others
    /// stay what they are, and those that are none of the mailbox's own places are left out: what waits for them is not said anew.
    fn turned(
        db: Db<'_>,
        account: &str,
        labels: &BTreeMap<i64, CategoryName>,
        archive: i64,
    ) -> Result<Self, StoreError> {
        let snoozed = organise::snoozed_folder(db, account)?;
        let rows = db.all(
            "SELECT id, is_hidden, role FROM folders WHERE account_id = ?1",
            [account],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        let mut was = BTreeMap::new();
        for (id, hidden, text) in rows {
            let role =
                folders::role_from_column(&text).ok_or_else(|| db.invalid("folders", "role"))?;
            let (at, into) = if let Some(label) = labels.get(&id) {
                (FolderAtGmail::Label(label.clone()), archive)
            } else if id == archive {
                (FolderAtGmail::AllMail, id)
            } else if snoozed == Some(id) {
                (FolderAtGmail::Place(Place::Snoozed), id)
            } else if let Some(place) = place_with(role) {
                (FolderAtGmail::Place(place), id)
            } else {
                continue;
            };
            let showed_recipients = folders::shows_recipients(&text);
            was.insert(
                id,
                Was {
                    at,
                    into,
                    hidden,
                    showed_recipients,
                },
            );
        }
        Ok(Self {
            was,
            archive,
            bits: HashMap::new(),
            were_places: false,
            only: Some(labels.keys().copied().collect()),
        })
    }

    /// Whether folder `id` became something else.
    fn is_new(&self, id: i64) -> bool {
        self.only.as_ref().is_none_or(|only| only.contains(&id))
    }

    /// Whether a move has to be said anew.
    fn is_said_anew(&self, from: Option<i64>, to: Option<i64>) -> bool {
        self.only.is_none()
            || ([from, to].into_iter().flatten().any(|id| self.is_new(id))
                && to.is_some_and(|to| self.was.contains_key(&to))
                && from.is_none_or(|from| self.was.contains_key(&from)))
    }

    fn at(&self, folder: Option<i64>) -> Option<&FolderAtGmail> {
        Some(&self.was.get(&folder?)?.at)
    }

    /// What a move of a message of the old way in is at Gmail: into which folder, if any, and which labels it changes.
    fn moved(&self, from: Option<i64>, to: Option<i64>) -> (Option<i64>, Delta) {
        let mut labels = Delta::default();
        let (from, to) = (self.at(from), to.and_then(|to| self.was.get(&to)));
        let Some(to) = to else {
            return (None, labels);
        };
        if let Some(FolderAtGmail::Label(name)) = from
            && !matches!(to.at, FolderAtGmail::Place(Place::Bin | Place::Spam))
            && to.at != FolderAtGmail::Label(name.clone())
        {
            labels.remove.push(name.as_str().to_owned());
        }
        let was_in_place = matches!(from, Some(FolderAtGmail::Place(_)));
        let into = match &to.at {
            FolderAtGmail::Place(_) => Some(to.into),
            FolderAtGmail::Label(name) => {
                labels.add.push(name.as_str().to_owned());
                was_in_place.then_some(self.archive)
            }
            // Out of a label's folder it only loses the label.
            FolderAtGmail::AllMail | FolderAtGmail::Nothing => {
                (!matches!(from, Some(FolderAtGmail::Label(_)))).then_some(self.archive)
            }
        };
        (into, labels)
    }

    /// Says everything the user did in the new mailbox's words.
    fn translate(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        // Each keeps its number, so what waits says the right thing already.
        let is_said = self.were_places && self.was.iter().all(|(id, was)| was.into == *id);
        if !is_said {
            self.waiting(db, account)?;
            self.noted(db, account)?;
        }
        self.written_beside(db, account)?;
        // Nothing of a note of the old way in helps the new one to know its own move again, and a server that was busy is another.
        db.run(
            "UPDATE message_shadows SET begun = NULL, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
             WHERE message_id IN (SELECT id FROM messages WHERE account_id = ?1)",
            [account],
        )?;
        // A folder that was made or renamed is none any more.
        db.run(
            "UPDATE action_steps SET undoable = 0 WHERE undoable = 1 AND EXISTS (SELECT 1 FROM json_each(others) AS o \
             JOIN folders AS f ON f.id = coalesce(json_extract(o.value, '$.Created.folder'), json_extract(o.value, '$.Folder.folder')) \
             WHERE f.account_id = ?1)",
            [account],
        )?;
        Ok(())
    }

    /// Where a message was or was seen, as it is noted beside what the user did.
    fn written_beside(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        for (id, was) in &self.was {
            db.run(
                "UPDATE message_shadows SET folder_id = ?2 WHERE folder_id = ?1",
                [*id, was.into],
            )?;
            for column in ["was_in", "shown_in"] {
                db.run(
                    &format!(
                        "UPDATE message_deletions SET {column} = ?2 WHERE account_id = ?3 AND {column} = ?1"
                    ),
                    params![id, was.into, account],
                )?;
            }
            for column in ["seen_in", "seen_bin"] {
                db.run(
                    &format!(
                        "UPDATE step_changes SET {column} = ?2 WHERE account_id = ?3 AND {column} = ?1"
                    ),
                    params![id, was.into, account],
                )?;
            }
        }
        Ok(())
    }

    /// The moves that wait. Where the server has the message is read before anything else is written.
    fn waiting(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        let rows = db.all(
            "SELECT c.message_id, c.step_id, c.value, s.folder_id, \
             (SELECT t.was FROM step_changes AS t WHERE t.step_id = c.step_id AND t.message_id = c.message_id AND t.field = 4) \
             FROM message_changes AS c JOIN message_shadows AS s ON s.message_id = c.message_id \
             JOIN messages AS m ON m.id = c.message_id WHERE m.account_id = ?1 AND c.field = 4",
            [account],
            |row| {
                Ok((
                    (row.get::<_, i64>(0)?, row.get::<_, i64>(1)?),
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )?;
        for ((message, step), value, at_server, was) in rows {
            let to = folder_of(&Value::read(db, "message_changes", "value", &value)?);
            // Nobody knows where it is while it is under way; where the user took it from is as near as can be said.
            let from = match (at_server, was) {
                (Some(folder), _) => Some(folder),
                (None, Some(was)) => folder_of(&Value::read(db, "step_changes", "was", &was)?),
                (None, None) => None,
            };
            if !self.is_said_anew(from, to) {
                continue;
            }
            let (into, labels) = self.moved(from, to);
            overlay::drop_change(db, message, Field::Place)?;
            if let Some(into) = into {
                overlay::put_change(db, message, step, &Value::place(into))?;
            }
            if !labels.is_empty() {
                overlay::join_categories(db, message, step, &labels)?;
            }
        }
        Ok(())
    }

    /// The moves of the steps, by which they are undone and tried again.
    fn noted(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        let rows = db.all(
            "SELECT step_id, message_id, was, became FROM step_changes WHERE account_id = ?1 AND field = 4",
            [account],
            |row| {
                Ok((
                    (row.get::<_, i64>(0)?, row.get::<_, i64>(1)?),
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )?;
        for ((step, message), was, became) in rows {
            let from = folder_of(&Value::read(db, "step_changes", "was", &was)?);
            let to = folder_of(&Value::read(db, "step_changes", "became", &became)?);
            if !self.is_said_anew(from, to) {
                continue;
            }
            let (into, labels) = self.moved(from, to);
            if !labels.is_empty() {
                db.run(
                    "INSERT OR IGNORE INTO step_changes (step_id, message_id, field, account_id, server_id, was, became, failed, details) \
                     SELECT step_id, message_id, ?3, account_id, server_id, ?4, ?5, failed, details FROM step_changes \
                     WHERE step_id = ?1 AND message_id = ?2 AND field = 4",
                    params![
                        step,
                        message,
                        Field::Categories.column(),
                        Value::Categories(Delta::default()).write(),
                        Value::Categories(labels).write()
                    ],
                )?;
            }
            if let Some(into) = into {
                let from = from
                    .and_then(|from| self.was.get(&from))
                    .map(|was| was.into);
                let was = Value::Place {
                    folder: from,
                    places: None,
                };
                db.run(
                    "UPDATE step_changes SET was = ?3, became = ?4 WHERE step_id = ?1 AND message_id = ?2 AND field = 4",
                    params![step, message, was.write(), Value::place(into).write()],
                )?;
            } else {
                db.run(
                    "DELETE FROM step_changes WHERE step_id = ?1 AND message_id = ?2 AND field = 4",
                    [step, message],
                )?;
            }
        }
        Ok(())
    }

    /// The rules that run here name the folders of now: a move into a folder that is a label gives the label and takes the mail out of the
    /// Inbox. A folder Gmail doesn't have stays named, and the rule says that it is gone.
    fn in_the_rules(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        rules::rewrite(db, account, |rule| {
            let mut actions = Vec::with_capacity(rule.actions.len() + 1);
            let mut labels: Vec<String> = Vec::new();
            let mut is_other = false;
            for mut action in std::mem::take(&mut rule.actions) {
                let is_move = matches!(action, RuleAction::MoveTo(_));
                if let RuleAction::MoveTo(folder) | RuleAction::CopyTo(folder) = &mut action
                    && let Some(id) = folder.id.map(FolderId::raw).filter(|id| self.is_new(*id))
                    && let Some(was) = self.was.get(&id)
                    && was.at != FolderAtGmail::Nothing
                {
                    is_other = true;
                    if let FolderAtGmail::Label(name) = &was.at {
                        labels.push(name.as_str().to_owned());
                        if !is_move {
                            continue;
                        }
                    }
                    *folder = folder_named(db, was.into)?;
                }
                actions.push(action);
            }
            if !labels.is_empty() {
                let given = actions.iter_mut().find_map(|action| match action {
                    RuleAction::Categorise(names) => Some(names),
                    _ => None,
                });
                if let Some(names) = given {
                    let key = |name: &str| CategoryName::new(name).map(|name| name.key());
                    let there: Vec<_> = names.iter().map(|name| key(name)).collect();
                    names.extend(
                        labels
                            .into_iter()
                            .filter(|name| !there.contains(&key(name))),
                    );
                } else {
                    actions.insert(0, RuleAction::Categorise(labels));
                }
            }
            rule.actions = actions;
            Ok(is_other)
        })
    }

    /// Puts every message where its row says that it is, each row for itself.
    fn place(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        for (id, was) in &self.was {
            if self.were_places {
                db.run(
                    "UPDATE messages SET folder_id = ?2 WHERE folder_id = ?1",
                    [*id, was.into],
                )?;
            } else {
                let bits = self.bits.get(&was.into).copied().unwrap_or_default();
                db.run(
                    "UPDATE messages SET folder_id = ?2, places = ?3 WHERE folder_id = ?1",
                    params![id, was.into, bits],
                )?;
            }
            let shows = overlay::shows_recipients(db, Some(was.into))?;
            if was.showed_recipients != shows {
                let there: Vec<i64> = db.all(
                    "SELECT id FROM messages WHERE folder_id = ?1",
                    [was.into],
                    |row| row.get(0),
                )?;
                for message in there {
                    messages::write_correspondent(db, message)?;
                }
            }
        }
        for (id, bits) in self.bits.iter().filter(|_| !self.were_places) {
            db.run(
                "UPDATE message_shadows SET places = ?2 WHERE folder_id = ?1 \
                 AND message_id IN (SELECT id FROM messages WHERE account_id = ?3)",
                params![id, bits, account],
            )?;
        }
        Ok(())
    }

    /// The folders that are none any more, which nothing is in by now, and what was kept for reading folder by folder.
    fn drop_old(&self, db: Db<'_>) -> Result<(), StoreError> {
        for (id, was) in &self.was {
            for table in [
                "message_sync",
                "message_arrivals",
                "missing_messages",
                "folder_numberings",
            ] {
                db.run(&format!("DELETE FROM {table} WHERE folder_id = ?1"), [id])?;
            }
            if was.into != *id {
                db.run("DELETE FROM folders WHERE id = ?1", [id])?;
            }
        }
        Ok(())
    }

    /// A folder that was hidden is a label that isn't shown.
    fn hide_labels(&self, db: Db<'_>, account: &str) -> Result<(), StoreError> {
        for was in self.was.values().filter(|was| was.hidden) {
            if let FolderAtGmail::Label(name) = &was.at {
                db.run(
                    "UPDATE labels SET shown = 0 WHERE account_id = ?1 AND name_key = ?2",
                    [account, &name.key()],
                )?;
            }
        }
        Ok(())
    }
}

/// The account keyed `account` is followed by its labels from now on, and `labels` are its folders that became one: they are about to be deleted
/// here. In the caller's transaction, before that. `all_mail` is the folder with every message, where the list named it.
///
/// - **What the user did there goes on.** A move into such a folder gives the label, and takes the mail out of the Inbox. A message with something that
///   waits stays, in the archive, until the server said what it is called now: then it is one with the row the new list brings.
/// - One that nobody could know again under its new id goes with its folder, and the steps say so. So does what waits for the folder itself.
/// - All other rows go: the list brings each of these messages once.
/// - The rules of this computer name the label from now on.
pub(crate) fn folders_became_labels(
    db: Db<'_>,
    account: &str,
    labels: &[(ServerId, CategoryName)],
    all_mail: Option<i64>,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let mut ours = BTreeMap::new();
    for (server_id, label) in labels {
        let id = db.first(
            "SELECT id FROM folders WHERE account_id = ?1 AND server_id = ?2",
            [account, server_id.as_str()],
            |row| row.get::<_, i64>(0),
        )?;
        if let Some(id) = id {
            ours.insert(id, label.clone());
        }
    }
    if ours.is_empty() {
        return Ok(());
    }
    for id in ours.keys() {
        organise::became_a_label(db, *id)?;
    }
    let archive = match all_mail {
        Some(id) => Some(id),
        None => organise::with_role(db, account, FolderRole::Archive)?,
    };
    let archive = archive.filter(|id| !ours.contains_key(id));
    let mut kept = Vec::new();
    for (id, server_id) in changed_in(db, &ours)? {
        touched.message(db, id)?;
        let is_known = matches!(ids::known_of(db, account, &server_id)?, ids::Known::All(_));
        if is_known && archive.is_some() {
            kept.push(id);
            continue;
        }
        for change in overlay::changes(db, id)? {
            steps::refuse(
                db,
                id,
                change.value.field(),
                change.step,
                FailureReason::FolderGone,
                None,
                now,
            )?;
        }
    }
    let Some(archive) = archive else {
        tracing::warn!("an account is followed by its labels, and its archive is not known");
        return Ok(());
    };
    let folders = Folders::turned(db, account, &ours, archive)?;
    folders.waiting(db, account)?;
    folders.noted(db, account)?;
    folders.in_the_rules(db, account)?;
    for &id in &kept {
        for folder in ours.keys() {
            db.run(
                "UPDATE messages SET folder_id = ?3 WHERE id = ?1 AND folder_id = ?2",
                [id, *folder, archive],
            )?;
            db.run(
                "UPDATE message_shadows SET folder_id = NULL, places = NULL WHERE message_id = ?1 AND folder_id = ?2",
                [id, *folder],
            )?;
        }
        db.run(
            "UPDATE message_shadows SET unsure = 1, looks = 0, retry_at = NULL WHERE message_id = ?1",
            [id],
        )?;
    }
    // Every mail is under All mail once, and can have been read there before it was read in the folder: what the server names there is this one
    // even so.
    for id in kept {
        db.run(
            "UPDATE messages SET named_after = ?1 WHERE folder_id = ?2 AND id < ?1 AND named_after < ?1 \
             AND internet_id = (SELECT internet_id FROM messages WHERE id = ?1)",
            [id, archive],
        )?;
    }
    folders.written_beside(db, account)
}

/// The messages with something that waits and that are in one of `folders`, as they are shown or as the server has them; with their ids there.
fn changed_in(
    db: Db<'_>,
    folders: &BTreeMap<i64, CategoryName>,
) -> Result<BTreeMap<i64, String>, StoreError> {
    let mut found = BTreeMap::new();
    for folder in folders.keys() {
        let rows = db.all(
            "SELECT m.id, m.server_id FROM message_shadows AS s JOIN messages AS m ON m.id = s.message_id \
             WHERE (m.folder_id = ?1 OR s.folder_id = ?1) \
             AND EXISTS (SELECT 1 FROM message_changes AS c WHERE c.message_id = m.id)",
            [folder],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        found.extend(rows);
    }
    Ok(found)
}

fn folder_named(db: Db<'_>, folder: i64) -> Result<RuleFolder, StoreError> {
    let id = FolderId::from_raw(folder).ok_or_else(|| db.invalid("folders", "id"))?;
    let found = folders::get(db.connection, db.path, id)?;
    let found = found.ok_or_else(|| db.invalid("folders", "id"))?;
    Ok(RuleFolder {
        id: Some(id),
        server: None,
        name: found.name,
    })
}

fn folder_of(value: &Value) -> Option<i64> {
    match value {
        Value::Place { folder, .. } => *folder,
        _ => None,
    }
}

/// What a folder of the new way in shows.
fn place_of(folder: &RemoteFolder) -> FolderAtGmail {
    if let Some(place) = place_with(folder.role) {
        return FolderAtGmail::Place(place);
    }
    match folder.role {
        FolderRole::Archive => FolderAtGmail::AllMail,
        _ if folder.name.as_str().eq_ignore_ascii_case(SNOOZED) => {
            FolderAtGmail::Place(Place::Snoozed)
        }
        _ => FolderAtGmail::Nothing,
    }
}

/// The place a folder with this role shows.
const fn place_with(role: FolderRole) -> Option<Place> {
    match role {
        FolderRole::Inbox => Some(Place::Inbox),
        FolderRole::Drafts => Some(Place::Drafts),
        FolderRole::SentItems => Some(Place::Sent),
        FolderRole::DeletedItems => Some(Place::Bin),
        FolderRole::JunkEmail => Some(Place::Spam),
        FolderRole::Archive | FolderRole::Regular => None,
    }
}

/// The [`Places::bits`] of what is only there; `None` for what is no place.
fn bits_of(at: &FolderAtGmail) -> Option<u8> {
    match at {
        FolderAtGmail::Place(place) => Some(Places::from_iter([*place]).bits()),
        FolderAtGmail::AllMail => Some(0),
        FolderAtGmail::Label(_) | FolderAtGmail::Nothing => None,
    }
}

/// Writes a folder of the new way in, over the one `known` here if there is one.
fn write_folder(
    db: Db<'_>,
    account: &str,
    known: Option<i64>,
    remote: &RemoteFolder,
) -> Result<i64, StoreError> {
    if let Some(id) = known {
        db.run(
            "UPDATE folders SET server_id = ?2 WHERE id = ?1",
            params![id, remote.server_id.as_str()],
        )?;
    }
    folders::write_one(db, account, remote)
}

// ----- Messages -----

/// Messages the old way in was asked for and doesn't have: as when a page says that they are gone. Nobody is changing them.
fn messages_that_are_gone(
    db: Db<'_>,
    account: &str,
    with: &OwnClient,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    for old in with
        .messages
        .iter()
        .filter_map(|(old, now)| now.is_none().then_some(old))
    {
        deletions::end(db, account, old.as_str(), None)?;
        if let Some(id) = overlay::find(db, account, old.as_str())? {
            messages::delete(db, id)?;
            touched.message(db, id)?;
        }
        snooze::offer(db, account, old.as_str())?;
        db.run(
            "UPDATE parcels SET copy_id = NULL, copy_is_ours = 0 WHERE account_id = ?1 AND copy_id = ?2",
            [account, old.as_str()],
        )?;
        db.run(
            "DELETE FROM draft_copies WHERE account_id = ?1 AND server_id = ?2",
            [account, old.as_str()],
        )?;
        db.run(
            "DELETE FROM drafts WHERE account_id = ?1 AND server_id = ?2 AND dropped = 1",
            [account, old.as_str()],
        )?;
        // The words are here still, and are saved as a new draft.
        let drafts: Vec<i64> = db.all(
            "SELECT id FROM drafts WHERE account_id = ?1 AND server_id = ?2",
            [account, old.as_str()],
            |row| row.get(0),
        )?;
        for draft in drafts {
            let draft = DraftId::from_raw(draft).ok_or_else(|| db.invalid("drafts", "id"))?;
            writing::part_with_new_key(db, draft)?;
        }
    }
    Ok(())
}

/// A row of a mail.
struct Row {
    id: i64,
    old: ServerId,
    /// Where the server has it; `None` while that isn't known.
    at: Option<i64>,
    /// Whether somebody is changing it.
    changing: bool,
    /// Whether it has categories.
    marked: bool,
}

/// The rows of the account by the mail they are.
struct Mails<'a> {
    folders: &'a Folders,
    all: BTreeMap<&'a ServerId, Mail<'a>>,
}

/// One mail, and the rows it was.
#[derive(Default)]
struct Mail<'a> {
    conversation: Option<&'a ConversationId>,
    rows: Vec<Row>,
}

impl Mail<'_> {
    /// Its places and its labels at the server, as all of its rows say together, and whether any of them says something.
    fn at_the_server(
        &self,
        db: Db<'_>,
        folders: &Folders,
    ) -> Result<(Places, Vec<String>, bool), StoreError> {
        let (mut places, mut labels, mut is_known) = (Places::default(), Vec::new(), false);
        if folders.were_places {
            for row in &self.rows {
                let Some(state) = overlay::at_server(db, row.id)? else {
                    continue;
                };
                is_known |= row.at.is_some();
                places = places.with(state.labels.map(|labels| labels.places).unwrap_or_default());
                for name in state.categories {
                    if !labels
                        .iter()
                        .any(|one: &String| one.to_lowercase() == name.to_lowercase())
                    {
                        labels.push(name);
                    }
                }
            }
            return Ok((places, labels, is_known));
        }
        for was in self.rows.iter().filter_map(|row| folders.was.get(&row.at?)) {
            is_known = true;
            let bits = folders.bits.get(&was.into).copied().unwrap_or_default();
            places = places.with(Places::from_bits(bits).unwrap_or_default());
            if let FolderAtGmail::Label(name) = &was.at {
                let name = name.as_str().to_owned();
                if !labels.contains(&name) {
                    labels.push(name);
                }
            }
        }
        Ok((places, labels, is_known))
    }

    /// The categories its rows had at the server and still have here, but for `labels`.
    fn keywords(&self, db: Db<'_>, labels: &[String]) -> Result<Vec<String>, StoreError> {
        let mut names: Vec<String> = Vec::new();
        for row in self.rows.iter().filter(|row| row.marked) {
            let shown = overlay::categories(db, row.id)?;
            let there =
                overlay::at_server(db, row.id)?.map_or_else(Vec::new, |state| state.categories);
            let same = |left: &str, right: &str| left.to_lowercase() == right.to_lowercase();
            for name in shown {
                if there.iter().any(|one| same(one, &name))
                    && !labels.iter().chain(&names).any(|one| same(one, &name))
                {
                    names.push(name);
                }
            }
        }
        Ok(names)
    }
}

impl<'a> Mails<'a> {
    fn read(
        db: Db<'_>,
        account: &str,
        with: &'a OwnClient,
        folders: &'a Folders,
    ) -> Result<Self, StoreError> {
        let rows = db.all(
            "SELECT m.id, m.server_id, CASE WHEN s.message_id IS NULL THEN m.folder_id ELSE s.folder_id END, s.message_id IS NOT NULL, \
             EXISTS (SELECT 1 FROM message_categories AS c WHERE c.message_id = m.id) \
             FROM messages AS m LEFT JOIN message_shadows AS s ON s.message_id = m.id WHERE m.account_id = ?1 ORDER BY m.id",
            [account],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                    (row.get(3)?, row.get(4)?),
                ))
            },
        )?;
        let mut all: BTreeMap<&ServerId, Mail<'_>> = BTreeMap::new();
        for (id, old, at, (changing, marked)) in rows {
            let old: ServerId = old
                .parse()
                .map_err(|_| db.invalid("messages", "server_id"))?;
            // What stands for a draft of this computer stays as it is.
            let Some(Some(now)) = with.messages.get(&old) else {
                continue;
            };
            let mail = all.entry(&now.message).or_default();
            mail.conversation = mail.conversation.or(now.conversation.as_ref());
            mail.rows.push(Row {
                id,
                old,
                at,
                changing,
                marked,
            });
        }
        Ok(Self { folders, all })
    }

    /// Makes one row of all rows of a mail, with its new name, its places and its labels. Answers the categories that were keywords, by message.
    fn change(
        mut self,
        db: Db<'_>,
        account: &str,
        touched: &mut Touched,
    ) -> Result<Vec<(i64, Vec<String>)>, StoreError> {
        let named: HashSet<String> = db
            .all(
                &format!(
                    "SELECT id FROM ({}) UNION SELECT server_id FROM step_changes WHERE account_id = ?1",
                    IDS.replacen("SELECT server_id AS id FROM messages WHERE account_id = ?1 UNION", "", 1)
                        .replacen("SELECT server_id FROM", "SELECT server_id AS id FROM", 1)
                ),
                [account],
                |row| row.get(0),
            )?
            .into_iter()
            .collect();
        let mut keywords = Vec::new();
        for (now, mail) in &mut self.all {
            // The row that the lists show it by keeps its number.
            let order = |row: &Row| {
                let bits = row.at.and_then(|at| self.folders.was.get(&at));
                let bits = bits.and_then(|was| self.folders.bits.get(&was.into));
                let shown = bits.and_then(|bits| Places::from_bits(*bits)?.shown_in());
                let at = Place::ALL.iter().position(|place| Some(*place) == shown);
                (at.unwrap_or(Place::ALL.len()), row.id)
            };
            mail.rows.sort_by_key(order);
            let kept = one_row(db, account, self.folders, now, mail, &named, touched)?;
            keywords.extend(kept);
        }
        Ok(keywords)
    }
}

/// Makes one row of `mail`, called `now`. Answers its keywords, when it has any.
fn one_row(
    db: Db<'_>,
    account: &str,
    folders: &Folders,
    now: &ServerId,
    mail: &Mail<'_>,
    named: &HashSet<String>,
    touched: &mut Touched,
) -> Result<Option<(i64, Vec<String>)>, StoreError> {
    let Some((ours, others)) = mail.rows.split_first() else {
        return Ok(None);
    };
    let (places, labels, is_known) = mail.at_the_server(db, folders)?;
    let is_simple = mail.rows.len() == 1 && !ours.changing && !ours.marked && labels.is_empty();
    let base = if is_simple {
        None
    } else {
        overlay::at_server(db, ours.id)?
    };
    let keywords = mail.keywords(db, &labels)?;
    let mut stands = None;
    for other in others {
        rules::hand_over(db, other.id, ours.id)?;
        let later = ids::take_in(db, ours.id, other.id, touched)?;
        stands = stands.or(later.stands());
    }
    db.run(
        "UPDATE messages SET server_id = ?2, conversation_id = coalesce(?3, conversation_id) WHERE id = ?1",
        params![ours.id, now.as_str(), mail.conversation.map(ConversationId::as_str)],
    )?;
    for row in &mail.rows {
        if named.contains(row.old.as_str()) {
            ids::everywhere(db, account, row.old.as_str(), now.as_str())?;
        }
    }
    let Some(base) = base else {
        return Ok(None);
    };
    let server = if is_known {
        let labels_now = Labels::of(db, account, Some(places))?;
        State {
            folder: labels_now
                .and_then(|labels| labels.folder())
                .or(Some(folders.archive)),
            labels: labels_now,
            categories: labels,
            ..base
        }
    } else {
        State {
            folder: None,
            labels: None,
            categories: labels,
            ..base
        }
    };
    if let Some(shown) = overlay::shown(db, ours.id)? {
        let mut then = overlay::heard(db, ours.id, &server)?;
        if then.labels.is_none() {
            then.place_as(&shown);
        }
        overlay::show(db, ours.id, &shown, &then)?;
    }
    overlay::settle(db, ours.id)?;
    ids::keep_stand(db, ours.id, stands)?;
    snooze::ends_with_the_other(db, ours.id)?;
    ids::deleted_meanwhile(db, account, now.as_str(), ours.id, touched)?;
    touched.message(db, ours.id)?;
    Ok((!keywords.is_empty()).then_some((ours.id, keywords)))
}

/// What has an id and no row: what waits for a message, and the steps.
fn rest_of_the_ids(db: Db<'_>, account: &str, with: &OwnClient) -> Result<(), StoreError> {
    let left: Vec<String> = db.all(
        &format!(
            "SELECT id FROM ({IDS}) UNION SELECT server_id FROM step_changes WHERE account_id = ?1"
        ),
        [account],
        |row| row.get(0),
    )?;
    for old in left {
        let id: ServerId = old
            .parse()
            .map_err(|_| db.invalid("step_changes", "server_id"))?;
        if let Some(Some(now)) = with.messages.get(&id) {
            ids::everywhere(db, account, &old, now.message.as_str())?;
        }
    }
    // Where Sent ended was said of a folder of the old way in, and so was the note of what it had been given.
    db.run(
        "UPDATE parcels SET sent_folder = NULL, sent_validity = NULL, sent_next = NULL, remote = NULL WHERE account_id = ?1",
        [account],
    )?;
    Ok(())
}

/// Categories that were keywords become labels, as if the user had given them now: they are here, and Gmail doesn't have them.
fn give_keywords(
    db: Db<'_>,
    account: &str,
    keywords: Vec<(i64, Vec<String>)>,
) -> Result<(), StoreError> {
    let waiting = "SELECT x.name_key, min(x.name) FROM message_categories AS x \
         WHERE x.account_id = ?1 AND NOT EXISTS (SELECT 1 FROM categories AS c \
           WHERE c.account_id = x.account_id AND c.name_key = x.name_key) GROUP BY x.name_key";
    let mut names: BTreeMap<String, String> = db
        .all(waiting, [account], |row| Ok((row.get(0)?, row.get(1)?)))?
        .into_iter()
        .collect();
    let here: HashSet<String> = db
        .all(
            "SELECT name_key FROM categories WHERE account_id = ?1",
            [account],
            |row| row.get(0),
        )?
        .into_iter()
        .collect();
    for name in keywords.iter().flat_map(|(_, names)| names) {
        let key = name.to_lowercase();
        if !here.contains(&key) {
            names.entry(key).or_insert_with(|| name.clone());
        }
    }
    if names.is_empty() && keywords.is_empty() {
        return Ok(());
    }
    let added = keywords.iter().flat_map(|(_, names)| names);
    let added: BTreeMap<String, &String> = added.map(|name| (name.to_lowercase(), name)).collect();
    let kind = ActionKind::Categories {
        added: added
            .values()
            .filter_map(|name| CategoryName::new(name))
            .collect(),
        removed: Vec::new(),
    };
    let step = steps::begin(db, &kind)?;
    for (key, name) in names {
        let label = Coloured {
            name,
            colour: CategoryColour::NONE.number(),
        };
        organise::set_category(db, account, &key, Some(label), step)?;
    }
    let mut count = 0_u32;
    let only = keywords.first().map(|(id, _)| *id);
    for (id, names) in keywords {
        let delta = Delta {
            add: names,
            remove: Vec::new(),
        };
        count += u32::from(overlay::change(db, id, &Value::Categories(delta), step)?);
    }
    steps::finish(db, step, count, only.filter(|_| count == 1), &[], false)
}

#[cfg(test)]
#[path = "own_client_tests.rs"]
mod tests;
