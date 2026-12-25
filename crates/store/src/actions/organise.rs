//! What a step does besides messages: folders, the categories' list and the senders' rules. Each is
//! kept as what it is to be beside what the server has, like a message and its shadow.
//!
//! **A new folder** can be used at once: until the server has made it, it has an id of our own
//! ([`ServerId::provisional`]), and messages moved into it wait for the real one. When the server names a
//! folder with the same parent and name, by its answer or in the folder list, that *is* the folder:
//! a mailbox has no two of one name in one place, so a creation whose answer was lost is never done twice.
//!
//! **Deleting a folder** moves it into Deleted Items with everything in it. Only inside Deleted
//! Items is it deleted for good, message by message first (see `deletions.rs`), and the folder itself only once
//! the server says that it is empty and still in Deleted Items.
//!
//! **Undoing a new folder** takes the folder away only when the server said that our request made it
//! (`made_here`). One that was there already, made on another device, only gets the messages back that
//! the user moved into it; and as nobody can say which it is when the answer was lost, it stays then too.

use my_mail_model::{
    AccountId, CategoryColour, CategoryName, Classification, FailureReason, FolderId, FolderName,
    FolderRole, LabelId, MAX_FOLDER_NAME_CHARS, MailAccess, Mailbox, RemoteFolder, ServerId,
    Timestamp, address_key,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::pace::{self, Turn};
use super::value::{Field, Value};
use super::{Touched, folder_order, labels, relabel, steps};
use crate::StoreError;
use crate::db::Db;
use crate::folders::role_to_column;
use crate::roles;

/// The name of the folder snoozed messages wait in.
pub(crate) use my_mail_model::SNOOZED;
/// The name of the folder made for a mailbox without an Archive.
const ARCHIVE: &str = "Archive";
/// How many levels of folders are followed: far more than a mailbox has, so a circle ends.
const MAX_DEPTH: u32 = 300;

/// Why a folder cannot be created, renamed or moved so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FolderProblem {
    /// Another folder there has the name.
    #[error("another folder there has this name")]
    NameTaken,
    /// The name is empty.
    #[error("a folder needs a name")]
    NoName,
    /// The name is too long.
    #[error("the folder's name is too long")]
    NameTooLong,
    /// It is one of the mailbox's own folders.
    #[error("the mailbox's own folders stay as they are")]
    Standard,
    /// It would be inside itself.
    #[error("a folder cannot be inside itself")]
    InsideItself,
    /// The folder, or the one it should be in, is gone.
    #[error("the folder is gone")]
    Gone,
    /// The account's folders have not been read yet, so nobody knows where its top is.
    #[error("the account's folders have not been read yet")]
    NotReadYet,
}

/// What a step did besides messages, and what was before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Other {
    /// This folder was created.
    Created { folder: i64 },
    /// This folder got another name or place.
    Folder {
        folder: i64,
        was: Placed,
        became: Placed,
    },
    /// This category of the list was created, coloured or deleted.
    Category {
        account: String,
        was: Option<Coloured>,
        became: Option<Coloured>,
    },
    /// This sender's mail is always put there (as in the `classification` column).
    Sender {
        account: String,
        address: String,
        was: Option<i64>,
        became: Option<i64>,
    },
}

/// A folder's name and parent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Placed {
    pub(crate) name: String,
    pub(crate) parent: Option<String>,
}

/// A category's name and colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Coloured {
    pub(crate) name: String,
    pub(crate) colour: Option<u8>,
}

// ----- Folders -----

/// A folder as the actions need it.
#[derive(Debug, Clone)]
pub(crate) struct Known {
    pub(crate) id: i64,
    pub(crate) account: String,
    pub(crate) server_id: String,
    pub(crate) role: String,
    pub(crate) placed: Placed,
}

pub(crate) fn folder(db: Db<'_>, id: i64) -> Result<Option<Known>, StoreError> {
    db.first(
        "SELECT account_id, server_id, role, name, parent_server_id FROM folders WHERE id = ?1",
        [id],
        |row| {
            Ok(Known {
                id,
                account: row.get(0)?,
                server_id: row.get(1)?,
                role: row.get(2)?,
                placed: Placed {
                    name: row.get(3)?,
                    parent: row.get(4)?,
                },
            })
        },
    )
}

/// The folder of `account` with `role`.
pub(crate) fn with_role(
    db: Db<'_>,
    account: &str,
    role: FolderRole,
) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT id FROM folders WHERE account_id = ?1 AND role = ?2",
        [account, role_to_column(role)],
        |row| row.get(0),
    )
}

/// The top of a mailbox: what the folders there have as the one they lie in. Microsoft has a folder for it (`Some`), others have none (`None`).
/// Neither is a folder that is gone ([`FolderProblem::Gone`]), nor an account whose folders nobody has read ([`FolderProblem::NotReadYet`]).
#[derive(Debug)]
struct Top(Option<String>);

/// The top of `account`, as its Inbox says; `None` before the folder list has been read.
fn top(db: Db<'_>, account: &str) -> Result<Option<Top>, StoreError> {
    db.first(
        "SELECT parent_server_id FROM folders WHERE account_id = ?1 AND role = 'inbox'",
        [account],
        |row| row.get(0).map(Top),
    )
}

/// Folder `id` and every folder under it, by the parents shown, the top one first.
pub(crate) fn tree(db: Db<'_>, id: i64) -> Result<Vec<i64>, StoreError> {
    db.all(
        &format!(
            "WITH RECURSIVE inside(id, account_id, server_id, depth) AS ( \
             SELECT id, account_id, server_id, 0 FROM folders WHERE id = ?1 UNION \
             SELECT f.id, f.account_id, f.server_id, i.depth + 1 FROM folders AS f JOIN inside AS i \
             ON f.account_id = i.account_id AND f.parent_server_id = i.server_id \
             WHERE i.depth < {MAX_DEPTH}) \
             SELECT id FROM inside GROUP BY id ORDER BY min(depth), id"
        ),
        [id],
        |row| row.get(0),
    )
}

/// The recursive table `up`: folder `?1` and every folder it lies in, by the parents shown.
fn up() -> String {
    format!(
        "WITH RECURSIVE up(id, account_id, parent, role, depth) AS ( \
         SELECT id, account_id, parent_server_id, role, 0 FROM folders WHERE id = ?1 UNION \
         SELECT f.id, f.account_id, f.parent_server_id, f.role, u.depth + 1 \
         FROM up AS u JOIN folders AS f ON f.account_id = u.account_id AND f.server_id = u.parent \
         WHERE u.depth < {MAX_DEPTH}) "
    )
}

/// The Deleted Items or Junk Email that folder `id` lies in, or is.
pub(crate) fn bin(db: Db<'_>, id: i64) -> Result<Option<i64>, StoreError> {
    db.first(
        &format!(
            "{}SELECT id FROM up WHERE role IN (?2, ?3) ORDER BY depth LIMIT 1",
            up()
        ),
        params![
            id,
            role_to_column(FolderRole::DeletedItems),
            role_to_column(FolderRole::JunkEmail)
        ],
        |row| row.get(0),
    )
}

/// How a folder lies in its bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Way {
    /// The Deleted Items or Junk Email.
    pub(crate) bin: i64,
    /// The folder and those it lies in, up to the bin, each with how often it was moved: also when all of them are where they were
    /// again, this says that they were somewhere else.
    pub(crate) steps: String,
}

