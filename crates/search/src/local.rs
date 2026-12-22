//! A query for the local index: an FTS5 `MATCH` expression and SQL conditions.
//!
//! Nothing typed ever becomes a part of SQL. Words are folded into tokens (letters and digits only)
//! before they stand in quotes in the `MATCH` expression, which itself is a parameter; everything
//! else is a number, an id or a folded name bound as a parameter.

use std::ops::Range;

use my_mail_model::{Account, AccountId, Folder, FolderId, FolderRole, Timestamp};
use rusqlite::types::Value;

use crate::dates::{Calendar, When};
use crate::highlight::Needle;
use crate::index::docids_near;
use crate::query::{Filter, Query, State, Term, Text};
use crate::tokens::fold;

/// The most tokens one search looks for; items beyond them are left out and reported. Someone who
/// pastes a page into the search box gets an answer, not an error.
const MAX_TOKENS: usize = 256;

/// The accounts and folders the names in a query are looked up in, and what "me" is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Places<'a> {
    /// The accounts. Those whose removal is pending are never searched.
    pub accounts: &'a [Account],
    /// Their folders.
    pub folders: &'a [Folder],
}

/// Why an item of a query did not reach a search as it was meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// It is not finished, or has nothing in it that can be searched for (only punctuation). It
    /// limits nothing.
    Empty,
    /// There is too much in the query. The item limits nothing.
    TooMuch,
    /// Which mailbox or folder is asked decides it, not the query: the caller asks the right ones
    /// ([`Places::folders_named`], [`Places::accounts_named`]).
    AskThere,
    /// The search cannot tell, or not exactly: the results include every message that matches, and
    /// others. The caller leaves those out by what it knows of each message.
    FilterResults,
    /// Only whole words match here, not the words that begin with it: there can be more.
    WholeWords,
}

/// An item of a query that did not reach a search as it was meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Unexpressed {
    /// Its place in [`Query::items`].
    pub item: usize,
    /// Why.
    pub reason: Reason,
}

/// A query ready to run against the local index ([`crate::search`]).
#[derive(Clone, PartialEq)]
pub struct LocalQuery {
    /// What has to be in the index, as an FTS5 expression.
    pub(crate) wanted: Option<String>,
    /// What must not be.
    pub(crate) unwanted: Option<String>,
    /// Where in the index they are.
    pub(crate) docids: Range<i64>,
    pub(crate) conditions: Vec<Condition>,
    limits: bool,
    unexpressed: Vec<Unexpressed>,
}

/// A condition on a message, and whether it must be false.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Condition {
    pub(crate) excluded: bool,
    pub(crate) test: Test,
}

#[derive(Clone, PartialEq)]
pub(crate) enum Test {
    Read,
    Flagged,
    HasAttachments,
    InFolders(Vec<FolderId>),
    InAccounts(Vec<AccountId>),
    /// In one of these spans of time.
    Received(Vec<Range<Timestamp>>),
    Larger(u64),
    Smaller(u64),
    /// A category with these words in a row, folded.
    Category(String),
}

impl std::fmt::Debug for Test {
    /// Without the names and values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Read => "Read",
            Self::Flagged => "Flagged",
            Self::HasAttachments => "HasAttachments",
            Self::InFolders(_) => "InFolders",
            Self::InAccounts(_) => "InAccounts",
            Self::Received(_) => "Received",
            Self::Larger(_) => "Larger",
            Self::Smaller(_) => "Smaller",
            Self::Category(_) => "Category",
        })
    }
}

impl std::fmt::Debug for LocalQuery {
    /// Without the words.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalQuery")
            .field("wanted", &self.wanted.is_some())
            .field("unwanted", &self.unwanted.is_some())
            .field("conditions", &self.conditions)
            .field("unexpressed", &self.unexpressed)
            .finish_non_exhaustive()
    }
}

