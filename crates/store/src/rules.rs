//! Rules for new mail: what the user wants of them, what the server said of them last, and the messages that wait for those that run on
//! this computer (`target/plans/rules-core.md`, ARCHITECTURE §9.11).
//!
//! - **What has to be sent is not kept but worked out**, from what the user wants and what the server said ([`next`]). So nothing is asked for
//!   twice, and to take something back is one more wish.
//! - **A message has its turn once.** The page that brings a new message into the Inbox notes it in the same transaction ([`note_new`]);
//!   the changes the rules make, the end of the waiting and a mark that outlives the message are one transaction too ([`did`]). The mark is
//!   the server's id where ids stay, and else what the message is known by, so a folder that is numbered anew brings nothing back, nor does a
//!   message that somebody moves into the Inbox again.
//! - **Old mail is left alone**: a rule looks at what was received since it was made or switched on, by the server's times.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use my_mail_model::{
    AccountId, CategoryName, FlagStatus, Folder, FolderId, FolderName, FolderRole, Importance,
    MailAction, Mailbox, MeetingMessage, MessageId, Rule, RuleAction, RuleFolder, RuleId, RuleLock,
    ServerId, Subject, Timestamp, rule_text,
};
use rusqlite::params;
use sha2::{Digest, Sha256};

use crate::actions::{Acted, Touched, organise, rule_step};
use crate::db::Db;
use crate::{Store, StoreError, folders, messages};

pub(crate) const SCHEMA: &str = "CREATE TABLE rules (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id   TEXT    NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
        at_server    INTEGER NOT NULL CHECK (at_server IN (0, 1)),
        place        INTEGER NOT NULL,
        name         TEXT    NOT NULL,
        rule         TEXT    NOT NULL,
        is_on        INTEGER NOT NULL CHECK (is_on IN (0, 1)),
        since        INTEGER NOT NULL DEFAULT 0,
        version      INTEGER NOT NULL DEFAULT 0,
        server_id    TEXT    CHECK (length(server_id) BETWEEN 1 AND 1024),
        said         TEXT,
        said_on      INTEGER CHECK (said_on IN (0, 1)),
        is_broken    INTEGER NOT NULL DEFAULT 0 CHECK (is_broken IN (0, 1)),
        lock         INTEGER CHECK (lock BETWEEN 0 AND 3),
        to_write     INTEGER NOT NULL DEFAULT 0 CHECK (to_write IN (0, 1)),
        before       TEXT,
        problem      TEXT,
        held_until   INTEGER,
        CHECK ((server_id IS NULL) = (said IS NULL) AND (server_id IS NULL) = (said_on IS NULL)),
        CHECK (server_id IS NULL OR before IS NULL)
    ) STRICT;
    CREATE UNIQUE INDEX rules_by_server ON rules (account_id, server_id) WHERE server_id IS NOT NULL;
    CREATE INDEX rules_by_place ON rules (account_id, at_server, place);
    CREATE TABLE rule_accounts (
        account_id   TEXT    NOT NULL PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
        read_at      INTEGER,
        is_warned    INTEGER NOT NULL DEFAULT 0 CHECK (is_warned IN (0, 1)),
        to_order     INTEGER NOT NULL DEFAULT 0 CHECK (to_order IN (0, 1))
    ) STRICT;
    CREATE TABLE rule_mail (
        message_id   INTEGER PRIMARY KEY REFERENCES messages (id) ON DELETE CASCADE,
        tries        INTEGER NOT NULL DEFAULT 0 CHECK (tries >= 0),
        retry_at     INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE rule_marks (
        account_id   TEXT    NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
        mark         BLOB    NOT NULL CHECK (length(mark) = 16),
        marked_at    INTEGER NOT NULL,
        PRIMARY KEY (account_id, mark)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX rule_marks_by_age ON rule_marks (marked_at);
    CREATE TABLE rule_steps (
        step_id      INTEGER PRIMARY KEY REFERENCES action_steps (id) ON DELETE CASCADE,
        rule_id      INTEGER NOT NULL REFERENCES rules (id) ON DELETE CASCADE
    ) STRICT;
    CREATE INDEX rule_steps_by_rule ON rule_steps (rule_id);";

/// How long a mark is kept. No server that numbers a folder anew brings mail of last year as new, as a rule looks at what was received
/// since it was made.
const MARKS_KEPT_DAYS: i64 = 400;
const DAY: i64 = 86_400_000;
/// Mail does not always come in the order it was received in: what is this much older than the newest is looked at too.
const GRACE: i64 = 10 * 60_000;
/// What a folder's id begins with as long as the server has not made it.
const PROVISIONAL: &str = "my-mail:new:";

/// A rule as the server has it. `Debug` shows neither its name nor what or whom it is about.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerRule {
    /// The server's id.
    pub id: String,
    /// Its name; empty where rules have none.
    pub name: String,
    /// What it says, as far as a [`Rule`] can say it. All of it, unless it is locked.
    pub rule: Rule<ServerId>,
    /// Why it cannot be changed here.
    pub lock: Option<RuleLock>,
    /// Everything it says, as a text to compare with later.
    pub said: String,
    /// Whether it is on.
    pub is_on: bool,
    /// The server says that something is wrong with it, or its folder is gone: it is not run.
    pub is_broken: bool,
    /// The folder it moves or copies mail to is not there any more.
    pub is_folder_gone: bool,
}

impl fmt::Debug for ServerRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerRule")
            .field("id", &self.id)
            .field("rule", &self.rule)
            .field("lock", &self.lock)
            .field("is_on", &self.is_on)
            .field("is_broken", &self.is_broken)
            .finish_non_exhaustive()
    }
}

/// What is wrong with a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleProblem {
    /// The server did not take it.
    Refused,
    /// Its folder is gone, so mail stays in the Inbox.
    FolderGone,
    /// It was changed elsewhere at the same time. What is shown is what the server has.
    ChangedElsewhere,
    /// The server made something else of it, which is what is shown.
    TakenDifferently,
    /// A change it made to a message was refused.
    ChangeRefused,
    /// The text of a message could not be read, so it was not looked at.
    TextUnread,
    /// Its folder was deleted and lies in the bin, and the server goes on putting mail there: only a change of the rule ends that. A rule of
    /// this computer has [`Self::FolderGone`] then, and does nothing.
    FolderInBin,
}

impl RuleProblem {
    const NAMES: [(Self, &str); 7] = [
        (Self::Refused, "refused"),
        (Self::FolderGone, "folder_gone"),
        (Self::ChangedElsewhere, "changed_elsewhere"),
        (Self::TakenDifferently, "taken_differently"),
        (Self::ChangeRefused, "change_refused"),
        (Self::TextUnread, "text_unread"),
        (Self::FolderInBin, "folder_in_bin"),
    ];

    fn column(self) -> &'static str {
        let known = Self::NAMES.iter().find(|(problem, _)| *problem == self);
        known.map_or("refused", |(_, name)| name)
    }

    fn read(name: &str) -> Self {
        let known = Self::NAMES.iter().find(|(_, known)| *known == name);
        known.map_or(Self::Refused, |(problem, _)| *problem)
    }

    /// Whether nothing of the rule is sent until the user says something.
    const fn stops_sending(self) -> bool {
        matches!(self, Self::Refused | Self::FolderGone)
    }
}

/// A rule that is kept here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptRule {
    /// Our id.
    pub id: RuleId,
    /// Its account.
    pub account: AccountId,
    /// It runs at the server; else on this computer.
    pub at_server: bool,
    /// What it says; of a locked one the part that can be said.
    pub rule: Rule<RuleFolder>,
    /// Why it cannot be changed here.
    pub lock: Option<RuleLock>,
    /// Whether it is on, as the user wants it.
    pub is_on: bool,
    /// The server has it as it is here.
    pub is_sent: bool,
    /// What is wrong with it.
    pub problem: Option<RuleProblem>,
    /// Mail that was received before this is left alone by a rule here.
    pub since: Timestamp,
    /// Another number whenever it says something else: what was seen at one number is not written over another.
    pub version: i64,
}

impl KeptRule {
    /// Its folder is gone or in the bin.
    #[must_use]
    pub const fn is_folder_gone(&self) -> bool {
        matches!(
            self.problem,
            Some(RuleProblem::FolderGone | RuleProblem::FolderInBin)
        )
    }

    /// The rule as it is now, to be compared when something is done in its name.
    #[must_use]
    pub const fn stamp(&self) -> RuleStamp {
        RuleStamp {
            id: self.id,
            version: self.version,
            since: self.since,
            is_folder_gone: self.is_folder_gone(),
        }
    }
}

/// A rule at one moment. Two that are equal say and do the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleStamp {
    id: RuleId,
    version: i64,
    since: Timestamp,
    is_folder_gone: bool,
}

/// What became of keeping a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleSaved {
    /// It is kept.
    Kept(RuleId),
    /// Not kept: the rule says something else by now than the user saw, which is said at it.
    ChangedElsewhere,
    /// Not kept: there is no such rule any more, or it cannot be changed here.
    Gone,
}