/// How folder `id` lies in its bin (as in [`bin`]); `None` when it lies in none.
pub(crate) fn way(db: Db<'_>, id: i64) -> Result<Option<Way>, StoreError> {
    let above = db.all(
        &format!(
            "{}SELECT up.id, up.role IN (?2, ?3), f.place_stamp FROM up JOIN folders AS f ON f.id = up.id ORDER BY depth",
            up()
        ),
        params![
            id,
            role_to_column(FolderRole::DeletedItems),
            role_to_column(FolderRole::JunkEmail)
        ],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    let mut steps = Vec::new();
    for (id, is_bin, stamp) in above {
        if is_bin {
            return Ok(Some(Way {
                bin: id,
                steps: steps.join(" "),
            }));
        }
        steps.push(format!("{id}.{stamp}"));
    }
    Ok(None)
}

/// Whether folder `id` lies in `bin` still as `steps` says; it was not noted for those from before (`None`).
pub(crate) fn lies_so(
    db: Db<'_>,
    id: i64,
    bin: i64,
    steps: Option<&str>,
) -> Result<bool, StoreError> {
    let now = way(db, id)?;
    Ok(now.is_some_and(|now| now.bin == bin && steps.is_none_or(|steps| steps == now.steps)))
}

/// Whether folder `id`, or one it lies in, is where the user moved it and not yet on the server.
pub(crate) fn is_moving(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    db.exists(
        &format!(
            "{}SELECT 1 FROM up JOIN folder_changes AS c ON c.folder_id = up.id WHERE c.moved = 1",
            up()
        ),
        [id],
    )
}

/// Whether folder `id` is Deleted Items or inside it.
pub(crate) fn is_in_trash(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    match bin(db, id)? {
        Some(bin) => Ok(folder(db, bin)?
            .is_some_and(|bin| bin.role == role_to_column(FolderRole::DeletedItems))),
        None => Ok(false),
    }
}

/// Another folder of that name in that place.
fn named(
    db: Db<'_>,
    account: &str,
    parent: Option<&str>,
    name: &str,
    but: Option<i64>,
) -> Result<Option<i64>, StoreError> {
    let siblings = db.all(
        "SELECT id, name FROM folders WHERE account_id = ?1 AND parent_server_id IS ?2",
        params![account, parent],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )?;
    // SQLite folds ASCII only; names are in every script.
    let name = name.to_lowercase();
    Ok(siblings
        .into_iter()
        .find(|(id, other)| Some(*id) != but && other.to_lowercase() == name)
        .map(|(id, _)| id))
}

fn check_name(name: &str) -> Result<FolderName, FolderProblem> {
    if name.trim().chars().count() > MAX_FOLDER_NAME_CHARS {
        return Err(FolderProblem::NameTooLong);
    }
    let name = FolderName::new(name);
    if name.as_str().is_empty() {
        Err(FolderProblem::NoName)
    } else {
        Ok(name)
    }
}

/// Makes a folder here, to be made on the server for step `step`.
pub(crate) fn create(
    db: Db<'_>,
    account: AccountId,
    parent: Option<FolderId>,
    name: &str,
    step: i64,
) -> Result<Result<i64, FolderProblem>, StoreError> {
    let name = match check_name(name) {
        Ok(name) => name,
        Err(problem) => return Ok(Err(problem)),
    };
    let account = account.to_string();
    let parent = match parent {
        Some(parent) => match folder(db, parent.raw())? {
            Some(parent) if parent.account == account => Some(parent.server_id),
            _ => return Ok(Err(FolderProblem::Gone)),
        },
        None => match top(db, &account)? {
            Some(Top(top)) => top,
            None => return Ok(Err(FolderProblem::NotReadYet)),
        },
    };
    if named(db, &account, parent.as_deref(), name.as_str(), None)?.is_some() {
        return Ok(Err(FolderProblem::NameTaken));
    }
    make(db, &account, parent.as_deref(), name.as_str(), step).map(Ok)
}

fn make(
    db: Db<'_>,
    account: &str,
    parent: Option<&str>,
    name: &str,
    step: i64,
) -> Result<i64, StoreError> {
    let next: i64 = db
        .first(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'folders'), 0) + 1",
            [],
            |row| row.get(0),
        )?
        .unwrap_or(1);
    let id: Option<i64> = db.first(
        "INSERT INTO folders (account_id, server_id, parent_server_id, name, role, unread_count, \
         total_count, is_hidden) VALUES (?1, ?2, ?3, ?4, 'regular', 0, 0, 0) RETURNING id",
        params![account, ServerId::provisional(next).as_str(), parent, name],
        |row| row.get(0),
    )?;
    let id = id.ok_or_else(|| db.invalid("folders", "id"))?;
    db.run(
        "INSERT INTO folder_changes (folder_id, step_id, created, server_name, server_parent, \
         server_hidden) VALUES (?1, ?2, 1, ?3, ?4, 0)",
        params![id, step, name, parent],
    )?;
    Ok(id)
}

/// The folder at the top of `account` called `name`, made when there is none; `None` before the
/// folder list has been read.
fn at_the_top(db: Db<'_>, account: &str, name: &str, step: i64) -> Result<Option<i64>, StoreError> {
    let Some(Top(top)) = top(db, account)? else {
        return Ok(None);
    };
    match named(db, account, top.as_deref(), name, None)? {
        Some(id) => Ok(Some(id)),
        None => make(db, account, top.as_deref(), name, step).map(Some),
    }
}

/// Where `account` archives.
pub(crate) fn archive(db: Db<'_>, account: &str, step: i64) -> Result<Option<i64>, StoreError> {
    match with_role(db, account, FolderRole::Archive)? {
        Some(id) => Ok(Some(id)),
        None => at_the_top(db, account, ARCHIVE, step),
    }
}

/// Where the snoozed messages of `account` wait, if there is such a folder.
pub(crate) fn snoozed_folder(db: Db<'_>, account: &str) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT folder_id FROM snoozed_folders WHERE account_id = ?1",
        [account],
        |row| row.get(0),
    )
}

/// The folder for snoozed messages of `account`, where it is ours and no folder of the user's that has its name: my-mail made it, or messages sleep
/// in it. `None` before the server has it.
pub(crate) fn own_snoozed_folder(
    db: Db<'_>,
    account: &str,
) -> Result<Option<ServerId>, StoreError> {
    let id: Option<String> = db.first(
        "SELECT f.server_id FROM snoozed_folders AS s JOIN folders AS f ON f.id = s.folder_id \
         WHERE s.account_id = ?1 AND (f.made_here = 1 OR EXISTS (SELECT 1 FROM snoozes AS z \
           JOIN messages AS m ON m.account_id = z.account_id AND m.server_id = z.server_id \
           WHERE z.account_id = ?1 AND m.folder_id = f.id))",
        [account],
        |row| row.get(0),
    )?;
    let id: Option<ServerId> = id
        .map(|id| id.parse())
        .transpose()
        .map_err(|_| db.invalid("folders", "server_id"))?;
    Ok(id.filter(|id| !id.is_provisional()))
}

/// Where the snoozed messages of `account` wait, also when it was made by another device and nothing was snoozed here yet.
pub(crate) fn snoozed_place(db: Db<'_>, account: &str) -> Result<Option<i64>, StoreError> {
    if let Some(id) = snoozed_folder(db, account)? {
        return Ok(Some(id));
    }
    match top(db, account)? {
        Some(Top(top)) => named(db, account, top.as_deref(), SNOOZED, None),
        None => Ok(None),
    }
}

/// As [`snoozed_folder`], made when there is none.
pub(crate) fn snoozed(db: Db<'_>, account: &str, step: i64) -> Result<Option<i64>, StoreError> {
    if let Some(id) = snoozed_folder(db, account)?
        && !is_in_trash(db, id)?
    {
        return Ok(Some(id));
    }
    let Some(id) = at_the_top(db, account, SNOOZED, step)? else {
        return Ok(None);
    };
    db.run(
        "INSERT INTO snoozed_folders (account_id, folder_id) VALUES (?1, ?2) \
         ON CONFLICT (account_id) DO UPDATE SET folder_id = excluded.folder_id",
        params![account, id],
    )?;
    Ok(Some(id))
}

/// Gives folder `known` a name and a parent, for step `step`.
fn place(db: Db<'_>, known: &Known, to: &Placed, step: i64) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO folder_changes (folder_id, step_id, server_name, server_parent, server_hidden) \
         SELECT id, ?2, name, parent_server_id, is_hidden FROM folders WHERE id = ?1 \
         ON CONFLICT (folder_id) DO UPDATE SET step_id = excluded.step_id, tries = 0, \
         retry_at = NULL, turn = NULL, held_until = NULL",
        params![known.id, step],
    )?;
    db.run(
        "UPDATE folders SET name = ?2, parent_server_id = ?3 WHERE id = ?1",
        params![known.id, to.name, to.parent],
    )?;
    settle(db, known.id)
}