impl Condition {
    /// Appends its SQL, on the tables `d` (`search_documents`) and, for accounts and sizes, `m`
    /// (`messages`), and what is bound to its `?`.
    ///
    /// What `messages` says of a message is asked of its indexes, once for all the messages it is true
    /// of. A row of `messages` is large and the matches are scattered over it: looking each of them up
    /// for a common word and a rare condition reads the whole table from the disk, which takes ten
    /// seconds for 100 000 messages when it is not in memory. No index has the sizes, and
    /// none with the accounts is small, so those are looked up all the same.
    pub(crate) fn write(&self, sql: &mut String, values: &mut Vec<Value>) {
        if self.excluded {
            sql.push_str("NOT ");
        }
        match &self.test {
            Test::Read => {
                // Few are not read, and they have an index of their own.
                sql.push_str("(+d.message_id NOT IN (SELECT id FROM messages WHERE is_read = 0))");
            }
            Test::Flagged => write_those("flag = 1", sql),
            Test::HasAttachments => write_those("has_attachments = 1", sql),
            Test::InFolders(folders) => {
                write_those(&any_of("folder_id", folders.len()), sql);
                values.extend(folders.iter().map(|folder| Value::Integer(folder.raw())));
            }
            Test::InAccounts(accounts) => {
                sql.push('(');
                sql.push_str(&any_of("m.account_id", accounts.len()));
                sql.push(')');
                values.extend(accounts.iter().map(|id| Value::Text(id.to_string())));
            }
            Test::Received(ranges) => {
                let ranges_sql = vec!["d.received_at >= ? AND d.received_at < ?"; ranges.len()];
                sql.push('(');
                sql.push_str(&ranges_sql.join(" OR "));
                sql.push(')');
                values.extend(
                    ranges
                        .iter()
                        .flat_map(|range| [range.start, range.end])
                        .map(|time| Value::Integer(time.unix_millis())),
                );
            }
            Test::Larger(bytes) => {
                sql.push_str("(m.size > ?)");
                values.push(size(*bytes));
            }
            // An unknown size (-1) is not small.
            Test::Smaller(bytes) => {
                sql.push_str("(m.size >= 0 AND m.size < ?)");
                values.push(size(*bytes));
            }
            Test::Category(words) => {
                sql.push_str(
                    "EXISTS (SELECT 1 FROM search_categories AS c \
                     WHERE c.message_id = d.message_id AND instr(' ' || c.name, ' ' || ?) > 0)",
                );
                values.push(Value::Text(words.clone()));
            }
        }
    }

    /// Whether it looks each message up in the `messages` table.
    pub(crate) const fn reads_message(&self) -> bool {
        matches!(
            self.test,
            Test::InAccounts(_) | Test::Larger(_) | Test::Smaller(_)
        )
    }
}

/// Appends that it is one of the messages `condition` is true of.
///
/// The unary plus keeps SQLite from starting with those and sorting what it finds: the search goes
/// through the documents, the newest first, and stops when it has enough.
fn write_those(condition: &str, sql: &mut String) {
    sql.push_str("(+d.message_id IN (SELECT id FROM messages WHERE ");
    sql.push_str(condition);
    sql.push_str("))");
}

fn any_of(column: &str, count: usize) -> String {
    format!("{column} IN ({})", vec!["?"; count].join(", "))
}

fn size(bytes: u64) -> Value {
    Value::Integer(i64::try_from(bytes).unwrap_or(i64::MAX))
}

impl Places<'_> {
    /// The folders a name means: those with this name or role in any account ("inbox", "sent",
    /// "trash"), otherwise those whose name has a part that begins like it.
    #[must_use]
    pub fn folders_named(&self, name: &Text) -> Vec<FolderId> {
        let Some(needle) = Needle::new(name) else {
            return Vec::new();
        };
        let role = role_named(&fold(name.as_str()));
        let ids = |test: &dyn Fn(&Folder) -> bool| -> Vec<FolderId> {
            let found = self.folders.iter().filter(|folder| test(folder));
            found.map(|folder| folder.id).collect()
        };
        let exactly =
            ids(&|folder| role == Some(folder.role) || needle.is_all_of(folder.name.as_str()));
        if exactly.is_empty() {
            ids(&|folder| needle.is_in(folder.name.as_str()))
        } else {
            exactly
        }
    }

    /// The accounts a name means, by the name shown for them or their address.
    #[must_use]
    pub fn accounts_named(&self, name: &Text) -> Vec<AccountId> {
        let Some(needle) = Needle::new(name) else {
            return Vec::new();
        };
        self.accounts
            .iter()
            .filter(|account| {
                needle.is_in(account.display_name.as_str())
                    || needle.is_in(account.address.as_str())
            })
            .map(|account| account.id)
            .collect()
    }

    /// The user's own addresses, when `person` is the word "me".
    pub(crate) fn me(&self, person: &Text) -> Vec<&str> {
        if person.is_exact() || !person.as_str().eq_ignore_ascii_case("me") {
            return Vec::new();
        }
        let present = self
            .accounts
            .iter()
            .filter(|account| !account.removal_pending);
        present.map(|account| account.address.as_str()).collect()
    }
}