/// What is known of the rules of an account besides the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuleAccount {
    /// When the server's were read last.
    pub read_at: Option<Timestamp>,
    /// The user was told what changing rules at Microsoft can do, and went on.
    pub is_warned: bool,
}

/// Something to ask of a server. `version` comes back with the answer: what the user changed since stays to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleWork {
    /// Make it.
    Create {
        /// Which one.
        id: RuleId,
        /// See the type.
        version: i64,
        /// What it says.
        rule: Rule<ServerId>,
        /// The ids there were before it was asked for the first time ([`Store::rule_begins`]). `None`: it never was.
        before: Option<Vec<String>>,
    },
    /// Make it say this.
    Change {
        /// Which one.
        id: RuleId,
        /// See the type.
        version: i64,
        /// The server's id.
        server: String,
        /// What it said when it was seen last.
        seen: String,
        /// What it is to say.
        rule: Rule<ServerId>,
    },
    /// Switch it.
    Switch {
        /// Which one.
        id: RuleId,
        /// See the type.
        version: i64,
        /// The server's id.
        server: String,
        /// What it said when it was seen last.
        seen: String,
        /// On or off.
        is_on: bool,
    },
    /// Delete it at the server.
    Delete {
        /// Which one.
        id: RuleId,
        /// See the type.
        version: i64,
        /// The server's id.
        server: String,
        /// What it said when it was seen last.
        seen: String,
        /// Whether it was on then, where it goes on running on this computer.
        seen_on: Option<bool>,
    },
    /// Put them in this order.
    Order(Vec<String>),
}

/// What came of a [`RuleWork`] about one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleSent {
    /// Done; the rule as the server has it.
    Done(Box<ServerRule>),
    /// The server made something else of it.
    Differently(Box<ServerRule>),
    /// Not done, as somebody changed it elsewhere.
    ChangedElsewhere(Box<ServerRule>),
    /// It was to be changed or switched, and the server does not have it any more: somebody deleted it elsewhere.
    Gone,
    /// It was to be deleted, and the server does not have it any more.
    Deleted,
    /// The server does not take it.
    Refused(RuleProblem),
}

/// A message as a rule looks at it. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleMail {
    /// Which one.
    pub id: MessageId,
    /// The server's id.
    pub server_id: ServerId,
    /// How often its text was asked for in vain.
    pub tries: u32,
    /// Who it says it is from.
    pub from: Option<Mailbox>,
    /// Who sent it for them.
    pub sender: Option<Mailbox>,
    /// To.
    pub to: Vec<Mailbox>,
    /// Cc.
    pub cc: Vec<Mailbox>,
    /// Its subject.
    pub subject: Subject,
    /// When the server received it.
    pub received_at: Timestamp,
    /// It has files.
    pub has_files: bool,
    /// Its importance.
    pub importance: Importance,
    /// Its categories.
    pub categories: Vec<CategoryName>,
    /// Its size in bytes, when the server said.
    pub size: Option<u64>,
    /// What it is about, if it is a calendar message.
    pub meeting: Option<MeetingMessage>,
    /// Somebody read it.
    pub is_read: bool,
    /// Its flag.
    pub flag: FlagStatus,
    /// Rises when the server says that its text may be another one.
    pub text_revision: i64,
    /// It is still in the Inbox.
    pub is_in_inbox: bool,
}

impl fmt::Debug for RuleMail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleMail")
            .field("id", &self.id)
            .field("tries", &self.tries)
            .finish_non_exhaustive()
    }
}

/// What a rule does to messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleDoes {
    /// The rule.
    pub rule: RuleId,
    /// What it does.
    pub actions: Vec<MailAction>,
    /// To which.
    pub messages: Vec<MessageId>,
}

/// What the rules here went by when they looked at messages. Looking can take seconds, as texts have to be loaded, and everything can be
/// another by then: it is compared at the moment something is done.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleLook {
    /// The addresses the account receives mail at, as [`Store::account_addresses`] gives them.
    pub addresses: Vec<String>,
    /// The messages, as they were.
    pub mails: Vec<RuleMail>,
}

/// What became of running a rule on messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleRun {
    /// It was done.
    Done(Box<Acted>),
    /// Nothing was done: these are not any more what they were when they were looked at.
    LookAgain(Vec<MessageId>),
    /// Nothing was done: the rule is another one by now, or gone.
    OtherRule,
}

// ----- Reading -----

const COLUMNS: &str = "r.id, r.account_id, r.at_server, r.name, r.rule, r.is_on, r.since, r.version, \
     r.server_id, r.said, r.said_on, r.is_broken, r.lock, r.to_write, r.before, r.problem, r.held_until, a.access";

#[allow(clippy::struct_excessive_bools, reason = "each is a column of its own")]
struct Row {
    id: i64,
    account: String,
    at_server: bool,
    name: String,
    rule: String,
    is_on: bool,
    since: i64,
    version: i64,
    server: Option<(String, String, bool)>,
    is_broken: bool,
    lock: Option<i64>,
    to_write: bool,
    before: Option<String>,
    problem: Option<String>,
    held_until: Option<i64>,
    /// Google's filters have no switch, so one that is off is not there.
    has_switch: bool,
}

impl Row {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let server: Option<String> = row.get(8)?;
        let said: Option<String> = row.get(9)?;
        let said_on: Option<bool> = row.get(10)?;
        Ok(Self {
            id: row.get(0)?,
            account: row.get(1)?,
            at_server: row.get(2)?,
            name: row.get(3)?,
            rule: row.get(4)?,
            is_on: row.get(5)?,
            since: row.get(6)?,
            version: row.get(7)?,
            server: server
                .zip(said)
                .zip(said_on)
                .map(|((id, said), on)| (id, said, on)),
            is_broken: row.get(11)?,
            lock: row.get(12)?,
            to_write: row.get(13)?,
            before: row.get(14)?,
            problem: row.get(15)?,
            held_until: row.get(16)?,
            has_switch: row.get::<_, String>(17)? == "graph",
        })
    }

    fn id(&self, db: Db<'_>) -> Result<RuleId, StoreError> {
        RuleId::from_raw(self.id).ok_or_else(|| db.invalid("rules", "id"))
    }

    /// The ids that were at the server before it was asked to make this one.
    fn ids_before(&self) -> Vec<String> {
        let ids = self.before.as_deref();
        ids.and_then(|ids| serde_json::from_str(ids).ok())
            .unwrap_or_default()
    }

    fn wanted(&self, db: Db<'_>) -> Result<Rule<RuleFolder>, StoreError> {
        let mut rule = Rule::from_stored(&self.rule).map_err(|_| db.invalid("rules", "rule"))?;
        rule.name.clone_from(&self.name);
        Ok(rule)
    }

    /// Whether the server is to have it.
    fn belongs_there(&self) -> bool {
        self.at_server && self.held_until.is_none() && (self.is_on || self.has_switch)
    }

    fn is_sent(&self) -> bool {
        match &self.server {
            None => self.before.is_none() && !self.belongs_there(),
            Some((_, _, said_on)) => {
                self.belongs_there()
                    && !self.to_write
                    && (!self.has_switch || *said_on == self.is_on)
            }
        }
    }

    fn problem(&self) -> Option<RuleProblem> {
        self.problem.as_deref().map(RuleProblem::read)
    }
}

fn rows(db: Db<'_>, account: &str) -> Result<Vec<Row>, StoreError> {
    db.all(
        &format!(
            "SELECT {COLUMNS} FROM rules AS r JOIN accounts AS a ON a.id = r.account_id \
             WHERE r.account_id = ?1 ORDER BY r.at_server DESC, r.place, r.id"
        ),
        [account],
        Row::read,
    )
}

fn row(db: Db<'_>, id: RuleId) -> Result<Option<Row>, StoreError> {
    db.first(
        &format!(
            "SELECT {COLUMNS} FROM rules AS r JOIN accounts AS a ON a.id = r.account_id WHERE r.id = ?1"
        ),
        [id.raw()],
        Row::read,
    )
}

const fn lock_column(lock: RuleLock) -> i64 {
    match lock {
        RuleLock::ReadOnly => 0,
        RuleLock::Forwards => 1,
        RuleLock::DeletesForGood => 2,
        RuleLock::Unknown => 3,
    }
}

const fn lock_from(column: i64) -> RuleLock {
    match column {
        0 => RuleLock::ReadOnly,
        1 => RuleLock::Forwards,
        2 => RuleLock::DeletesForGood,
        _ => RuleLock::Unknown,
    }
}