/// Marks what of folder `id` still differs from the server, and forgets the change when nothing does.
fn settle(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE folder_changes AS c SET \
         renamed = (SELECT f.name IS NOT c.server_name FROM folders AS f WHERE f.id = c.folder_id), \
         moved = (SELECT f.parent_server_id IS NOT c.server_parent FROM folders AS f \
                  WHERE f.id = c.folder_id) WHERE c.folder_id = ?1",
        [id],
    )?;
    db.run(
        "DELETE FROM folder_changes WHERE folder_id = ?1 AND created = 0 AND renamed = 0 \
         AND moved = 0 AND forever = 0 AND unsure = 0",
        [id],
    )?;
    Ok(())
}

/// What becomes of a folder.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Rearranged<'a> {
    /// It gets this name.
    Named(&'a str),
    /// It goes into this folder; `None`: to the top.
    Into(Option<FolderId>),
}

/// Renames or moves folder `id`.
pub(crate) fn change(
    db: Db<'_>,
    id: FolderId,
    how: Rearranged<'_>,
    step: i64,
) -> Result<Result<Option<Other>, FolderProblem>, StoreError> {
    let Some(known) = folder(db, id.raw())? else {
        return Ok(Err(FolderProblem::Gone));
    };
    if known.role != role_to_column(FolderRole::Regular) {
        return Ok(Err(FolderProblem::Standard));
    }
    let mut to = known.placed.clone();
    match how {
        Rearranged::Named(name) => match check_name(name) {
            Ok(name) => name.as_str().clone_into(&mut to.name),
            Err(problem) => return Ok(Err(problem)),
        },
        Rearranged::Into(Some(parent)) => {
            if tree(db, known.id)?.contains(&parent.raw()) {
                return Ok(Err(FolderProblem::InsideItself));
            }
            to.parent = match folder(db, parent.raw())? {
                Some(parent) if parent.account == known.account => Some(parent.server_id),
                _ => return Ok(Err(FolderProblem::Gone)),
            };
        }
        Rearranged::Into(None) => {
            let Some(Top(top)) = top(db, &known.account)? else {
                return Ok(Err(FolderProblem::NotReadYet));
            };
            to.parent = top;
        }
    }
    if to == known.placed {
        return Ok(Ok(None));
    }
    let taken = named(
        db,
        &known.account,
        to.parent.as_deref(),
        &to.name,
        Some(known.id),
    )?;
    if taken.is_some() {
        return Ok(Err(FolderProblem::NameTaken));
    }
    place(db, &known, &to, step)?;
    Ok(Ok(Some(Other::Folder {
        folder: known.id,
        was: known.placed,
        became: to,
    })))
}

/// Moves folder `id` into Deleted Items. A name that is there already is no matter: the client gives it a
/// number on the server, and the answer says which.
pub(crate) fn delete(
    db: Db<'_>,
    id: FolderId,
    step: i64,
) -> Result<Result<Other, FolderProblem>, StoreError> {
    let Some(known) = folder(db, id.raw())? else {
        return Ok(Err(FolderProblem::Gone));
    };
    if known.role != role_to_column(FolderRole::Regular) {
        return Ok(Err(FolderProblem::Standard));
    }
    let trash = match with_role(db, &known.account, FolderRole::DeletedItems)? {
        Some(trash) => folder(db, trash)?,
        None => None,
    };
    let Some(trash) = trash else {
        return Ok(Err(FolderProblem::Gone));
    };
    let to = Placed {
        name: known.placed.name.clone(),
        parent: Some(trash.server_id),
    };
    place(db, &known, &to, step)?;
    Ok(Ok(Other::Folder {
        folder: known.id,
        was: known.placed,
        became: to,
    }))
}

/// Folder `id`, which lies in its bin by `way`, is to be deleted for good, once its messages are: it is not shown
/// any more.
pub(crate) fn delete_folder_forever(
    db: Db<'_>,
    id: i64,
    way: Option<&Way>,
    step: i64,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let Some(known) = folder(db, id)? else {
        return Ok(());
    };
    if known.role != role_to_column(FolderRole::Regular) {
        return Ok(());
    }
    touched.account(&known.account);
    if is_provisional(&known.server_id) && !is_sent(db, id)? {
        db.run("DELETE FROM folders WHERE id = ?1", [id])?;
        return Ok(());
    }
    db.run(
        "INSERT INTO folder_changes (folder_id, step_id, forever, bin, way, server_name, server_parent, \
         server_hidden) SELECT id, ?2, 1, ?3, ?4, name, parent_server_id, is_hidden FROM folders \
         WHERE id = ?1 ON CONFLICT (folder_id) DO UPDATE SET forever = 1, bin = excluded.bin, way = excluded.way, \
         step_id = excluded.step_id, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL",
        params![
            id,
            step,
            way.map_or(0, |way| way.bin),
            way.map(|way| &way.steps)
        ],
    )?;
    db.run("UPDATE folders SET is_hidden = 1 WHERE id = ?1", [id])?;
    Ok(())
}

pub(crate) fn is_provisional(server_id: &str) -> bool {
    server_id
        .parse::<ServerId>()
        .is_ok_and(|id| id.is_provisional())
}

/// Whether the creation of folder `id` was sent, so the server may have it.
fn is_sent(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM folder_changes WHERE folder_id = ?1 AND unsure = 1",
        [id],
    )
}

/// What became of a folder whose creation was undone.
pub(crate) enum Uncreated {
    /// It goes; when the server has it, to Deleted Items like this.
    Gone(Option<Other>),
    /// It stays, for this reason.
    Stays(FailureReason),
}

/// Takes back that folder `id` was created, after what the same step moved into it is back. One the
/// server never heard of just goes, and one the server made for us goes to Deleted Items. It stays when
/// anything is in it, and when it may have been there before: then it is not ours to take away.
pub(crate) fn uncreate(db: Db<'_>, id: i64, step: i64) -> Result<Uncreated, StoreError> {
    let Some(known) = folder(db, id)? else {
        return Ok(Uncreated::Gone(None));
    };
    let unheard_of = is_provisional(&known.server_id) && !is_sent(db, id)?;
    let ours = db.exists(
        "SELECT 1 FROM folders WHERE id = ?1 AND made_here = 1",
        [id],
    )?;
    if !unheard_of && !ours {
        return Ok(Uncreated::Stays(FailureReason::NotMadeHere));
    }
    let used = db.exists(
        "SELECT 1 FROM messages WHERE folder_id = ?1 UNION ALL \
         SELECT 1 FROM folders WHERE account_id = ?2 AND parent_server_id = ?3",
        params![id, known.account, known.server_id],
    )?;
    if used {
        return Ok(Uncreated::Stays(FailureReason::NotEmpty));
    }
    if unheard_of {
        db.run("DELETE FROM folders WHERE id = ?1", [id])?;
        return Ok(Uncreated::Gone(None));
    }
    let id = FolderId::from_raw(id).ok_or_else(|| db.invalid("folders", "id"))?;
    Ok(match delete(db, id, step)? {
        Ok(moved) => Uncreated::Gone(Some(moved)),
        // Without a Deleted Items there is no place for it.
        Err(_) => Uncreated::Stays(FailureReason::Refused),
    })
}