/// The names people know the well-known folders by, whatever the server calls them.
fn role_named(name: &str) -> Option<FolderRole> {
    match name {
        "inbox" => Some(FolderRole::Inbox),
        "draft" | "drafts" => Some(FolderRole::Drafts),
        "sent" | "sent items" | "sent mail" => Some(FolderRole::SentItems),
        "deleted" | "deleted items" | "trash" | "bin" => Some(FolderRole::DeletedItems),
        "junk" | "junk email" | "spam" => Some(FolderRole::JunkEmail),
        "archive" => Some(FolderRole::Archive),
        _ => None,
    }
}

/// The span of time a date filter asks for; `None` for a date the calendar has no place for.
pub(crate) fn time_of(filter: &Filter, calendar: &Calendar) -> Option<Span> {
    let days = |when: &When| when.days(calendar);
    let start = |day| calendar.start_of(day);
    Some(match filter {
        Filter::Before(when) => (None, Some(start(days(when)?.start)?)),
        Filter::After(when) => (Some(start(days(when)?.start)?), None),
        Filter::On(when) => {
            let days = days(when)?;
            (Some(start(days.start)?), Some(start(days.end)?))
        }
        _ => return None,
    })
}

/// All of time.
const ALWAYS: Range<Timestamp> =
    Timestamp::from_unix_millis(i64::MIN)..Timestamp::from_unix_millis(i64::MAX);

/// From a point in time up to, and without, another.
pub(crate) type Span = (Option<Timestamp>, Option<Timestamp>);

/// The parts of a query for the local index while they are collected.
#[derive(Default)]
struct Parts {
    /// Everything that has to match.
    wanted: Vec<String>,
    /// Who it can be from: a message is from one, so several mean any of them.
    from: Vec<String>,
    unwanted: Vec<String>,
    folders: Option<Vec<FolderId>>,
    accounts: Option<Vec<AccountId>>,
    days: Vec<Range<Timestamp>>,
    conditions: Vec<Condition>,
}

impl LocalQuery {
    /// Makes a query ready for the local index.
    ///
    /// All its items have to be true. Of what a message has only one of (`from:`, `in:`, `account:`,
    /// `on:`), several mean any of them.
    #[must_use]
    pub fn new(query: &Query, places: &Places<'_>, calendar: &Calendar) -> Self {
        let mut parts = Parts::default();
        let mut unexpressed = Vec::new();
        let mut period = ALWAYS;
        let mut tokens = 0;
        let mut limits = false;
        for (index, item) in query.items().iter().enumerate() {
            let done = match item.term() {
                Term::Unfinished(_) => Err(Reason::Empty),
                Term::Word(text) | Term::Phrase(text) => {
                    expression(None, text, &mut tokens).map(|expression| {
                        let side = if item.is_excluded() {
                            &mut parts.unwanted
                        } else {
                            &mut parts.wanted
                        };
                        side.push(expression);
                    })
                }
                Term::Filter(filter) => parts.filter(
                    filter,
                    item.is_excluded(),
                    places,
                    calendar,
                    (&mut period, &mut tokens),
                ),
            };
            match done {
                Ok(()) => limits = true,
                Err(reason) => unexpressed.push(Unexpressed {
                    item: index,
                    reason,
                }),
            }
        }
        if !parts.from.is_empty() {
            parts.wanted.push(format!("({})", parts.from.join(" OR ")));
        }
        let mut conditions = parts.conditions;
        let mut must = |test| {
            conditions.push(Condition {
                excluded: false,
                test,
            });
        };
        if let Some(folders) = parts.folders {
            must(Test::InFolders(folders));
        }
        if let Some(accounts) = parts.accounts {
            must(Test::InAccounts(accounts));
        }
        if let (Some(first), Some(last)) = (
            parts.days.iter().map(|range| range.start).min(),
            parts.days.iter().map(|range| range.end).max(),
        ) {
            period = period.start.max(first)..period.end.min(last);
            if parts.days.len() > 1 {
                must(Test::Received(parts.days));
            }
        }
        let docids = if period == ALWAYS {
            i64::MIN..i64::MAX
        } else {
            must(Test::Received(vec![period.clone()]));
            docids_near(&period)
        };
        let hidden = places
            .accounts
            .iter()
            .filter(|account| account.removal_pending);
        let hidden: Vec<AccountId> = hidden.map(|account| account.id).collect();
        if !hidden.is_empty() {
            conditions.push(Condition {
                excluded: true,
                test: Test::InAccounts(hidden),
            });
        }
        Self {
            wanted: (!parts.wanted.is_empty()).then(|| parts.wanted.join(" AND ")),
            unwanted: (!parts.unwanted.is_empty()).then(|| parts.unwanted.join(" OR ")),
            docids,
            conditions,
            limits,
            unexpressed,
        }
    }