/// The folder `id` when it is there, by its name of now.
fn folder(db: Db<'_>, id: FolderId) -> Result<Option<(String, String, String)>, StoreError> {
    db.first(
        "SELECT account_id, server_id, name FROM folders WHERE id = ?1",
        [id.raw()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
}

/// Whether the folder lies in Deleted Items, however deep: it was deleted, though it is still there. Deleted Items itself is a place to put
/// mail like any other.
fn is_deleted(db: Db<'_>, id: FolderId) -> Result<bool, StoreError> {
    let Some(bin) = organise::bin(db, id.raw())?.filter(|bin| *bin != id.raw()) else {
        return Ok(false);
    };
    db.exists(
        "SELECT 1 FROM folders WHERE id = ?1 AND role = 'deleted_items'",
        [bin],
    )
}

/// The rules of `account` as they are shown, without those that are being deleted.
pub(crate) fn list(db: Db<'_>, account: AccountId) -> Result<Vec<KeptRule>, StoreError> {
    let mut rules = Vec::new();
    for row in rows(db, &account.to_string())? {
        if row.held_until.is_some() {
            continue;
        }
        let (mut is_gone, mut is_in_bin) = (false, false);
        let rule = row.wanted(db)?;
        let named = rule.with_folders(|mut one| {
            match one.id.map(|id| folder(db, id)).transpose()? {
                Some(Some((_, _, name))) => one.name = FolderName::new(&name),
                Some(None) => is_gone = true,
                // Of a rule that came from the server, whose folder was unknown there already.
                None => is_gone |= !row.at_server,
            }
            if let Some(id) = one.id {
                is_in_bin |= is_deleted(db, id)?;
            }
            Ok::<_, StoreError>(one)
        })?;
        // Mail stays in the Inbox only where the rule is not run.
        let still_runs = row.at_server && row.server.is_some() && !row.is_broken;
        let problem = row.problem();
        rules.push(KeptRule {
            id: row.id(db)?,
            account,
            at_server: row.at_server,
            rule: named,
            lock: row.lock.map(lock_from),
            is_on: row.is_on,
            is_sent: row.is_sent(),
            problem: if is_in_bin && still_runs {
                Some(RuleProblem::FolderInBin)
            } else if is_gone || is_in_bin || (problem.is_none() && row.is_broken) {
                Some(RuleProblem::FolderGone)
            } else {
                problem
            },
            since: Timestamp::from_unix_millis(row.since),
            version: row.version,
        });
    }
    Ok(rules)
}

/// The rules of `account` that sort mail on this computer now, from top to bottom.
fn sorting(db: Db<'_>, account: AccountId) -> Result<Vec<RuleStamp>, StoreError> {
    let rules = list(db, account)?;
    let rules = rules.iter().filter(|rule| rule.is_on && !rule.at_server);
    Ok(rules.map(KeptRule::stamp).collect())
}

// ----- What the user does -----

/// When a rule made now begins: with what comes after the newest mail there is, by the server's time. This clock counts only where it is behind,
/// or there is no mail.
fn begin_here(db: Db<'_>, account: &str, now: Timestamp) -> Result<i64, StoreError> {
    let newest: Option<i64> = db
        .first(
            "SELECT max(m.received_at) FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
             WHERE f.account_id = ?1 AND f.role = 'inbox'",
            [account],
            |row| row.get(0),
        )?
        .flatten();
    let now = now.unix_millis();
    let since = newest.map_or(now, |newest| newest.min(now)) - GRACE;
    // What is there already is no new mail, though it is as young as what may still come.
    let there = db.all(
        "SELECT m.id FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
         WHERE f.account_id = ?1 AND f.role = 'inbox' AND m.received_at >= ?2 \
         AND m.id NOT IN (SELECT message_id FROM rule_mail)",
        params![account, since],
        |row| row.get::<_, i64>(0),
    )?;
    for id in there {
        mark(db, id, now)?;
    }
    Ok(since)
}

/// The account is another mailbox from now on. What the user made for this computer stays, and a rule whose folder went says so. All mail of
/// the new mailbox is new here and old in truth: the rules begin with what is received from now on.
pub(crate) fn of_another_mailbox(
    db: Db<'_>,
    account: &str,
    now: Timestamp,
) -> Result<(), StoreError> {
    for of_the_server in [
        "DELETE FROM rules WHERE account_id = ?1 AND at_server = 1",
        "DELETE FROM rule_accounts WHERE account_id = ?1",
        "DELETE FROM rule_marks WHERE account_id = ?1",
    ] {
        db.run(of_the_server, [account])?;
    }
    db.run(
        "UPDATE rules SET since = ?2, problem = NULL, server_id = NULL, said = NULL, said_on = NULL, before = NULL, \
         to_write = 0, is_broken = 0 WHERE account_id = ?1",
        params![account, now.unix_millis()],
    )?;
    Ok(())
}

/// Says every rule of `account` anew with `change`, which answers whether it changed one. A look at mail that is under way begins again.
pub(crate) fn rewrite(
    db: Db<'_>,
    account: &str,
    mut change: impl FnMut(&mut Rule<RuleFolder>) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    let rules = db.all(
        "SELECT id, rule FROM rules WHERE account_id = ?1 ORDER BY id",
        [account],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )?;
    for (id, text) in rules {
        let invalid = |_| db.invalid("rules", "rule");
        let mut rule = Rule::<RuleFolder>::from_stored(&text).map_err(invalid)?;
        if change(&mut rule)? {
            db.run(
                "UPDATE rules SET rule = ?2, version = version + 1 WHERE id = ?1",
                params![id, rule.to_stored().map_err(invalid)?],
            )?;
        }
    }
    Ok(())
}

/// A message that had its turn with the rules.
pub(crate) struct Had {
    /// Its id at the server.
    pub(crate) server_id: String,
    /// When.
    pub(crate) at: i64,
    /// What it is known by where nobody can say its new id: see [`mark_by_content`].
    pub(crate) by_content: Vec<u8>,
}

/// The messages of `account` that had their turn and could be taken for new mail.
pub(crate) fn had_their_turn(db: Db<'_>, account: &str) -> Result<Vec<Had>, StoreError> {
    let young = db.all(
        "SELECT id, server_id FROM messages WHERE account_id = ?1 \
         AND received_at >= (SELECT min(since) FROM rules WHERE account_id = ?1 AND at_server = 0)",
        [account],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut had = Vec::new();
    for (id, server_id) in young {
        let Some((account, mark)) = mark_of(db, id)? else {
            continue;
        };
        let marked: Option<i64> = db.first(
            "SELECT marked_at FROM rule_marks WHERE account_id = ?1 AND mark = ?2",
            params![account, mark],
            |row| row.get(0),
        )?;
        if let Some(at) = marked
            && let Some(by_content) = mark_by_content(db, id)?
        {
            had.push(Had {
                server_id,
                at,
                by_content,
            });
        }
    }
    Ok(had)
}

/// The messages of `account` are known by other ids from now on: these had their turn, and when; and `elsewhere` are the marks
/// of those whose new id nobody knows. No mark of before says anything any more.
pub(crate) fn mark_anew(
    db: Db<'_>,
    account: &str,
    had: impl Iterator<Item = (MessageId, i64)>,
    elsewhere: impl Iterator<Item = (Vec<u8>, i64)>,
) -> Result<(), StoreError> {
    db.run("DELETE FROM rule_marks WHERE account_id = ?1", [account])?;
    for (id, at) in had {
        mark(db, id.raw(), at)?;
    }
    for (one, at) in elsewhere {
        write_mark(db, account, &one, at)?;
    }
    Ok(())
}

/// Message `from` becomes one with `to`: if it waits for its turn, `to` does.
pub(crate) fn hand_over(db: Db<'_>, from: i64, to: i64) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO rule_mail (message_id, tries, retry_at) \
         SELECT ?2, tries, retry_at FROM rule_mail WHERE message_id = ?1 ON CONFLICT DO NOTHING",
        [from, to],
    )?;
    Ok(())
}

fn next_place(db: Db<'_>, account: &str, at_server: bool) -> Result<i64, StoreError> {
    let last = db.first(
        "SELECT coalesce(max(place), -1) FROM rules WHERE account_id = ?1 AND at_server = ?2",
        params![account, at_server],
        |row| row.get::<_, i64>(0),
    )?;
    Ok(last.unwrap_or(-1) + 1)
}

/// Keeps `rule`, a new one where `id` is `None`. `None` when the rule is not there any more, or cannot be changed here.
fn save(
    db: Db<'_>,
    account: AccountId,
    id: Option<RuleId>,
    at_server: bool,
    rule: Rule<RuleFolder>,
    now: Timestamp,
) -> Result<Option<RuleId>, StoreError> {
    let account = account.to_string();
    let stored = |rule: &Rule<RuleFolder>| {
        let text = rule.to_stored();
        text.map_err(|_| db.invalid("rules", "rule"))
    };
    let Some(id) = id else {
        let rule = rule.cleaned();
        let text = stored(&rule)?;
        if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&account])? {
            return Ok(None);
        }
        let since = if at_server {
            0
        } else {
            begin_here(db, &account, now)?
        };
        let place = next_place(db, &account, at_server)?;
        let id = db.first(
            "INSERT INTO rules (account_id, at_server, place, name, rule, is_on, since) \
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6) RETURNING id",
            params![account, at_server, place, rule.name, text, since],
            |row| row.get::<_, i64>(0),
        )?;
        return Ok(id.and_then(RuleId::from_raw));
    };
    let Some(old) = row(db, id)?.filter(|old| old.lock.is_none() && old.account == account) else {
        return Ok(None);
    };
    let is_moved = old.at_server != at_server;
    let since = if is_moved && !at_server {
        begin_here(db, &account, now)?
    } else {
        old.since
    };
    let place = if is_moved {
        Some(next_place(db, &account, at_server)?)
    } else {
        None
    };
    let there = old.wanted(db)?;
    let rule = rule.cleaned_beside(Some(&there));
    let text = stored(&rule)?;
    // A name alone is no change where the server's rules have none.
    let is_like = there.is_like(&rule) && (!old.has_switch || old.name == rule.name);
    db.run(
        "UPDATE rules SET at_server = ?2, place = coalesce(?3, place), name = ?4, rule = ?5, since = ?6, \
         version = version + 1, problem = NULL, held_until = NULL, \
         to_write = (server_id IS NOT NULL AND (to_write OR ?7)) WHERE id = ?1",
        params![id.raw(), at_server, place, rule.name, text, since, !is_like],
    )?;
    Ok(Some(id))
}