/// The server's word on a folder that is stored: what is shown is that, but for what the user
/// changed. Answers the name, parent and whether it is hidden to be shown.
pub(crate) fn heard(
    db: Db<'_>,
    id: i64,
    remote: &RemoteFolder,
) -> Result<(String, Option<String>, bool), StoreError> {
    let name = remote.name.as_str().to_owned();
    let parent = remote.parent.as_ref().map(|id| id.as_str().to_owned());
    let changing: Option<(bool, bool, bool)> = db.first(
        "UPDATE folder_changes SET server_name = ?2, server_parent = ?3, server_hidden = ?4 \
         WHERE folder_id = ?1 RETURNING renamed, moved, forever",
        params![id, name, parent, remote.hidden],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let Some((renamed, moved, forever)) = changing else {
        return Ok((name, parent, remote.hidden));
    };
    let shown = folder(db, id)?.map(|known| known.placed);
    let shown = shown.unwrap_or_else(|| Placed {
        name: name.clone(),
        parent: parent.clone(),
    });
    Ok((
        if renamed { shown.name } else { name },
        if moved { shown.parent } else { parent },
        forever || remote.hidden,
    ))
}

/// After [`heard`] was written: forgets what the server has by now.
pub(crate) fn heard_written(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    settle(db, id)
}

/// The folder made here that `remote`, which is new, is: the one of its name in its place.
pub(crate) fn adopt(
    db: Db<'_>,
    account: &str,
    remote: &RemoteFolder,
) -> Result<Option<i64>, StoreError> {
    let waiting = db.all(
        "SELECT f.id, f.server_id, c.server_name FROM folder_changes AS c \
         JOIN folders AS f ON f.id = c.folder_id \
         WHERE c.created = 1 AND f.account_id = ?1 AND c.server_parent IS ?2",
        params![account, remote.parent.as_ref().map(ServerId::as_str)],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let name = remote.name.as_str().to_lowercase();
    let Some((id, old, _)) = waiting
        .into_iter()
        .find(|(_, _, sent)| sent.to_lowercase() == name)
    else {
        return Ok(None);
    };
    become_real(db, account, id, &old, remote.server_id.as_str())?;
    Ok(Some(id))
}

/// Folder `id` has its real id now, and so have the folders in it.
fn become_real(
    db: Db<'_>,
    account: &str,
    id: i64,
    old: &str,
    real: &str,
) -> Result<(), StoreError> {
    db.run(
        "UPDATE folders SET server_id = ?2 WHERE id = ?1",
        params![id, real],
    )?;
    db.run(
        "UPDATE folder_changes SET created = 0, unsure = 0, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
         WHERE folder_id = ?1",
        [id],
    )?;
    db.run(
        "UPDATE folders SET parent_server_id = ?3 WHERE account_id = ?1 AND parent_server_id = ?2",
        [account, old, real],
    )?;
    db.run(
        "UPDATE folder_changes SET server_parent = ?3 WHERE server_parent = ?2 AND folder_id IN \
         (SELECT id FROM folders WHERE account_id = ?1)",
        [account, old, real],
    )?;
    roles::renamed(db, account, old, real)
}

/// Folders `gone` are about to be deleted here because the server has them no more. What only the user
/// put into them is somewhere else on the server: it goes back there, and the steps say why.
pub(crate) fn before_removal(
    db: Db<'_>,
    gone: &[i64],
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    for &folder in gone {
        let moved_in = db.all(
            "SELECT c.message_id, c.step_id FROM messages AS m \
             JOIN message_shadows AS s ON s.message_id = m.id \
             JOIN message_changes AS c ON c.message_id = m.id AND c.field = ?2 \
             WHERE m.folder_id = ?1 AND s.folder_id IS NOT NULL AND s.folder_id <> ?1",
            params![folder, Field::Place.column()],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )?;
        for (message, step) in moved_in {
            steps::refuse(
                db,
                message,
                Field::Place,
                step,
                FailureReason::FolderGone,
                None,
                now,
            )?;
            touched.message(db, message)?;
        }
        labels::keep_messages(db, folder, now, touched)?;
        // What the server had in it and the user took out: where it is now has to be asked.
        db.run(
            "UPDATE message_shadows SET folder_id = NULL, places = NULL, unsure = 1, looks = 0 WHERE folder_id = ?1",
            [folder],
        )?;
    }
    Ok(())
}

/// The server says that folder `server_id` is gone.
pub(crate) fn leaves(db: Db<'_>, account: &str, server_id: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE folders SET leaving = 1 WHERE account_id = ?1 AND server_id = ?2 AND leaving = 0",
        [account, server_id],
    )?;
    Ok(())
}

/// Whether the server said of every one of `folders` that it is gone. One it did not speak of may have been taken out of the others before.
pub(crate) fn all_leave(db: Db<'_>, folders: &[i64]) -> Result<bool, StoreError> {
    for &folder in folders {
        if !db.exists(
            "SELECT 1 FROM folders WHERE id = ?1 AND leaving > 0",
            [folder],
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The folders under the folder `server_id` of `account` that go with it when the server removes it,
/// it first. A folder the user moved in there is not one: it is taken back first.
pub(crate) fn going_with(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<Vec<i64>, StoreError> {
    let Some(id) = db.first(
        "SELECT id FROM folders WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
        |row| row.get::<_, i64>(0),
    )?
    else {
        return Ok(Vec::new());
    };
    // Each folder taken back can take others out of the tree with it.
    loop {
        let inside = tree(db, id)?;
        let mut moved_in = None;
        for &folder in &inside {
            let step: Option<i64> = db.first(
                "SELECT step_id FROM folder_changes WHERE folder_id = ?1 \
                 AND (moved = 1 OR created = 1)",
                [folder],
                |row| row.get(0),
            )?;
            if folder != id && step.is_some() {
                moved_in = Some(folder);
                break;
            }
        }
        match moved_in {
            Some(folder) => {
                refuse_messages_into(db, folder, now, touched)?;
                refuse_folder(db, folder, FailureReason::FolderGone, None)?;
            }
            None => return Ok(inside),
        }
    }
}

// ----- Folders on their way -----

/// What to do to a folder on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderWork {
    /// The folder.
    pub folder: FolderId,
    /// What to do.
    pub task: FolderTask,
    /// Whether it was sent before and no answer came: look first.
    pub unsure: bool,
}

/// Where a folder is to lie from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewParent {
    /// At the top of a mailbox that has no folder for that.
    Top,
    /// In this one.
    Folder(ServerId),
}

/// See [`FolderWork`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderTask {
    /// Make it. Doing it again is harmless: the name is taken then, and the folder list has it.
    Create {
        /// Where; `None`: at the top.
        parent: Option<ServerId>,
        /// Its name.
        name: FolderName,
    },
    /// Give it this name, this parent, or both.
    Change {
        /// The server's id of it.
        server_id: ServerId,
        /// The new name.
        name: Option<FolderName>,
        /// The new parent; `None`: it stays where it is.
        parent: Option<NewParent>,
        /// Whether that parent is Deleted Items, where a name that is taken gets a number.
        to_deleted_items: bool,
    },
    /// Delete it for good if it is empty and still lies in `bin`, at any depth.
    DeleteForever {
        /// The server's id of it.
        server_id: ServerId,
        /// The Deleted Items or Junk Email it lay in when the user was asked; `None`: it is not to be
        /// deleted any more.
        bin: Option<ServerId>,
    },
}

/// What became of a [`FolderWork`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderResult {
    /// The server has it so now.
    Now(RemoteFolder),
    /// Our request made it, so.
    Made(RemoteFolder),
    /// It was to be deleted for good, but was taken out of Deleted Items: it stays, so.
    MovedElsewhere(RemoteFolder),
    /// It is gone from the server.
    Gone,
    /// The server refused.
    Refused(FailureReason, Option<String>),
    /// The server failed; to be tried again later.
    Failing,
}

pub(crate) fn folder_work(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
) -> Result<Option<FolderWork>, StoreError> {
    // A folder in one that is not made yet waits for it. One to be deleted for good is first made and
    // moved as the user had it, and then waits for its messages and the folders in it, those that
    // are to be deleted as well as those the user took out.
    let waiting = folder_order::waiting(db, account)?
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let row = db.first(
        &format!("SELECT f.id, f.server_id, f.name, f.parent_server_id, c.created, c.renamed, c.moved, \
         c.unsure, c.server_name, c.server_parent, \
         c.bin, c.way, coalesce((SELECT p.role FROM folders AS p \
           WHERE p.account_id = f.account_id AND p.server_id = f.parent_server_id), '') \
         FROM folder_changes AS c JOIN folders AS f ON f.id = c.folder_id \
         WHERE f.account_id = ?1 AND f.leaving = 0 AND {} AND f.id NOT IN ({waiting}) AND (c.retry_at IS NULL OR c.retry_at <= ?2) \
         AND (c.created = 0 OR coalesce(c.server_parent, '') NOT LIKE 'my-mail:new:%') \
         AND (c.created = 1 OR c.moved = 0 OR coalesce(f.parent_server_id, '') \
              NOT LIKE 'my-mail:new:%') \
         AND (c.forever = 0 OR c.created = 1 OR c.renamed = 1 OR c.moved = 1 \
              OR (NOT EXISTS (SELECT 1 FROM message_deletions AS d \
                WHERE d.shown_in = f.id OR d.was_in = f.id) \
              AND NOT EXISTS (SELECT 1 FROM message_shadows AS s WHERE s.folder_id = f.id) \
              AND NOT EXISTS (SELECT 1 FROM folder_changes AS o JOIN folders AS i \
                ON i.id = o.folder_id WHERE i.account_id = f.account_id AND o.moved = 1 \
                AND o.server_parent = f.server_id) \
              AND NOT EXISTS (SELECT 1 FROM folders AS i JOIN folder_changes AS x \
                ON x.folder_id = i.id AND x.forever = 1 WHERE i.account_id = f.account_id \
                AND i.parent_server_id = f.server_id))) \
         ORDER BY c.step_id, c.created DESC, f.id LIMIT 1", turn.of("c", now)),
        params![account, now.unix_millis()],
        |row| {
            Ok((
                (row.get::<_, i64>(0)?, row.get::<_, String>(1)?),
                (row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?),
                (
                    row.get::<_, bool>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, bool>(6)?,
                    row.get::<_, bool>(7)?,
                ),
                (row.get::<_, String>(8)?, row.get::<_, Option<String>>(9)?),
                (
                    (
                        row.get::<_, Option<i64>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                    ),
                    row.get::<_, String>(12)?,
                ),
            ))
        },
    )?;
    let Some(((id, server_id), (name, parent), flags, first, (bin, parent_role))) = row else {
        return Ok(None);
    };
    let (created, renamed, moved, unsure) = flags;
    let parse = |id: String, column| {
        id.parse::<ServerId>()
            .map_err(|_| db.invalid("folders", column))
    };
    let task = if created {
        // Made as it was first asked for; whatever changed since is done afterwards.
        FolderTask::Create {
            parent: first
                .1
                .map(|id| parse(id, "parent_server_id"))
                .transpose()?,
            name: FolderName::new(&first.0),
        }
    } else if renamed || moved {
        FolderTask::Change {
            server_id: parse(server_id, "server_id")?,
            name: renamed.then(|| FolderName::new(&name)),
            parent: match parent {
                _ if !moved => None,
                Some(id) => Some(NewParent::Folder(parse(id, "parent_server_id")?)),
                None => Some(NewParent::Top),
            },
            to_deleted_items: parent_role == role_to_column(FolderRole::DeletedItems),
        }
    } else {
        // Taken out of its bin since the user said yes, it is not to be deleted, wherever it lies by now.
        let bin = match bin {
            (Some(bin), way) if lies_so(db, id, bin, way.as_deref())? => folder(db, bin)?,
            _ => None,
        };
        FolderTask::DeleteForever {
            server_id: parse(server_id, "server_id")?,
            bin: bin
                .map(|bin| parse(bin.server_id, "server_id"))
                .transpose()?,
        }
    };
    db.run(
        "UPDATE folder_changes SET unsure = 1, sent_at = ?2 WHERE folder_id = ?1",
        params![id, now.unix_millis()],
    )?;
    Ok(Some(FolderWork {
        folder: FolderId::from_raw(id).ok_or_else(|| db.invalid("folders", "id"))?,
        task,
        unsure,
    }))
}

/// The server answered that folder `id` is gone. Of others that are in it here it said nothing.
fn is_gone(
    db: Db<'_>,
    id: i64,
    known: &Known,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    leaves(db, &known.account, &known.server_id)?;
    let gone = going_with(db, &known.account, &known.server_id, now, touched)?;
    if !all_leave(db, &gone)? {
        // The next round of the folder list says which of them are still there; until then nothing is sent for it.
        db.run(
            "UPDATE folder_changes SET unsure = 0, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
             WHERE folder_id = ?1",
            [id],
        )?;
        return Ok(());
    }
    before_removal(db, &gone, now, touched)?;
    for folder in gone {
        db.run("DELETE FROM folders WHERE id = ?1", [folder])?;
    }
    Ok(())
}

pub(crate) fn folder_done(
    db: Db<'_>,
    folder_id: FolderId,
    result: FolderResult,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let id = folder_id.raw();
    let Some(known) = folder(db, id)? else {
        return Ok(());
    };
    touched.account(&known.account);
    pace::answered(db, &known.account)?;
    let made = matches!(result, FolderResult::Made(_));
    match result {
        FolderResult::Now(remote) | FolderResult::Made(remote) => {
            if is_provisional(&known.server_id) {
                let real = remote.server_id.as_str();
                // The folder list may have brought it before the answer did.
                let there = db.exists(
                    "SELECT 1 FROM folders WHERE account_id = ?1 AND server_id = ?2",
                    [known.account.as_str(), real],
                )?;
                if there {
                    return refuse_folder(db, id, FailureReason::NameTaken, None);
                }
                become_real(db, &known.account, id, &known.server_id, real)?;
            }
            if made {
                db.run(
                    "UPDATE folders SET made_here = 1 WHERE id = ?1 AND server_id = ?2",
                    params![id, remote.server_id.as_str()],
                )?;
            }
            let (name, parent, hidden) = heard(db, id, &remote)?;
            db.run(
                "UPDATE folders SET name = ?2, parent_server_id = ?3, is_hidden = ?4 WHERE id = ?1",
                params![id, name, parent, hidden],
            )?;
            db.run(
                "UPDATE folder_changes SET unsure = 0, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
                 WHERE folder_id = ?1",
                [id],
            )?;
            settle(db, id)?;
            // The answer to a move into Deleted Items was lost, and the folder is not there: it never
            // went, or somebody took it out again. It goes there (again), but no further.
            let still_moving: Option<bool> = db.first(
                "SELECT moved FROM folder_changes WHERE folder_id = ?1 AND forever = 1",
                [id],
                |row| row.get(0),
            )?;
            if still_moving == Some(true) {
                let inside = tree(db, id)?;
                super::deletions::call_off(db, &inside)?;
                for folder in inside {
                    db.run(
                        "UPDATE folder_changes SET bin = 0 WHERE folder_id = ?1 AND forever = 1",
                        [folder],
                    )?;
                }
            }
            Ok(())
        }
        FolderResult::MovedElsewhere(remote) => {
            let step: Option<i64> = db.first(
                "UPDATE folder_changes SET forever = 0, bin = NULL, unsure = 0, tries = 0, \
                 retry_at = NULL, turn = NULL, held_until = NULL WHERE folder_id = ?1 RETURNING step_id",
                [id],
                |row| row.get(0),
            )?;
            if let Some(step) = step {
                steps::fail(db, step, FailureReason::MovedElsewhere, None)?;
            }
            let (name, parent, hidden) = heard(db, id, &remote)?;
            db.run(
                "UPDATE folders SET name = ?2, parent_server_id = ?3, is_hidden = ?4 WHERE id = ?1",
                params![id, name, parent, hidden],
            )?;
            settle(db, id)
        }
        FolderResult::Gone => is_gone(db, id, &known, now, touched),
        FolderResult::Refused(reason, details) => {
            refuse_messages_into(db, id, now, touched)?;
            refuse_folder(db, id, reason, details.as_deref())
        }
        FolderResult::Failing => {
            let tries: Option<i64> = db.first(
                "UPDATE folder_changes SET tries = tries + 1 WHERE folder_id = ?1 RETURNING tries",
                [id],
                |row| row.get(0),
            )?;
            if let Some(retry_at) = super::queue::retry_at(tries.unwrap_or(1), now) {
                db.run(
                    "UPDATE folder_changes SET retry_at = ?2, turn = NULL, held_until = NULL WHERE folder_id = ?1",
                    params![id, retry_at.unix_millis()],
                )?;
                return Ok(());
            }
            refuse_messages_into(db, id, now, touched)?;
            refuse_folder(db, id, FailureReason::NoAnswer, None)
        }
    }
}

/// When folder `id` is not going to be made, what was moved into it goes back.
fn refuse_messages_into(
    db: Db<'_>,
    id: i64,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let created = db.exists(
        "SELECT 1 FROM folder_changes WHERE folder_id = ?1 AND created = 1",
        [id],
    )?;
    if created {
        before_removal(db, &tree(db, id)?, now, touched)?;
    }
    Ok(())
}

/// Folder `id` is a label from now on, and is about to be deleted here. What waits for the folder itself is said to be not done; one that is only being
/// made stays, and the server says no to it.
pub(crate) fn became_a_label(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let is_made = db.exists(
        "SELECT 1 FROM folder_changes WHERE folder_id = ?1 AND created = 1",
        [id],
    )?;
    if is_made {
        return Ok(());
    }
    refuse_folder(db, id, FailureReason::FolderGone, None)
}

/// Folder `id` goes back to what the server has, and the step says why. One the server does not
/// have goes away, when nothing is in it.
fn refuse_folder(
    db: Db<'_>,
    id: i64,
    reason: FailureReason,
    details: Option<&str>,
) -> Result<(), StoreError> {
    let row = db.first(
        "DELETE FROM folder_changes WHERE folder_id = ?1 \
         RETURNING step_id, created, server_name, server_parent, server_hidden",
        [id],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, bool>(4)?,
            ))
        },
    )?;
    let Some((step, created, name, parent, hidden)) = row else {
        return Ok(());
    };
    steps::fail(db, step, reason, details)?;
    if created {
        // The folders made in it can not be made either.
        let inside = tree(db, id)?;
        for child in inside.into_iter().skip(1) {
            refuse_folder(db, child, FailureReason::FolderGone, None)?;
        }
        db.run("DELETE FROM folders WHERE id = ?1", [id])?;
    } else {
        db.run(
            "UPDATE folders SET name = ?2, parent_server_id = ?3, is_hidden = ?4 WHERE id = ?1",
            params![id, name, parent, hidden],
        )?;
    }
    Ok(())
}