    /// Whether it asks for anything. One that does not (nothing typed, or only `from:`) finds every
    /// message; the interface shows the folder instead.
    #[must_use]
    pub const fn limits_anything(&self) -> bool {
        self.limits
    }

    /// The items that did not count, and why.
    #[must_use]
    pub fn unexpressed(&self) -> &[Unexpressed] {
        &self.unexpressed
    }
}

impl Parts {
    /// Files one filter; `(period, tokens)` are the time the whole query is about and what it
    /// has used up.
    fn filter(
        &mut self,
        filter: &Filter,
        excluded: bool,
        places: &Places<'_>,
        calendar: &Calendar,
        (period, tokens): (&mut Range<Timestamp>, &mut usize),
    ) -> Result<(), Reason> {
        let test = match filter {
            Filter::From(text)
            | Filter::To(text)
            | Filter::Cc(text)
            | Filter::Subject(text)
            | Filter::Attachment(text) => {
                let column = match filter {
                    Filter::From(_) => "sender",
                    Filter::To(_) => "to_people",
                    Filter::Cc(_) => "cc_people",
                    Filter::Subject(_) => "subject",
                    _ => "attachments",
                };
                let is_person = matches!(filter, Filter::From(_) | Filter::To(_) | Filter::Cc(_));
                let me = if is_person {
                    places.me(text)
                } else {
                    Vec::new()
                };
                let expression = if me.is_empty() {
                    expression(Some(column), text, tokens)?
                } else {
                    let each: Result<Vec<_>, _> = me
                        .into_iter()
                        .map(|address| expression(Some(column), &Text::exact(address), tokens))
                        .collect();
                    format!("({})", each?.join(" OR "))
                };
                let side = if excluded {
                    &mut self.unwanted
                } else if matches!(filter, Filter::From(_)) {
                    &mut self.from
                } else {
                    &mut self.wanted
                };
                side.push(expression);
                return Ok(());
            }
            Filter::In(name) => {
                Needle::new(name).ok_or(Reason::Empty)?;
                let folders = places.folders_named(name);
                if !excluded {
                    self.folders.get_or_insert_default().extend(folders);
                    return Ok(());
                }
                Test::InFolders(folders)
            }
            Filter::Account(name) => {
                Needle::new(name).ok_or(Reason::Empty)?;
                let accounts = places.accounts_named(name);
                if !excluded {
                    self.accounts.get_or_insert_default().extend(accounts);
                    return Ok(());
                }
                Test::InAccounts(accounts)
            }
            Filter::Before(_) | Filter::After(_) | Filter::On(_) => {
                let (from, until) = time_of(filter, calendar).ok_or(Reason::Empty)?;
                let range = from.unwrap_or(ALWAYS.start)..until.unwrap_or(ALWAYS.end);
                match filter {
                    _ if excluded => Test::Received(vec![range]),
                    Filter::On(_) => {
                        self.days.push(range);
                        return Ok(());
                    }
                    _ => {
                        *period = period.start.max(range.start)..period.end.min(range.end);
                        return Ok(());
                    }
                }
            }
            Filter::Category(name) => {
                let needle = Needle::new(name).ok_or(Reason::Empty)?;
                let mut words = needle.tokens().join(" ");
                if !needle.is_prefix() {
                    // Names are kept with a space behind them.
                    words.push(' ');
                }
                Test::Category(words)
            }
            Filter::HasAttachment => Test::HasAttachments,
            Filter::Is(State::Flagged) => Test::Flagged,
            Filter::Is(State::Read) => Test::Read,
            Filter::Is(State::Unread) => {
                self.conditions.push(Condition {
                    excluded: !excluded,
                    test: Test::Read,
                });
                return Ok(());
            }
            Filter::Larger(bytes) => Test::Larger(*bytes),
            Filter::Smaller(bytes) => Test::Smaller(*bytes),
        };
        self.conditions.push(Condition { excluded, test });
        Ok(())
    }
}

/// Words in a row as an FTS5 phrase, in one column or in any.
fn expression(column: Option<&str>, text: &Text, used: &mut usize) -> Result<String, Reason> {
    let needle = Needle::new(text).ok_or(Reason::Empty)?;
    let count = needle.tokens().len();
    if *used + count > MAX_TOKENS {
        return Err(Reason::TooMuch);
    }
    *used += count;
    let column = column.map_or(String::new(), |column| format!("{{{column}}} : "));
    // Tokens are letters and digits: no quote, no space, nothing FTS5 reads as syntax.
    let star = if needle.is_prefix() { " *" } else { "" };
    Ok(format!("{column}\"{}\"{star}", needle.tokens().join(" ")))
}