fn switch(db: Db<'_>, id: RuleId, is_on: bool, now: Timestamp) -> Result<bool, StoreError> {
    let Some(row) = row(db, id)? else {
        return Ok(false);
    };
    // At Google "off" is deleted, and what my-mail has no words for could never be made again.
    let lock = row.lock.map(lock_from);
    if lock == Some(RuleLock::ReadOnly) || (lock.is_some() && !row.has_switch) {
        return Ok(false);
    }
    // What came while it was off is not sorted.
    let since = if is_on && !row.is_on && !row.at_server {
        begin_here(db, &row.account, now)?
    } else {
        row.since
    };
    db.run(
        "UPDATE rules SET is_on = ?2, since = ?3, version = version + 1, problem = NULL WHERE id = ?1",
        params![id.raw(), is_on, since],
    )?;
    Ok(true)
}

/// Puts a rule at place `to` among those that run where it runs.
fn move_to(db: Db<'_>, id: RuleId, to: usize) -> Result<bool, StoreError> {
    let Some(moved) = row(db, id)? else {
        return Ok(false);
    };
    let of_its_home = |row: &Row| row.at_server == moved.at_server && row.held_until.is_none();
    let mut ids: Vec<i64> = rows(db, &moved.account)?
        .iter()
        .filter(|row| of_its_home(row))
        .map(|row| row.id)
        .collect();
    let before = ids.clone();
    ids.retain(|other| *other != id.raw());
    ids.insert(to.min(ids.len()), id.raw());
    if ids == before {
        return Ok(false);
    }
    for (place, id) in (0_i64..).zip(&ids) {
        db.run("UPDATE rules SET place = ?2 WHERE id = ?1", [*id, place])?;
    }
    if moved.at_server && moved.has_switch {
        account_flag(db, &moved.account, "to_order", true)?;
    }
    Ok(true)
}

fn account_flag(
    db: Db<'_>,
    account: &str,
    column: &'static str,
    value: bool,
) -> Result<(), StoreError> {
    db.run(
        &format!(
            "INSERT INTO rule_accounts (account_id, {column}) SELECT id, ?2 FROM accounts WHERE id = ?1 \
             ON CONFLICT DO UPDATE SET {column} = excluded.{column}"
        ),
        params![account, value],
    )?;
    Ok(())
}

// ----- To the server -----

/// The folder's id at the server: `Err` when it is gone, `Ok(None)` when the server has still to make it, or it lies in the bin and may come
/// back; a rule that is only looked for (`any`) may name that one.
fn at_server(
    db: Db<'_>,
    account: &str,
    one: RuleFolder,
    any: bool,
) -> Result<Result<Option<ServerId>, ()>, StoreError> {
    if let Some(id) = one.id
        && !any
        && is_deleted(db, id)?
    {
        return Ok(Ok(None));
    }
    let id = match one.id {
        Some(id) => match folder(db, id)? {
            Some((of, server, _)) if of == account => server,
            _ => return Ok(Err(())),
        },
        None => match one.server {
            Some(server) => server,
            None => return Ok(Err(())),
        },
    };
    if id.starts_with(PROVISIONAL) {
        return Ok(Ok(None));
    }
    Ok(id.parse().map(Some).map_err(|_| ()))
}

enum Named {
    Rule(Rule<ServerId>),
    Later,
    FolderGone,
}

fn named(db: Db<'_>, row: &Row) -> Result<Named, StoreError> {
    enum Stop {
        Store(StoreError),
        Named(Named),
    }
    let rule = row.wanted(db)?.with_folders(|one| {
        match at_server(db, &row.account, one, !row.belongs_there()).map_err(Stop::Store)? {
            Ok(Some(id)) => Ok(id),
            Ok(None) => Err(Stop::Named(Named::Later)),
            Err(()) => Err(Stop::Named(Named::FolderGone)),
        }
    });
    match rule {
        Ok(rule) => Ok(Named::Rule(rule)),
        Err(Stop::Named(named)) => Ok(named),
        Err(Stop::Store(error)) => Err(error),
    }
}

/// The next thing to ask of the server of `account`; `None` when it has everything, or what is left has to wait.
pub(crate) fn next(
    db: Db<'_>,
    account: AccountId,
    now: Timestamp,
) -> Result<Option<RuleWork>, StoreError> {
    let account = account.to_string();
    for row in rows(db, &account)? {
        if row
            .held_until
            .is_some_and(|until| until > now.unix_millis())
        {
            continue;
        }
        let id = row.id(db)?;
        let is_stopped = row.problem().is_some_and(RuleProblem::stops_sending);
        let version = row.version;
        if !row.belongs_there() {
            if let Some((server, seen, seen_on)) = row.server {
                return Ok(Some(RuleWork::Delete {
                    id,
                    version,
                    server,
                    seen,
                    seen_on: (!row.at_server && row.held_until.is_none()).then_some(seen_on),
                }));
            }
            // Asked for once, and nobody knows whether it was made. It has to be found before it can be deleted.
            if row.before.is_none() {
                if row.held_until.is_some() {
                    db.run("DELETE FROM rules WHERE id = ?1", [row.id])?;
                }
                continue;
            }
        } else if is_stopped {
            continue;
        }
        if row.is_sent() {
            continue;
        }
        if let Some((server, seen, said_on)) = &row.server
            && !row.to_write
        {
            debug_assert_ne!(*said_on, row.is_on);
            return Ok(Some(RuleWork::Switch {
                id,
                version,
                server: server.clone(),
                seen: seen.clone(),
                is_on: row.is_on,
            }));
        }
        let rule = match named(db, &row)? {
            Named::Rule(rule) => rule,
            Named::Later => continue,
            Named::FolderGone => {
                problem(db, id, Some(RuleProblem::FolderGone))?;
                continue;
            }
        };
        return Ok(Some(match row.server {
            Some((server, seen, _)) => RuleWork::Change {
                id,
                version,
                server,
                seen,
                rule,
            },
            None => RuleWork::Create {
                id,
                version,
                rule,
                before: row
                    .before
                    .map(|ids| serde_json::from_str(&ids))
                    .transpose()
                    .map_err(|_| db.invalid("rules", "before"))?,
            },
        }));
    }
    let to_order = db.exists(
        "SELECT 1 FROM rule_accounts WHERE account_id = ?1 AND to_order = 1",
        [&account],
    )?;
    // One that is not there yet, or was refused, holds nothing up: once it is there the order is sent again.
    if !to_order {
        return Ok(None);
    }
    let ids = db.all(
        "SELECT server_id FROM rules WHERE account_id = ?1 AND at_server = 1 AND server_id IS NOT NULL \
         AND held_until IS NULL ORDER BY place, id",
        [&account],
        |row| row.get(0),
    )?;
    Ok(Some(RuleWork::Order(ids)))
}

fn problem(db: Db<'_>, id: RuleId, problem: Option<RuleProblem>) -> Result<(), StoreError> {
    db.run(
        "UPDATE rules SET problem = ?2 WHERE id = ?1 AND problem IS NOT ?2",
        params![id.raw(), problem.map(RuleProblem::column)],
    )?;
    Ok(())
}