// ----- Categories -----

/// A category of an account's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedCategory {
    /// Its number, by which its list is opened ([`ListScope::Label`](my_mail_model::ListScope::Label)). It stays when it gets another name.
    pub id: LabelId,
    /// Its name.
    pub name: CategoryName,
    /// Its colour.
    pub colour: CategoryColour,
    /// How many messages here have it.
    pub messages: u32,
    /// How many of its list are unread: what is in the bin or is junk is not among them.
    pub unread: u32,
    /// Whether the folder pane shows it, where it shows labels.
    pub shown: bool,
}

/// A category as the server has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCategory {
    /// The server's id.
    pub server_id: ServerId,
    /// Its name.
    pub name: CategoryName,
    /// Its colour.
    pub colour: CategoryColour,
}

fn colour(db: Db<'_>, column: Option<u8>) -> Result<CategoryColour, StoreError> {
    column.map_or(Ok(CategoryColour::NONE), |number| {
        CategoryColour::preset(number).ok_or_else(|| db.invalid("categories", "colour"))
    })
}

pub(crate) fn categories(db: Db<'_>, account: &str) -> Result<Vec<ListedCategory>, StoreError> {
    let rows = db.all(
        "SELECT c.name, c.colour, (SELECT count(*) FROM message_categories AS x \
         WHERE x.account_id = c.account_id AND x.name_key = c.name_key), l.id, l.shown, c.name_key \
         FROM categories AS c JOIN labels AS l ON l.account_id = c.account_id AND l.name_key = c.name_key \
         WHERE c.account_id = ?1 AND c.wanted = 1 ORDER BY c.name_key",
        [account],
        |row| {
            Ok((
                (row.get::<_, String>(0)?, row.get::<_, Option<u8>>(1)?),
                row.get(2)?,
                (row.get::<_, i64>(3)?, row.get(4)?),
                row.get::<_, String>(5)?,
            ))
        },
    )?;
    let unread = crate::labels::unread(db, account)?;
    rows.into_iter()
        .map(|((name, number), messages, (id, shown), key)| {
            Ok(ListedCategory {
                id: LabelId::from_raw(id).ok_or_else(|| db.invalid("labels", "id"))?,
                unread: unread.get(&key).copied().unwrap_or_default(),
                shown,
                name: CategoryName::new(&name).ok_or_else(|| db.invalid("categories", "name"))?,
                colour: colour(db, number)?,
                messages,
            })
        })
        .collect()
}

fn category(db: Db<'_>, account: &str, key: &str) -> Result<Option<Coloured>, StoreError> {
    db.first(
        "SELECT name, colour FROM categories WHERE account_id = ?1 AND name_key = ?2 AND wanted = 1",
        [account, key],
        |row| {
            Ok(Coloured {
                name: row.get(0)?,
                colour: row.get(1)?,
            })
        },
    )
}

/// Makes category `key` of `account` what it is to be (`None`: not on the list) for step `step`.
/// `None` when it is so already.
pub(crate) fn set_category(
    db: Db<'_>,
    account: &str,
    key: &str,
    to: Option<Coloured>,
    step: i64,
) -> Result<Option<Other>, StoreError> {
    let was = category(db, account, key)?;
    if was == to {
        return Ok(None);
    }
    match &to {
        Some(to) => db.run(
            "INSERT INTO categories (account_id, name_key, name, wanted, colour, step_id) \
             VALUES (?1, ?2, ?3, 1, ?4, ?5) ON CONFLICT DO UPDATE SET wanted = 1, \
             name = CASE WHEN server_id IS NULL THEN excluded.name ELSE name END, \
             colour = excluded.colour, step_id = excluded.step_id, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL",
            params![account, key, to.name, to.colour, step],
        )?,
        None => db.run(
            "UPDATE categories SET wanted = 0, step_id = ?3, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
             WHERE account_id = ?1 AND name_key = ?2",
            params![account, key, step],
        )?,
    };
    settle_category(db, account, key)?;
    Ok(Some(Other::Category {
        account: account.to_owned(),
        was,
        became: to,
    }))
}

/// Forgets what the server has already. While it is not known whether it has it, nothing is.
fn settle_category(db: Db<'_>, account: &str, key: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE categories SET step_id = NULL WHERE account_id = ?1 AND name_key = ?2 \
         AND unsure = 0 AND wanted = 1 AND server_id IS NOT NULL AND colour IS server_colour",
        [account, key],
    )?;
    db.run(
        "DELETE FROM categories WHERE account_id = ?1 AND name_key = ?2 AND unsure = 0 \
         AND wanted = 0 AND server_id IS NULL",
        [account, key],
    )?;
    Ok(())
}