/// What the server's rule says with our folders in it.
fn kept_form(
    db: Db<'_>,
    account: &str,
    rule: Rule<ServerId>,
) -> Result<Rule<RuleFolder>, StoreError> {
    rule.with_folders(|server| {
        let here = db.first(
            "SELECT id, name FROM folders WHERE account_id = ?1 AND server_id = ?2",
            [account, server.as_str()],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        let (id, name) = here.map_or((None, String::new()), |(id, name)| {
            (FolderId::from_raw(id), name)
        });
        Ok(RuleFolder {
            server: id.is_none().then(|| server.as_str().to_owned()),
            id,
            name: FolderName::new(&name),
        })
    })
}

/// Writes what the server has over a row. `takes` is `true` when the user sees what it says instead of what they wrote.
fn take(db: Db<'_>, row: &Row, there: &ServerRule, takes: bool) -> Result<(), StoreError> {
    if takes {
        let rule = kept_form(db, &row.account, there.rule.clone())?;
        let text = rule.to_stored().map_err(|_| db.invalid("rules", "rule"))?;
        // Google's have no name: the user's own stays.
        let name = if row.has_switch {
            &there.name
        } else {
            &row.name
        };
        db.run(
            "UPDATE rules SET rule = ?2, name = ?3, is_on = ?4, to_write = 0, lock = ?5, version = version + 1 WHERE id = ?1",
            params![
                row.id,
                text,
                name,
                there.is_on,
                there.lock.map(lock_column)
            ],
        )?;
    }
    db.run(
        "UPDATE rules SET server_id = ?2, said = ?3, said_on = ?4, is_broken = ?5, before = NULL WHERE id = ?1",
        params![
            row.id,
            there.id,
            there.said,
            there.is_on,
            there.is_broken || there.is_folder_gone
        ],
    )?;
    Ok(())
}

/// Takes in what came of work about rule `id`, which was read at `version`. Answers whether the rule is still there.
pub(crate) fn sent(
    db: Db<'_>,
    id: RuleId,
    version: i64,
    outcome: &RuleSent,
) -> Result<bool, StoreError> {
    let Some(row) = row(db, id)? else {
        return Ok(false);
    };
    let is_same = row.version == version;
    let gone = "UPDATE rules SET server_id = NULL, said = NULL, said_on = NULL, is_broken = 0, before = NULL, \
                to_write = 0 WHERE id = ?1";
    match outcome {
        RuleSent::Done(there) => {
            // Another filter that says the same can be known here already: Google has no two of them.
            db.run(
                "DELETE FROM rules WHERE account_id = ?1 AND server_id = ?2 AND id <> ?3",
                params![row.account, there.id, row.id],
            )?;
            take(db, &row, there, false)?;
            // The server puts a new one last.
            let is_last = !db.exists(
                "SELECT 1 FROM rules AS other JOIN rules AS r ON r.account_id = other.account_id \
                 WHERE r.id = ?1 AND other.at_server = 1 AND other.held_until IS NULL AND other.place > r.place",
                [row.id],
            )?;
            if row.server.is_none() && row.has_switch && !is_last {
                account_flag(db, &row.account, "to_order", true)?;
            }
            // What was changed since it was read is still to be written.
            db.run(
                "UPDATE rules SET to_write = ?2 WHERE id = ?1",
                params![row.id, !is_same],
            )?;
        }
        RuleSent::Differently(there) => {
            take(db, &row, there, is_same)?;
            if is_same {
                problem(db, id, Some(RuleProblem::TakenDifferently))?;
            }
        }
        RuleSent::ChangedElsewhere(there) => {
            take(db, &row, there, true)?;
            // It was to be deleted there, or to run here: it stays where it is, as nobody saw what it says now.
            let place = if row.at_server {
                None
            } else {
                Some(next_place(db, &row.account, true)?)
            };
            db.run(
                "UPDATE rules SET at_server = 1, held_until = NULL, place = coalesce(?2, place) WHERE id = ?1",
                params![row.id, place],
            )?;
            problem(db, id, Some(RuleProblem::ChangedElsewhere))?;
        }
        RuleSent::Gone => {
            if row.belongs_there() || row.held_until.is_some() {
                db.run("DELETE FROM rules WHERE id = ?1", [row.id])?;
                return Ok(false);
            }
            // Meanwhile it was switched off at Google, or runs here.
            db.run(gone, [row.id])?;
        }
        RuleSent::Deleted => {
            if row.held_until.is_some() {
                db.run("DELETE FROM rules WHERE id = ?1", [row.id])?;
            } else if row.belongs_there() && row.lock.is_some() {
                // Undo came while it was being deleted, and what my-mail has no words for can't be made again.
                db.run("DELETE FROM rules WHERE id = ?1", [row.id])?;
                return Ok(false);
            } else {
                // It stays here: off, or at home on this computer; or wanted again meanwhile, and then it is made anew.
                db.run(gone, [row.id])?;
            }
        }
        RuleSent::Refused(why) => {
            let is_there = row.server.is_some();
            if !is_there {
                db.run("UPDATE rules SET before = NULL WHERE id = ?1", [row.id])?;
            }
            if is_same {
                problem(db, id, Some(*why))?;
                if is_there && !row.belongs_there() {
                    // It could not be deleted there, so it still runs there, and that is what is shown.
                    db.run(
                        "UPDATE rules SET at_server = 1, is_on = said_on, held_until = NULL WHERE id = ?1",
                        [row.id],
                    )?;
                } else if is_there && !row.to_write {
                    db.run("UPDATE rules SET is_on = said_on WHERE id = ?1", [row.id])?;
                } else if !is_there && !row.has_switch {
                    // A rule at Google that is on and not there would be a claim nobody can see through.
                    db.run("UPDATE rules SET is_on = 0 WHERE id = ?1", [row.id])?;
                }
            }
        }
    }
    Ok(true)
}

/// Takes in the whole list of the server. What the user changed and the server has not heard of stays as it is.
pub(crate) fn listed(
    db: Db<'_>,
    account: AccountId,
    there: &[ServerRule],
    now: Timestamp,
) -> Result<bool, StoreError> {
    let account = account.to_string();
    if !db.exists("SELECT 1 FROM accounts WHERE id = ?1", [&account])? {
        return Ok(false);
    }
    db.run(
        "INSERT INTO rule_accounts (account_id, read_at) VALUES (?1, ?2) \
         ON CONFLICT DO UPDATE SET read_at = excluded.read_at",
        params![account, now.unix_millis()],
    )?;
    let to_order = db.exists(
        "SELECT 1 FROM rule_accounts WHERE account_id = ?1 AND to_order = 1",
        [&account],
    )?;
    let known = rows(db, &account)?;
    let ids: HashSet<&str> = there.iter().map(|rule| rule.id.as_str()).collect();
    let mut by_id: HashMap<&str, &Row> = HashMap::new();
    let (mut lost, mut asked_for) = (Vec::new(), Vec::new());
    for row in &known {
        match &row.server {
            Some((id, ..)) if ids.contains(id.as_str()) => {
                by_id.insert(id, row);
            }
            Some(_) => lost.push(row),
            None if row.before.is_some() => asked_for.push(row),
            None => {}
        }
    }
    let mut changed = false;
    for (place, rule) in (0_i64..).zip(there) {
        let id = if let Some(row) = by_id.get(rule.id.as_str()) {
            let (_, said, said_on) = row
                .server
                .as_ref()
                .ok_or_else(|| db.invalid("rules", "server_id"))?;
            let says_else = *said != rule.said || is_named_anew(db, row, rule)?;
            let is_news = says_else
                || *said_on != rule.is_on
                || row.is_broken != (rule.is_broken || rule.is_folder_gone);
            // Its own words stay as long as the server says what it said, and calls its labels the same.
            if row.is_sent() && is_news {
                take(db, row, rule, says_else)?;
                db.run(
                    "UPDATE rules SET is_on = ?2, problem = NULL WHERE id = ?1",
                    params![row.id, rule.is_on],
                )?;
                changed = true;
            }
            row.id
        } else {
            let form = kept_form(db, &account, rule.rule.clone())?;
            // It may be the one whose creation nobody confirmed: that is found out by asking for it again.
            let is_asked_for = asked_for
                .iter()
                .any(|row| !row.ids_before().contains(&rule.id));
            if is_asked_for {
                continue;
            }
            changed = true;
            // At Google a filter that is changed is another filter, by the rule's own words the same one.
            let mut same = None;
            for (at, row) in lost.iter().enumerate() {
                if !row.has_switch
                    && row.is_sent()
                    && row.lock.is_none()
                    && row.wanted(db)?.is_like(&form)
                {
                    same = Some(at);
                    break;
                }
            }
            if let Some(at) = same {
                let row = lost.swap_remove(at);
                take(db, row, rule, false)?;
                row.id
            } else {
                insert(db, &account, rule, form)?
            }
        };
        if !to_order {
            changed |= db.run(
                "UPDATE rules SET place = ?2 WHERE id = ?1 AND at_server = 1 AND place <> ?2",
                [id, place],
            )? > 0;
        }
    }
    if !to_order {
        // One the server does not have yet will be its last.
        db.run(
            "UPDATE rules SET place = place + ?2 WHERE account_id = ?1 AND at_server = 1 AND server_id IS NULL \
             AND place < ?2",
            params![account, i64::try_from(there.len()).unwrap_or(i64::MAX)],
        )?;
    }
    for row in lost {
        // Deleted elsewhere. What the user changed in it meanwhile finds that out by itself.
        if row.is_sent() || row.held_until.is_some() {
            db.run("DELETE FROM rules WHERE id = ?1", [row.id])?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Whether a filter gives a label whose name is not the one the rule here has for it: Google knows labels by their ids, and one that got
/// another name makes no other filter. One that is gone has no name at Google any more, and keeps ours.
fn is_named_anew(db: Db<'_>, row: &Row, there: &ServerRule) -> Result<bool, StoreError> {
    if row.has_switch || there.lock.is_some() || there.is_broken || there.is_folder_gone {
        return Ok(false);
    }
    let there = labels_of(&there.rule);
    Ok(!there.is_empty() && there != labels_of(&row.wanted(db)?))
}

/// The labels a rule gives, as they are compared.
fn labels_of<F>(rule: &Rule<F>) -> BTreeSet<String> {
    let given = rule.actions.iter().filter_map(|action| match action {
        RuleAction::Categorise(names) => Some(names),
        _ => None,
    });
    given.flatten().map(|name| rule_text(name)).collect()
}

fn insert(
    db: Db<'_>,
    account: &str,
    there: &ServerRule,
    form: Rule<RuleFolder>,
) -> Result<i64, StoreError> {
    let mut form = form;
    form.name.clone_from(&there.name);
    let text = form.to_stored().map_err(|_| db.invalid("rules", "rule"))?;
    let id = db.first(
        "INSERT INTO rules (account_id, at_server, place, name, rule, is_on, server_id, said, said_on, is_broken, lock) \
         VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6, ?7, ?5, ?8, ?9) RETURNING id",
        params![
            account,
            next_place(db, account, true)?,
            there.name,
            text,
            there.is_on,
            there.id,
            there.said,
            there.is_broken || there.is_folder_gone,
            there.lock.map(lock_column)
        ],
        |row| row.get(0),
    )?;
    id.ok_or_else(|| db.invalid("rules", "id"))
}

/// Nothing of what waits is sent. A rule the server has is as it said last, once it is listed again.
fn drop_changes(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    for row in rows(db, account)? {
        if row.is_sent() && row.held_until.is_none() {
            continue;
        }
        let has_it = row.server.is_some();
        // One that is deleted or was never made leaves nothing behind.
        if !has_it && (row.at_server || row.held_until.is_some()) {
            db.run("DELETE FROM rules WHERE id = ?1", [row.id])?;
        } else if has_it {
            // No server says nothing, so the next list writes over it.
            db.run(
                "UPDATE rules SET at_server = 1, is_on = said_on, held_until = NULL, to_write = 0, said = '', \
                 problem = NULL, version = version + 1 WHERE id = ?1",
                [row.id],
            )?;
        }
    }
    account_flag(db, account, "to_order", false)
}

/// How many rules the server does not have as they are here.
pub(crate) fn waiting(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    let waiting = rows(db, account)?
        .iter()
        .filter(|row| !row.is_sent() && row.held_until.is_none())
        .count();
    Ok(u32::try_from(waiting).unwrap_or(u32::MAX))
}

// ----- New mail -----

/// What a message is known by once it had its turn.
fn mark_of(db: Db<'_>, id: i64) -> Result<Option<(String, Vec<u8>)>, StoreError> {
    let found = db.first(
        "SELECT m.account_id, a.access, m.server_id, m.internet_id, m.received_at, m.size, \
                coalesce(m.from_address, ''), m.subject \
         FROM messages AS m JOIN accounts AS a ON a.id = m.account_id WHERE m.id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                (row.get::<_, i64>(4)?, row.get::<_, i64>(5)?),
                (row.get::<_, String>(6)?, row.get::<_, String>(7)?),
            ))
        },
    )?;
    let Some((account, access, server, internet, (received, size), (from, subject))) = found else {
        return Ok(None);
    };
    let mut hash = Sha256::new();
    let mut add = |part: &str| {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    };
    if access == "imap" {
        // Ids there are places in a folder. A Message-ID is a stranger's word, so time and size count as well.
        if let Some(internet) = &internet {
            add(internet);
        } else {
            add(&from);
            add(&subject);
        }
        add(&received.to_string());
        add(&size.to_string());
    } else {
        add(&server);
    }
    let mark = hash.finalize().iter().copied().take(16).collect();
    Ok(Some((account, mark)))
}

fn mark(db: Db<'_>, id: i64, now: i64) -> Result<(), StoreError> {
    if let Some((account, mark)) = mark_of(db, id)? {
        write_mark(db, &account, &mark, now)?;
    }
    Ok(())
}

fn write_mark(db: Db<'_>, account: &str, mark: &[u8], at: i64) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO rule_marks (account_id, mark, marked_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT DO UPDATE SET marked_at = excluded.marked_at",
        params![account, mark, at],
    )?;
    Ok(())
}