/// The account's whole list as the server has it now. Answers whether what is shown changed.
///
/// A mail server has labels and says nothing of their colours: there the colours are my-mail's own, and a list changes none of them.
pub(crate) fn heard_categories(
    db: Db<'_>,
    account: &str,
    list: &[RemoteCategory],
) -> Result<bool, StoreError> {
    pace::heard_categories(db, account)?;
    let before = categories(db, account)?;
    let messages = relabel::heard(db, account, list)?;
    let has_colours = !db.exists(
        "SELECT 1 FROM accounts WHERE id = ?1 AND access = ?2",
        [account, MailAccess::Imap.as_str()],
    )?;
    let mut keys = Vec::with_capacity(list.len());
    for remote in list {
        let key = remote.name.key();
        db.run(
            "INSERT INTO categories (account_id, name_key, name, wanted, colour, server_id, \
             server_colour) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?4) ON CONFLICT DO UPDATE SET \
             name = excluded.name, server_id = excluded.server_id, \
             server_colour = CASE WHEN ?6 THEN excluded.server_colour WHEN step_id IS NULL THEN colour ELSE server_colour END, \
             colour = CASE WHEN ?6 AND step_id IS NULL THEN excluded.colour ELSE colour END",
            params![
                account,
                key,
                remote.name.as_str(),
                remote.colour.number(),
                remote.server_id.as_str(),
                has_colours
            ],
        )?;
        keys.push(key);
    }
    let stored = db.all(
        "SELECT name_key FROM categories WHERE account_id = ?1",
        [account],
        |row| row.get::<_, String>(0),
    )?;
    for key in stored {
        if !keys.contains(&key) {
            db.run(
                "DELETE FROM categories WHERE account_id = ?1 AND name_key = ?2 AND step_id IS NULL",
                [account, &key],
            )?;
            // One that is only coloured anew was deleted elsewhere: that is the newer word.
            let known = db.run(
                "DELETE FROM categories WHERE account_id = ?1 AND name_key = ?2 \
                 AND server_id IS NOT NULL AND wanted = 1",
                [account, &key],
            )?;
            if known == 0 {
                db.run(
                    "UPDATE categories SET server_id = NULL, server_colour = NULL \
                     WHERE account_id = ?1 AND name_key = ?2",
                    [account, &key],
                )?;
            }
        }
        db.run(
            "UPDATE categories SET unsure = 0 WHERE account_id = ?1 AND name_key = ?2",
            [account, &key],
        )?;
        settle_category(db, account, &key)?;
    }
    crate::labels::tidy(db, account)?;
    Ok(!messages.is_empty() || categories(db, account)? != before)
}

/// What to do to the list on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryWork {
    /// Which.
    pub name: CategoryName,
    /// What.
    pub task: CategoryTask,
}

/// See [`CategoryWork`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryTask {
    /// It was sent before and no answer came: read the list first.
    ReadList,
    /// Add it with this colour.
    Create(CategoryColour),
    /// Give the one with this id this colour.
    Recolour(ServerId, CategoryColour),
    /// Take the one with this id off.
    Delete(ServerId),
}

pub(crate) fn category_work(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
) -> Result<Option<CategoryWork>, StoreError> {
    let row = db.first(
        &format!("SELECT name, name_key, wanted, colour, server_id, unsure FROM categories AS c \
         WHERE account_id = ?1 AND step_id IS NOT NULL AND {} AND (retry_at IS NULL OR retry_at <= ?2) \
         ORDER BY step_id, name_key LIMIT 1", turn.of("c", now)),
        params![account, now.unix_millis()],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, Option<u8>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, bool>(5)?,
            ))
        },
    )?;
    let Some((name, key, wanted, number, server_id, unsure)) = row else {
        return Ok(None);
    };
    let server_id = server_id
        .map(|id| id.parse::<ServerId>())
        .transpose()
        .map_err(|_| db.invalid("categories", "server_id"))?;
    let task = match (unsure, wanted, server_id) {
        (true, ..) | (_, false, None) => CategoryTask::ReadList,
        (_, true, None) => CategoryTask::Create(colour(db, number)?),
        (_, true, Some(id)) => CategoryTask::Recolour(id, colour(db, number)?),
        (_, false, Some(id)) => CategoryTask::Delete(id),
    };
    db.run(
        "UPDATE categories SET unsure = 1 WHERE account_id = ?1 AND name_key = ?2",
        [account, &key],
    )?;
    Ok(Some(CategoryWork {
        name: CategoryName::new(&name).ok_or_else(|| db.invalid("categories", "name"))?,
        task,
    }))
}

/// What became of a [`CategoryWork`]; a list that was read goes to
/// [`Store::set_categories`](crate::Store::set_categories) instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryResult {
    /// The server has it so now.
    Now(RemoteCategory),
    /// It is not on the server's list.
    Gone,
    /// The server refused.
    Refused(FailureReason, Option<String>),
    /// The server failed; to be tried again later.
    Failing,
}

pub(crate) fn category_done(
    db: Db<'_>,
    account: &str,
    name: &CategoryName,
    result: CategoryResult,
    now: Timestamp,
) -> Result<(), StoreError> {
    pace::answered(db, account)?;
    let key = name.key();
    let (reason, details) = match result {
        CategoryResult::Now(remote) => {
            db.run(
                "UPDATE categories SET server_id = ?3, server_colour = ?4, unsure = 0, tries = 0, \
                 retry_at = NULL, turn = NULL, held_until = NULL WHERE account_id = ?1 AND name_key = ?2",
                params![
                    account,
                    key,
                    remote.server_id.as_str(),
                    remote.colour.number()
                ],
            )?;
            return settle_category(db, account, &key);
        }
        CategoryResult::Gone => {
            // Deleted, or gone before it could be coloured.
            db.run(
                "UPDATE categories SET wanted = 0, server_id = NULL, server_colour = NULL, \
                 unsure = 0 WHERE account_id = ?1 AND name_key = ?2",
                [account, &key],
            )?;
            relabel::gone(db, account, &key)?;
            return settle_category(db, account, &key);
        }
        CategoryResult::Failing => {
            let tries: Option<i64> = db.first(
                "UPDATE categories SET tries = tries + 1 WHERE account_id = ?1 AND name_key = ?2 \
                 RETURNING tries",
                [account, &key],
                |row| row.get(0),
            )?;
            if let Some(retry_at) = super::queue::retry_at(tries.unwrap_or(1), now) {
                db.run(
                    "UPDATE categories SET retry_at = ?3, turn = NULL, held_until = NULL WHERE account_id = ?1 AND name_key = ?2",
                    params![account, key, retry_at.unix_millis()],
                )?;
                return Ok(());
            }
            (FailureReason::NoAnswer, None)
        }
        CategoryResult::Refused(reason, details) => (reason, details),
    };
    let step: Option<Option<i64>> = db.first(
        "SELECT step_id FROM categories WHERE account_id = ?1 AND name_key = ?2",
        [account, &key],
        |row| row.get(0),
    )?;
    if let Some(step) = step.flatten() {
        steps::fail(db, step, reason, details.as_deref())?;
    }
    db.run(
        "UPDATE categories SET unsure = 0, step_id = NULL, wanted = server_id IS NOT NULL, \
         colour = server_colour, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
         WHERE account_id = ?1 AND name_key = ?2",
        [account, &key],
    )?;
    settle_category(db, account, &key)
}

// ----- Senders -----

/// Where a sender's mail is to go from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderWork {
    /// The sender.
    pub sender: Mailbox,
    /// Focused or Other; `None` to let the mailbox decide again.
    pub wanted: Option<Classification>,
    /// Whether what the server has for the sender must be read first, so that it can be put back.
    pub look_first: bool,
}

/// What became of a [`SenderWork`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SenderResult {
    /// The server has this for the sender (`None`: nothing); it was only looked up.
    Had(Option<Classification>),
    /// The server has what was wanted.
    Done,
    /// The server refused.
    Refused(FailureReason, Option<String>),
    /// The server failed; to be tried again later.
    Failing,
}

/// Always puts the mail of the sender with `address` there (a `classification` column), for step
/// `step`; `None` gives back what was before the user said anything.
pub(crate) fn set_sender(
    db: Db<'_>,
    account: &str,
    address: &str,
    name: &str,
    to: Option<i64>,
    step: i64,
) -> Result<Option<Other>, StoreError> {
    let key = address_key(address);
    let row: Option<(String, Option<i64>, bool, Option<i64>)> = db.first(
        "SELECT address_key, wanted, known, original FROM sender_rules WHERE account_id = ?1 AND address_key(address_key) = ?2",
        [account, &key],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    // An older row has the address as it was written.
    let (key, row) = match row {
        Some((kept, wanted, known, original)) => (kept, Some((wanted, known, original))),
        None => (key, None),
    };
    let was = row.and_then(|(wanted, ..)| wanted);
    let known = row.is_some_and(|(_, known, _)| known);
    let to = to.or_else(|| row.and_then(|(.., original)| original));
    if row.is_some() && was == to {
        return Ok(None);
    }
    if to.is_none() && !known {
        // The server never heard of it.
        db.run(
            "DELETE FROM sender_rules WHERE account_id = ?1 AND address_key = ?2",
            [account, &key],
        )?;
    } else {
        db.run(
            "INSERT INTO sender_rules (account_id, address_key, address, name, wanted, step_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO UPDATE SET wanted = excluded.wanted, \
             step_id = excluded.step_id, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL",
            params![account, key, address, name, to, step],
        )?;
    }
    Ok(Some(Other::Sender {
        account: account.to_owned(),
        address: address.to_owned(),
        was,
        became: to,
    }))
}

pub(crate) fn sender_work(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
    turn: Turn,
) -> Result<Option<SenderWork>, StoreError> {
    let row = db.first(
        &format!(
            "SELECT address, name, wanted, known FROM sender_rules AS r WHERE account_id = ?1 \
         AND step_id IS NOT NULL AND {} AND (retry_at IS NULL OR retry_at <= ?2) \
         ORDER BY step_id, address_key LIMIT 1",
            turn.of("r", now)
        ),
        params![account, now.unix_millis()],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, bool>(3)?,
            ))
        },
    )?;
    row.map(|(address, name, wanted, known)| {
        Ok(SenderWork {
            sender: Mailbox {
                name: my_mail_model::DisplayName::new(&name),
                address: my_mail_model::ClaimedAddress::new(&address),
            },
            wanted: wanted
                .map(|column| {
                    Value::classification(column)
                        .ok_or_else(|| db.invalid("sender_rules", "wanted"))
                })
                .transpose()?,
            look_first: !known,
        })
    })
    .transpose()
}

pub(crate) fn sender_done(
    db: Db<'_>,
    account: &str,
    work: &SenderWork,
    result: SenderResult,
    now: Timestamp,
) -> Result<(), StoreError> {
    pace::answered(db, account)?;
    let key = work.sender.address.key();
    let column = |to: Option<Classification>| {
        to.map(|to| match to {
            Classification::Focused => 0_i64,
            Classification::Other => 1,
        })
    };
    let (reason, details) = match result {
        SenderResult::Had(had) => {
            db.run(
                "UPDATE sender_rules SET known = 1, original = ?3 \
                 WHERE account_id = ?1 AND address_key(address_key) = ?2",
                params![account, key, column(had)],
            )?;
            return Ok(());
        }
        SenderResult::Done => {
            // Unless the user changed it again meanwhile.
            db.run(
                "UPDATE sender_rules SET step_id = NULL, tries = 0, retry_at = NULL, turn = NULL, held_until = NULL \
                 WHERE account_id = ?1 AND address_key(address_key) = ?2 AND wanted IS ?3",
                params![account, key, column(work.wanted)],
            )?;
            return Ok(());
        }
        SenderResult::Failing => {
            let tries: Option<i64> = db.first(
                "UPDATE sender_rules SET tries = tries + 1 \
                 WHERE account_id = ?1 AND address_key(address_key) = ?2 RETURNING tries",
                [account, &key],
                |row| row.get(0),
            )?;
            if let Some(retry_at) = super::queue::retry_at(tries.unwrap_or(1), now) {
                db.run(
                    "UPDATE sender_rules SET retry_at = ?3, turn = NULL, held_until = NULL \
                     WHERE account_id = ?1 AND address_key(address_key) = ?2",
                    params![account, key, retry_at.unix_millis()],
                )?;
                return Ok(());
            }
            (FailureReason::NoAnswer, None)
        }
        SenderResult::Refused(reason, details) => (reason, details),
    };
    let step: Option<Option<i64>> = db.first(
        "DELETE FROM sender_rules WHERE account_id = ?1 AND address_key(address_key) = ?2 RETURNING step_id",
        [account, &key],
        |row| row.get(0),
    )?;
    if let Some(step) = step.flatten() {
        steps::fail(db, step, reason, details.as_deref())?;
    }
    Ok(())
}

// ----- Undo -----

/// Takes back what a step did besides messages, for step `step`, as far as it still is as it became.
pub(crate) fn take_back(
    db: Db<'_>,
    other: &Other,
    step: i64,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    match other {
        // `undo` does these last, each as a step of its own.
        Other::Created { .. } => Ok(()),
        Other::Folder {
            folder: id,
            was,
            became,
        } => {
            let Some(known) = folder(db, *id)? else {
                return steps::fail(db, step, FailureReason::FolderGone, None);
            };
            // In Deleted Items the server may have given it a number.
            if known.placed.parent != became.parent
                || (known.placed.name != became.name && was.parent == became.parent)
            {
                return Ok(());
            }
            touched.account(&known.account);
            let parent_there = top(db, &known.account)?.is_some_and(|Top(top)| top == was.parent)
                || match &was.parent {
                    Some(parent) => db.exists(
                        "SELECT 1 FROM folders WHERE account_id = ?1 AND server_id = ?2",
                        [&known.account, parent],
                    )?,
                    None => true,
                };
            if !parent_there {
                return steps::fail(db, step, FailureReason::FolderGone, None);
            }
            let taken = named(
                db,
                &known.account,
                was.parent.as_deref(),
                &was.name,
                Some(*id),
            )?;
            if taken.is_some() {
                return steps::fail(db, step, FailureReason::NameTaken, None);
            }
            place(db, &known, was, step)
        }
        Other::Category {
            account,
            was,
            became,
        } => {
            let Some(name) = became.as_ref().or(was.as_ref()) else {
                return Ok(());
            };
            let key = name.name.to_lowercase();
            if category(db, account, &key)? == *became {
                set_category(db, account, &key, was.clone(), step)?;
                touched.account(account);
            }
            Ok(())
        }
        Other::Sender {
            account,
            address,
            was,
            ..
        } => {
            set_sender(db, account, address, "", *was, step)?;
            touched.account(account);
            Ok(())
        }
    }
}

/// Does again what a step did besides messages, after it failed. What cannot be done any more is
/// left out.
pub(crate) fn redo(
    db: Db<'_>,
    other: &Other,
    step: i64,
    touched: &mut Touched,
) -> Result<Option<Other>, StoreError> {
    match other {
        Other::Created { .. } => Ok(None),
        Other::Folder {
            folder: id, became, ..
        } => {
            let Some(known) = folder(db, *id)? else {
                return Ok(None);
            };
            if known.placed == *became {
                return Ok(None);
            }
            touched.account(&known.account);
            place(db, &known, became, step)?;
            Ok(Some(Other::Folder {
                folder: *id,
                was: known.placed,
                became: became.clone(),
            }))
        }
        Other::Category {
            account,
            was,
            became,
        } => {
            let Some(name) = became.as_ref().or(was.as_ref()) else {
                return Ok(None);
            };
            touched.account(account);
            let key = name.name.to_lowercase();
            set_category(db, account, &key, became.clone(), step)
        }
        Other::Sender {
            account,
            address,
            became,
            ..
        } => {
            touched.account(account);
            set_sender(db, account, address, "", *became, step)
        }
    }
}

/// The senders of the messages step `step` moved under Focused or Other: account, address and name.
pub(crate) fn senders_of(
    db: Db<'_>,
    step: i64,
    limit: usize,
) -> Result<Vec<(String, String, String)>, StoreError> {
    db.all(
        "SELECT m.account_id, m.from_address, max(m.from_name) FROM step_changes AS c \
         JOIN messages AS m ON m.id = c.message_id \
         WHERE c.step_id = ?1 AND c.field = ?2 AND m.from_address <> '' \
         GROUP BY m.account_id, address_key(m.from_address) ORDER BY 1, 2 LIMIT ?3",
        params![
            step,
            Field::Focus.column(),
            i64::try_from(limit).unwrap_or(i64::MAX)
        ],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
}