/// What a message is known by both at a mail server and at Gmail: who wrote it, its subject, and the second it was received in. Their sizes differ,
/// and Gmail's list need not say the `Message-ID`. Two mails that are alike in all of it are told apart by nothing here: the rules then leave the
/// second alone, which can be put right by hand, and never do to one mail twice what can't.
fn mark_by_content(db: Db<'_>, id: i64) -> Result<Option<Vec<u8>>, StoreError> {
    let found = db.first(
        "SELECT coalesce(from_address, ''), subject, coalesce(arrived_at, received_at) FROM messages WHERE id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        },
    )?;
    Ok(found.map(|(from, subject, received)| {
        let second = received.div_euclid(1000).to_string();
        let mut hash = Sha256::new();
        for part in ["by content", &from.to_lowercase(), &subject, &second] {
            hash.update(part.len().to_le_bytes());
            hash.update(part.as_bytes());
        }
        hash.finalize().iter().copied().take(16).collect()
    }))
}

/// Message `id` came into `folder` as a new row: it waits for the rules here, if there are some that are for it.
pub(crate) fn note_new(db: Db<'_>, folder: &Folder, id: MessageId) -> Result<(), StoreError> {
    if folder.role != FolderRole::Inbox {
        return Ok(());
    }
    let is_for_one = db.exists(
        "SELECT 1 FROM rules AS r JOIN messages AS m ON m.account_id = r.account_id \
         WHERE m.id = ?1 AND m.is_draft = 0 AND r.at_server = 0 AND r.is_on = 1 \
         AND r.held_until IS NULL AND r.since <= m.received_at",
        [id.raw()],
    )?;
    if !is_for_one {
        return Ok(());
    }
    let Some((account, mark)) = mark_of(db, id.raw())? else {
        return Ok(());
    };
    if db.exists(
        "SELECT 1 FROM rule_marks WHERE account_id = ?1 AND mark IN (?2, ?3)",
        params![account, mark, mark_by_content(db, id.raw())?],
    )? {
        return Ok(());
    }
    db.run(
        "INSERT INTO rule_mail (message_id) VALUES (?1) ON CONFLICT DO NOTHING",
        [id.raw()],
    )?;
    Ok(())
}

fn mail(db: Db<'_>, id: i64, tries: u32) -> Result<Option<RuleMail>, StoreError> {
    let Some(id) = MessageId::from_raw(id) else {
        return Ok(None);
    };
    let Some(summary) = messages::summary(db.connection, db.path, id)? else {
        return Ok(None);
    };
    let people = |kind: i64| {
        db.all(
            "SELECT name, address FROM recipients WHERE message_id = ?1 AND kind = ?2 ORDER BY position",
            [id.raw(), kind],
            |row| {
                Ok(Mailbox {
                    name: my_mail_model::DisplayName::new(&row.get::<_, String>(0)?),
                    address: my_mail_model::ClaimedAddress::new(&row.get::<_, String>(1)?),
                })
            },
        )
    };
    let role = folders::get(db.connection, db.path, summary.folder)?.map(|folder| folder.role);
    let revision = db.first(
        "SELECT body_revision FROM messages WHERE id = ?1",
        [id.raw()],
        |row| row.get(0),
    )?;
    Ok(Some(RuleMail {
        id,
        server_id: summary.server_id,
        tries,
        from: summary.from,
        sender: summary.sender,
        to: people(0)?,
        cc: people(1)?,
        subject: summary.subject,
        received_at: summary.received_at,
        has_files: summary.has_attachments,
        importance: summary.importance,
        categories: summary.categories,
        size: summary.size,
        meeting: summary.meeting,
        is_read: summary.read,
        flag: summary.flag,
        text_revision: revision.unwrap_or_default(),
        is_in_inbox: role == Some(FolderRole::Inbox) && !summary.draft,
    }))
}

/// What a message that was looked at is now, compared at the moment something is done to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Now {
    /// Nothing about it changed.
    Same,
    /// It is not in the Inbox any more, or gone: it is where somebody wants it.
    Away,
    /// Something a rule can ask about is another by now: what the rules said does not hold.
    Other,
}

fn now_is(db: Db<'_>, seen: &RuleMail) -> Result<Now, StoreError> {
    Ok(match mail(db, seen.id.raw(), seen.tries)? {
        Some(now) if !now.is_in_inbox => Now::Away,
        Some(now) if now == *seen => Now::Same,
        Some(_) => Now::Other,
        None => Now::Away,
    })
}

/// Whether the account still has the addresses that were gone by: "not to me" is another answer with one more.
fn has_addresses(db: Db<'_>, account: AccountId, seen: &[String]) -> Result<bool, StoreError> {
    Ok(crate::writing::addresses(db, account)? == seen)
}

/// What the rules here do to the messages that waited, which had their turn by that (`look`): all of it or nothing. `None`, and nothing done,
/// when the rules are not those any more that looked at the messages (`rules`), or the account has other addresses: a rule that says something
/// else, was switched, moved or made since can mean another end for any of them, so they are looked at again. So is a message that is not what
/// it was: nothing is done to it, and it goes on waiting.
pub(crate) fn did(
    db: Db<'_>,
    account: AccountId,
    rules: &[RuleStamp],
    does: &[RuleDoes],
    unread: &[RuleId],
    look: &RuleLook,
    now: Timestamp,
) -> Result<Option<Touched>, StoreError> {
    if sorting(db, account)? != rules || !has_addresses(db, account, &look.addresses)? {
        return Ok(None);
    }
    let mut touched = Touched::default();
    // Those that have their turn now. One that is not waiting had it, or is gone.
    let mut waiting = HashSet::new();
    // Looked at before anything is done, as the first rule can move what the second flags.
    let mut there = HashSet::new();
    for seen in &look.mails {
        let id = seen.id;
        if !db.exists("SELECT 1 FROM rule_mail WHERE message_id = ?1", [id.raw()])? {
            continue;
        }
        match now_is(db, seen)? {
            Now::Same => {
                there.insert(id);
                waiting.insert(id);
            }
            Now::Away => {
                waiting.insert(id);
            }
            Now::Other => {}
        }
    }
    for one in does {
        let messages: Vec<MessageId> = one
            .messages
            .iter()
            .copied()
            .filter(|id| there.contains(id))
            .collect();
        if messages.is_empty() || !rules.iter().any(|rule| rule.id == one.rule) {
            continue;
        }
        let acted = rule_step(db, &messages, &one.actions, Some(one.rule), now)?;
        touched.messages.extend(acted.touched.messages);
        touched.removed.extend(acted.touched.removed);
        touched.accounts.extend(acted.touched.accounts);
    }
    for id in waiting {
        mark(db, id.raw(), now.unix_millis())?;
        db.run("DELETE FROM rule_mail WHERE message_id = ?1", [id.raw()])?;
    }
    db.run(
        "DELETE FROM rule_marks WHERE marked_at < ?1",
        [now.unix_millis() - MARKS_KEPT_DAYS * DAY],
    )?;
    for id in unread {
        problem(db, *id, Some(RuleProblem::TextUnread))?;
    }
    Ok(Some(touched))
}

/// Does what `rule` does to the messages it fitted (`look`), in one step the user can undo: all of it, or nothing when the rule, the
/// account's addresses or one of the messages is another by now.
fn run(
    db: Db<'_>,
    rule: RuleStamp,
    look: &RuleLook,
    actions: &[MailAction],
    now: Timestamp,
) -> Result<RuleRun, StoreError> {
    let Some(account) = row(db, rule.id)?.map(|row| row.account.parse()) else {
        return Ok(RuleRun::OtherRule);
    };
    let account = account.map_err(|_| db.invalid("rules", "account_id"))?;
    if !list(db, account)?.iter().any(|kept| kept.stamp() == rule) {
        return Ok(RuleRun::OtherRule);
    }
    if !has_addresses(db, account, &look.addresses)? {
        return Ok(RuleRun::LookAgain(
            look.mails.iter().map(|mail| mail.id).collect(),
        ));
    }
    let (mut there, mut others) = (Vec::with_capacity(look.mails.len()), Vec::new());
    for seen in &look.mails {
        match now_is(db, seen)? {
            Now::Same => there.push(seen.id),
            Now::Away => {}
            Now::Other => others.push(seen.id),
        }
    }
    if !others.is_empty() {
        return Ok(RuleRun::LookAgain(others));
    }
    let acted = rule_step(db, &there, actions, None, now)?;
    for seen in &look.mails {
        mark(db, seen.id.raw(), now.unix_millis())?;
        db.run(
            "DELETE FROM rule_mail WHERE message_id = ?1",
            [seen.id.raw()],
        )?;
    }
    Ok(RuleRun::Done(Box::new(acted)))
}

/// The rule that made step `step`, unless the user did.
pub(crate) fn of_step(db: Db<'_>, step: i64) -> Result<Option<RuleId>, StoreError> {
    let id = db.first(
        "SELECT rule_id FROM rule_steps WHERE step_id = ?1",
        [step],
        |row| row.get::<_, i64>(0),
    )?;
    Ok(id.and_then(RuleId::from_raw))
}

/// Step `step` is of `rule`: what fails of it is said at the rule and not to the user as something they did.
pub(crate) fn made_step(db: Db<'_>, step: i64, rule: RuleId) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO rule_steps (step_id, rule_id) SELECT s.id, r.id FROM action_steps AS s, rules AS r \
         WHERE s.id = ?1 AND r.id = ?2",
        [step, rule.raw()],
    )?;
    Ok(())
}

/// Something of a step the rule made failed.
pub(crate) fn step_failed(
    db: Db<'_>,
    rule: RuleId,
    is_folder_gone: bool,
) -> Result<(), StoreError> {
    let why = if is_folder_gone {
        RuleProblem::FolderGone
    } else {
        RuleProblem::ChangeRefused
    };
    problem(db, rule, Some(why))
}

impl Store {
    /// The rules of `account` in the order they run: first those at its server, then those here. Those being deleted are left out.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn rules(&self, account: AccountId) -> Result<Vec<KeptRule>, StoreError> {
        self.step(move |db| list(db, account)).await
    }

    /// One rule as it is shown; `None` when it is gone, or being deleted.
    ///
    /// # Errors
    ///
    /// As [`Store::rules`].
    pub async fn rule(&self, id: RuleId) -> Result<Option<KeptRule>, StoreError> {
        self.step(move |db| {
            let Some(row) = row(db, id)? else {
                return Ok(None);
            };
            let account = row
                .account
                .parse()
                .map_err(|_| db.invalid("rules", "account_id"))?;
            let rules = list(db, account)?;
            Ok(rules.into_iter().find(|rule| rule.id == id))
        })
        .await
    }

    /// What else is known of the rules of `account`.
    ///
    /// # Errors
    ///
    /// As [`Store::rules`].
    pub async fn rule_account(&self, account: AccountId) -> Result<RuleAccount, StoreError> {
        self.step(move |db| {
            let found = db.first(
                "SELECT read_at, is_warned FROM rule_accounts WHERE account_id = ?1",
                [account.to_string()],
                |row| {
                    Ok(RuleAccount {
                        read_at: row
                            .get::<_, Option<i64>>(0)?
                            .map(Timestamp::from_unix_millis),
                        is_warned: row.get(1)?,
                    })
                },
            )?;
            Ok(found.unwrap_or_default())
        })
        .await
    }

    /// The user was told what changing rules at Microsoft can do, and wants to.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn rule_warning_seen(&self, account: AccountId) -> Result<(), StoreError> {
        self.durable_step(move |db| account_flag(db, &account.to_string(), "is_warned", true))
            .await
    }

    /// The server of `account` lets my-mail change no rules: what waits to be sent is dropped, and what the server has is shown again.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn drop_rule_changes(&self, account: AccountId) -> Result<(), StoreError> {
        self.durable_step(move |db| drop_changes(db, &account.to_string()))
            .await
    }

    /// Keeps a rule: a new one, the last where it runs and switched on, or another wording of `id`. With `at_server` its server runs it,
    /// else this computer. `id` comes with the version ([`KeptRule::version`]) the user saw: another one is not written over.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn save_rule(
        &self,
        account: AccountId,
        id: Option<(RuleId, i64)>,
        at_server: bool,
        rule: Rule<RuleFolder>,
        now: Timestamp,
    ) -> Result<RuleSaved, StoreError> {
        self.durable_step(move |db| {
            if let Some((id, seen)) = id
                && row(db, id)?.is_some_and(|row| row.version != seen)
            {
                problem(db, id, Some(RuleProblem::ChangedElsewhere))?;
                return Ok(RuleSaved::ChangedElsewhere);
            }
            let kept = save(db, account, id.map(|(id, _)| id), at_server, rule, now)?;
            Ok(kept.map_or(RuleSaved::Gone, RuleSaved::Kept))
        })
        .await
    }

    /// When the next deletion of a rule of `account` is not to be taken back any more, and its server can hear of it.
    ///
    /// # Errors
    ///
    /// As [`Store::rules`].
    pub async fn rule_deletion_due(
        &self,
        account: AccountId,
    ) -> Result<Option<Timestamp>, StoreError> {
        self.step(move |db| {
            let due: Option<Option<i64>> = db.first(
                "SELECT min(held_until) FROM rules WHERE account_id = ?1",
                [account.to_string()],
                |row| row.get(0),
            )?;
            Ok(due.flatten().map(Timestamp::from_unix_millis))
        })
        .await
    }

    /// Switches a rule. `false` when there is none, or it cannot be switched here.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn switch_rule(
        &self,
        id: RuleId,
        is_on: bool,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| switch(db, id, is_on, now))
            .await
    }

    /// Puts a rule at place `to`, counted from 0, among those that run where it runs. Answers whether that changed anything.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn move_rule(&self, id: RuleId, to: usize) -> Result<bool, StoreError> {
        self.durable_step(move |db| move_to(db, id, to)).await
    }

    /// Takes a rule away; its server hears of it at `at` at the earliest, and until then it can be brought back. `false` when there is none,
    /// or it cannot be deleted here.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn delete_rule(&self, id: RuleId, at: Timestamp) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            let deleted = db.run(
                "UPDATE rules SET held_until = ?2, version = version + 1 WHERE id = ?1 AND lock IS NOT 0 \
                 AND held_until IS NULL",
                [id.raw(), at.unix_millis()],
            )?;
            Ok(deleted > 0)
        })
        .await
    }

    /// Brings a rule back that was taken away. `false` when it is gone for good.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn bring_rule_back(&self, id: RuleId) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            let back = db.run(
                "UPDATE rules SET held_until = NULL, version = version + 1 WHERE id = ?1 \
                 AND held_until IS NOT NULL",
                [id.raw()],
            )?;
            Ok(back > 0)
        })
        .await
    }

    /// Says that something is wrong with a rule, or that nothing is: what was refused is then asked for again.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn rule_problem(
        &self,
        id: RuleId,
        why: Option<RuleProblem>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| problem(db, id, why)).await
    }

    /// The next thing to ask of the server of `account` about its rules.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn next_rule_work(
        &self,
        account: AccountId,
        now: Timestamp,
    ) -> Result<Option<RuleWork>, StoreError> {
        self.durable_step(move |db| next(db, account, now)).await
    }

    /// Notes the ids the server has right before it is asked to make rule `id` for the first time.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn rule_begins(&self, id: RuleId, before: Vec<String>) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            // Plain texts always have a JSON form.
            let before = serde_json::to_string(&before).unwrap_or_default();
            db.run(
                "UPDATE rules SET before = ?2 WHERE id = ?1 AND server_id IS NULL AND before IS NULL",
                params![id.raw(), before],
            )?;
            Ok(())
        })
        .await
    }

    /// Takes in what came of a [`RuleWork`] about rule `id`. `false` when a rule the user wants is gone for good.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn rule_sent(
        &self,
        id: RuleId,
        version: i64,
        outcome: RuleSent,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| sent(db, id, version, &outcome))
            .await
    }

    /// The rules of `account` have the order they were given.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn rules_ordered(
        &self,
        account: AccountId,
        ids: Vec<String>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            // Moved again since: that order is still to be sent.
            let now = db.all(
                "SELECT server_id FROM rules WHERE account_id = ?1 AND at_server = 1 \
                 AND server_id IS NOT NULL AND held_until IS NULL ORDER BY place, id",
                [account.to_string()],
                |row| row.get::<_, String>(0),
            )?;
            if now == ids {
                account_flag(db, &account.to_string(), "to_order", false)?;
            }
            Ok(())
        })
        .await
    }

    /// Takes in all rules the server of `account` has. Answers whether that changed what is shown.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn rules_listed(
        &self,
        account: AccountId,
        rules: Vec<ServerRule>,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| listed(db, account, &rules, now))
            .await
    }

    /// The first messages of `account` that wait for the rules here, the oldest first, and when the next of the others is to be looked at.
    ///
    /// # Errors
    ///
    /// As [`Store::rules`].
    pub async fn rule_mail(
        &self,
        account: AccountId,
        most: u32,
        now: Timestamp,
    ) -> Result<(Vec<RuleMail>, Option<Timestamp>), StoreError> {
        self.step(move |db| {
            let account = account.to_string();
            let waiting = db.all(
                "SELECT w.message_id, w.tries FROM rule_mail AS w JOIN messages AS m ON m.id = w.message_id \
                 WHERE m.account_id = ?1 AND w.retry_at <= ?2 ORDER BY m.received_at, m.id LIMIT ?3",
                params![account, now.unix_millis(), most],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, u32>(1)?)),
            )?;
            let mut mails = Vec::with_capacity(waiting.len());
            for (id, tries) in waiting {
                mails.extend(mail(db, id, tries)?);
            }
            let later: Option<i64> = db
                .first(
                    "SELECT min(w.retry_at) FROM rule_mail AS w JOIN messages AS m ON m.id = w.message_id \
                     WHERE m.account_id = ?1 AND w.retry_at > ?2",
                    params![account, now.unix_millis()],
                    |row| row.get(0),
                )?
                .flatten();
            Ok((mails, later.map(Timestamp::from_unix_millis)))
        })
        .await
    }

    /// Looks at a message again at `at`; `failed` when its text could not be had and that was the server's word.
    ///
    /// # Errors
    ///
    /// As [`Store::rule_warning_seen`].
    pub async fn rule_mail_later(
        &self,
        id: MessageId,
        failed: bool,
        at: Timestamp,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            db.run(
                "UPDATE rule_mail SET tries = tries + ?2, retry_at = ?3 WHERE message_id = ?1",
                params![id.raw(), failed, at.unix_millis()],
            )?;
            Ok(())
        })
        .await
    }

    /// The messages in the Inbox of `account`, the newest first.
    ///
    /// # Errors
    ///
    /// As [`Store::rules`].
    pub async fn inbox_for_rules(&self, account: AccountId) -> Result<Vec<MessageId>, StoreError> {
        self.step(move |db| {
            let ids = db.all(
                "SELECT m.id FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
                 WHERE f.account_id = ?1 AND f.role = 'inbox' AND m.is_draft = 0 \
                 ORDER BY m.received_at DESC, m.id DESC",
                [account.to_string()],
                |row| row.get::<_, i64>(0),
            )?;
            Ok(ids.into_iter().filter_map(MessageId::from_raw).collect())
        })
        .await
    }

    /// These messages as a rule looks at them; those that are gone are left out.
    ///
    /// # Errors
    ///
    /// As [`Store::rules`].
    pub async fn mails_for_rules(&self, ids: Vec<MessageId>) -> Result<Vec<RuleMail>, StoreError> {
        self.step(move |db| {
            let mut mails = Vec::with_capacity(ids.len());
            for id in ids {
                mails.extend(mail(db, id.raw(), 0)?);
            }
            Ok(mails)
        })
        .await
    }

    /// What the rules here do to messages of `account` that waited, with `look`, those that have their turn by that: it is done whole or not at
    /// all, and never again for the same messages. It is not in the user's history. `rules` are those that sort here as they were when the
    /// messages were looked at; `None`: they or the account's addresses are others by now, so nothing was done and the messages wait to be
    /// looked at again. One message that is not what it was waits alone. `unread` are the rules that asked for a text nobody could read: they
    /// have [`RuleProblem::TextUnread`] from the same moment on, as nothing looks at these messages again.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn rules_did(
        &self,
        account: AccountId,
        rules: Vec<RuleStamp>,
        does: Vec<RuleDoes>,
        unread: Vec<RuleId>,
        look: RuleLook,
        now: Timestamp,
    ) -> Result<Option<Touched>, StoreError> {
        self.durable_step(move |db| did(db, account, &rules, &does, &unread, &look, now))
            .await
    }

    /// Does what a rule does to the messages it fitted, as the user asked: one step they can undo. Nothing is done when the rule is not the one
    /// any more that looked at them, or when one of them is not what it was.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn run_rule(
        &self,
        rule: RuleStamp,
        look: RuleLook,
        actions: Vec<MailAction>,
        now: Timestamp,
    ) -> Result<RuleRun, StoreError> {
        self.durable_step(move |db| run(db, rule, &look, &actions, now))
            .await
    }
}

/// The actions of a rule that the store can do, by the folders of now; `None` when one of them cannot be done here or its folder is gone.
#[must_use]
pub fn mail_actions(rule: &Rule<RuleFolder>) -> Option<Vec<MailAction>> {
    let mut actions: Vec<MailAction> = Vec::with_capacity(rule.actions.len());
    let mut names: BTreeMap<String, CategoryName> = BTreeMap::new();
    for action in &rule.actions {
        actions.push(match action {
            RuleAction::MoveTo(folder) => MailAction::MoveTo(folder.id?),
            RuleAction::Delete => MailAction::Delete,
            RuleAction::MarkRead => MailAction::Read(true),
            RuleAction::Flag => MailAction::Flag(my_mail_model::FlagChange::Set),
            RuleAction::Categorise(list) => {
                for name in list {
                    let name = CategoryName::new(name)?;
                    names.insert(name.key(), name);
                }
                continue;
            }
            RuleAction::CopyTo(_) | RuleAction::SetImportance(_) => return None,
        });
    }
    if !names.is_empty() {
        actions.push(MailAction::Categories {
            add: names.into_values().collect(),
            remove: Vec::new(),
        });
    }
    Some(actions)
}

#[cfg(test)]
mod tests;
