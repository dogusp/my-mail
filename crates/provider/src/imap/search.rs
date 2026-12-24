//! Finding messages at the server.
//!
//! **What the server cannot be asked is left out**, so it finds more and never less, and the caller looks at each message. Two
//! things only the parts of a message say, whether it has files and what they are called, and nobody but this module sees them:
//! they are looked at here.
//!
//! - A word is looked for as letters in a row, wherever they are: such a server knows no beginnings of words.
//! - Days are the server's own, by its clock, so two more are asked for on each side.
//! - Servers search one folder at a time. Every folder is asked, and of each the newest messages are taken.

use jiff::ToSpan as _;
use jiff::civil::Date;
use my_mail_imap::{
    Condition, Connection, FolderRef, ImapError, MailboxName, MessageRecord, Query, Term,
    UidValidity,
};
use my_mail_model::{Day, ServerId, Timestamp};
use my_mail_search::{self as search, Filter, State, Text};

use super::reading::file_names;
use super::{ImapMailbox, folders, ids, map, preview, validity_of};
use crate::error::ProviderError;
use crate::reading::{Found, Search};
use crate::sync::Placed;

/// The most messages one search gives.
const MOST_FOUND: usize = 200;
/// The most that are taken of one folder when all are searched.
const OF_A_FOLDER: usize = 50;
/// How many are looked at in one folder for the files they have.
const MOST_LOOKED_AT: usize = 1_000;
/// How many messages are read at a time.
const AT_ONCE: u64 = 100;
/// How many folders are searched.
const MOST_FOLDERS: usize = 300;
/// The most conditions, of the hundred one search may have.
const MOST_TERMS: usize = 90;
/// How far a day at the server can be from one here, the hours of the clocks around the world included.
const DAYS_APART: i64 = 2;

/// What is asked of the server, and what is looked at here.
#[derive(Debug, Default)]
struct Asked {
    conditions: Vec<Condition>,
    /// It has files, or not.
    has_files: Option<bool>,
    /// Letters in the name of a file; and whether they have to be there, or must not.
    file_names: Vec<(String, bool)>,
    terms: usize,
}

/// Text as it can be asked for; `None` when nothing in it can be found.
fn said(text: &Text) -> Option<String> {
    let clean: String = text
        .as_str()
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    // Marks alone are no words.
    clean
        .chars()
        .any(|letter| letter.is_alphanumeric() || !letter.is_ascii() && !letter.is_whitespace())
        .then_some(clean)
}

/// The pieces of a text between its words of one letter; the text itself when it has no others.
///
/// A server that searches by a list of words may leave those out of it (Dovecot does), and then finds nothing where one is asked
/// for. Asked for what is around them it finds more than was meant, and the caller looks at each message.
fn pieces(said: String) -> Vec<String> {
    let is_short = |word: &str| word.len() == 1;
    let pieces: Vec<String> = said
        .split(' ')
        .collect::<Vec<_>>()
        .split(|word| is_short(word))
        .filter(|words| !words.is_empty())
        .map(|words| words.join(" "))
        .collect();
    if pieces.is_empty() {
        vec![said]
    } else {
        pieces
    }
}

/// The longest of the pieces: one term, where any of several would do.
fn longest(said: String) -> Option<String> {
    pieces(said).into_iter().max_by_key(String::len)
}

fn day(date: Date, more: i64) -> Option<Day> {
    let date = date.checked_add(more.days()).ok()?;
    let year = u16::try_from(date.year()).ok()?;
    Day::new(
        year,
        u8::try_from(date.month()).ok()?,
        u8::try_from(date.day()).ok()?,
    )
}

/// The user's own addresses, when the word means the user.
fn me<'a>(search: &Search<'a>, text: &Text) -> Vec<&'a str> {
    if text.is_exact() || !text.as_str().eq_ignore_ascii_case("me") {
        return Vec::new();
    }
    let present = search
        .places
        .accounts
        .iter()
        .filter(|account| !account.removal_pending);
    present.map(|account| account.address.as_str()).collect()
}

/// A person, each way the query can mean one.
fn person(search: &Search<'_>, text: &Text, term: fn(String) -> Term, excluded: bool) -> Vec<Term> {
    let me = me(search, text);
    if me.is_empty() {
        let said = said(text);
        // Whom nobody wants to see is asked for exactly, or others would be missing.
        let said = if excluded {
            said
        } else {
            said.and_then(longest)
        };
        return said.map(term).into_iter().collect();
    }
    me.into_iter()
        .map(|address| term(address.to_owned()))
        .collect()
}

impl Asked {
    fn of(search: &Search<'_>) -> Self {
        let mut asked = Self::default();
        let mut from: Vec<Term> = Vec::new();
        let mut on: Option<(Date, Date)> = None;
        for item in search.query.items() {
            let excluded = item.is_excluded();
            match item.term() {
                search::Term::Unfinished(_) => {}
                search::Term::Word(text) | search::Term::Phrase(text) => {
                    asked.text(text, Term::Anywhere, excluded);
                }
                // A message is from one, so several mean any of them.
                search::Term::Filter(Filter::From(text)) if !excluded => {
                    from.extend(person(search, text, Term::From, false));
                }
                search::Term::Filter(Filter::On(when)) => {
                    if let Some(days) = when.days(search.calendar).filter(|_| !excluded) {
                        on = Some(match on {
                            Some((first, last)) => (first.min(days.start), last.max(days.end)),
                            None => (days.start, days.end),
                        });
                    }
                }
                search::Term::Filter(filter) => asked.filter(search, filter, excluded),
            }
        }
        asked.add(from, false);
        if let Some((first, end)) = on {
            asked.add(
                day(first, -DAYS_APART)
                    .map(Term::Since)
                    .into_iter()
                    .collect(),
                false,
            );
            asked.add(
                day(end, DAYS_APART).map(Term::Before).into_iter().collect(),
                false,
            );
        }
        asked
    }

    /// Adds a condition: any of these, or none of them.
    fn add(&mut self, mut terms: Vec<Term>, excluded: bool) {
        if terms.is_empty() || self.terms + terms.len() > MOST_TERMS {
            return;
        }
        self.terms += terms.len();
        if excluded {
            self.conditions
                .extend(terms.into_iter().map(Condition::Not));
        } else if terms.len() == 1 {
            self.conditions.extend(terms.pop().map(Condition::Is));
        } else {
            self.conditions.push(Condition::AnyOf(terms));
        }
    }

    /// Adds a text that is there, or that is not. What is not wanted is asked for exactly, or more would be missing.
    fn text(&mut self, text: &Text, term: fn(String) -> Term, excluded: bool) {
        let Some(said) = said(text) else {
            return;
        };
        let pieces = if excluded { vec![said] } else { pieces(said) };
        for piece in pieces {
            self.add(vec![term(piece)], excluded);
        }
    }

    fn filter(&mut self, search: &Search<'_>, filter: &Filter, excluded: bool) {
        match filter {
            Filter::From(text) => self.add(person(search, text, Term::From, excluded), excluded),
            Filter::To(text) => self.add(person(search, text, Term::To, excluded), excluded),
            Filter::Cc(text) => self.add(person(search, text, Term::Cc, excluded), excluded),
            Filter::Subject(text) => {
                self.text(text, Term::Subject, excluded);
            }
            Filter::Attachment(text) => {
                if let Some(name) = said(text) {
                    self.file_names.push((name.to_lowercase(), !excluded));
                }
            }
            Filter::HasAttachment => self.has_files = Some(!excluded),
            Filter::Is(State::Read) => self.add(vec![Term::Seen(!excluded)], false),
            Filter::Is(State::Unread) => self.add(vec![Term::Seen(excluded)], false),
            Filter::Is(State::Flagged) => self.add(vec![Term::Flagged(!excluded)], false),
            // What is not before a day is after it, and the days around it are asked for either way.
            Filter::Before(when) | Filter::After(when) => {
                let Some(days) = when.days(search.calendar) else {
                    return;
                };
                let term = if matches!(filter, Filter::Before(_)) == excluded {
                    day(days.start, -DAYS_APART).map(Term::Since)
                } else {
                    day(days.start, DAYS_APART).map(Term::Before)
                };
                self.add(term.into_iter().collect(), false);
            }
            Filter::Larger(bytes) => {
                if let Some(bytes) = u32::try_from(*bytes).ok().filter(|_| !excluded) {
                    self.add(vec![Term::Larger(bytes)], false);
                }
            }
            // Which folders and accounts are searched is the caller's choice, and the rest he sees himself.
            Filter::In(_)
            | Filter::Account(_)
            | Filter::Category(_)
            | Filter::Smaller(_)
            | Filter::On(_) => {}
        }
    }

    const fn looks_at_files(&self) -> bool {
        self.has_files.is_some() || !self.file_names.is_empty()
    }

    fn is_nothing(&self) -> bool {
        self.conditions.is_empty() && !self.looks_at_files()
    }

    /// Whether the files of a message are as they were asked for.
    fn admits(&self, record: &MessageRecord, placed: &Placed) -> bool {
        if self
            .has_files
            .is_some_and(|has| has != placed.message.has_attachments)
        {
            return false;
        }
        if self.file_names.is_empty() {
            return true;
        }
        // One nobody can describe may be the one that is looked for.
        let Some(names) = file_names(record) else {
            return true;
        };
        let names: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
        self.file_names
            .iter()
            .all(|(wanted, has)| names.iter().any(|name| name.contains(wanted)) == *has)
    }
}

/// What one folder gave.
struct InFolder {
    token: ServerId,
    name: MailboxName,
    validity: UidValidity,
    found: Vec<(MessageRecord, Placed)>,
    is_cut: bool,
}

impl ImapMailbox {
    /// Searches the mailbox, or one of its folders. What the server cannot be asked is not left out of what is found: the caller
    /// looks at each message.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; "not found" when the folder is gone. When all folders are searched, one that cannot be is left out,
    /// and [`Found::is_cut`] says that there may be more.
    pub async fn search(
        &self,
        search: Search<'_>,
        folder: Option<&ServerId>,
    ) -> Result<Found, ProviderError> {
        let asked = Asked::of(&search);
        if asked.is_nothing() {
            return Ok(Found::default());
        }
        let mut found: Vec<InFolder> = Vec::new();
        let mut is_cut = false;
        let mut connection;
        if let Some(token) = folder {
            let place = self.place(token)?;
            connection = self.connection_for(&place.name).await?;
            found.push(in_folder(&mut connection, token, &place.name, &asked, MOST_FOUND).await?);
        } else {
            connection = self.connection().await?;
            let mut all = connection.folders().await?;
            all.retain(|folder| folder.selectable && !folders::is_view(folder));
            all.sort_by_key(|folder| !(folder.name.is_inbox() || folder.role.is_some()));
            is_cut = all.len() > MOST_FOLDERS;
            let mut refused = None;
            for folder in all.iter().take(MOST_FOLDERS) {
                let Some(token) = ids::path_of(folder).and_then(|path| self.paths.token(&path))
                else {
                    continue;
                };
                match in_folder(&mut connection, &token, &folder.name, &asked, OF_A_FOLDER).await {
                    Ok(more) => found.push(more),
                    Err(
                        error @ (ImapError::NotFound(_)
                        | ImapError::AccessDenied(_)
                        | ImapError::Refused(_)
                        | ImapError::Unavailable(_)
                        | ImapError::Incomplete
                        | ImapError::NoUids),
                    ) => {
                        tracing::debug!(%error, "a folder could not be searched");
                        refused = Some(error);
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            if let Some(error) = refused {
                if found.is_empty() {
                    return Err(error.into());
                }
                is_cut = true;
            }
        }
        is_cut |= found.iter().any(|folder| folder.is_cut);
        is_cut |= keep_newest(&mut found);
        let mut messages = Vec::new();
        for folder in found.iter_mut().filter(|folder| !folder.found.is_empty()) {
            let at = FolderRef {
                name: &folder.name,
                validity: folder.validity,
            };
            let records: Vec<MessageRecord> = folder
                .found
                .iter()
                .map(|(record, _)| record.clone())
                .collect();
            let words = preview::of(&mut connection, at, &records).await?;
            messages.extend(folder.found.iter().map(|(record, _)| {
                map::placed(
                    &folder.token,
                    folder.validity,
                    record,
                    words.get(&record.uid),
                )
            }));
        }
        messages.sort_by_key(|placed| std::cmp::Reverse(when(placed)));
        Ok(Found { messages, is_cut })
    }
}

fn when(placed: &Placed) -> Timestamp {
    let message = &placed.message;
    message.sent_at.unwrap_or(message.received_at)
}

/// Leaves only as many as a search gives. Whether there were more.
fn keep_newest(found: &mut [InFolder]) -> bool {
    let mut times: Vec<Timestamp> = found
        .iter()
        .flat_map(|folder| folder.found.iter().map(|(_, placed)| when(placed)))
        .collect();
    if times.len() <= MOST_FOUND {
        return false;
    }
    times.sort_unstable_by_key(|time| std::cmp::Reverse(*time));
    let oldest = times[MOST_FOUND - 1];
    let mut room = MOST_FOUND;
    for folder in found {
        folder.found.retain(|(_, placed)| {
            let stays = when(placed) >= oldest && room > 0;
            room -= usize::from(stays);
            stays
        });
    }
    true
}

/// The newest messages of a folder that are as asked for, at most `most`.
async fn in_folder(
    connection: &mut Connection,
    token: &ServerId,
    name: &MailboxName,
    asked: &Asked,
    most: usize,
) -> Result<InFolder, ImapError> {
    let validity = validity_of(connection, name).await?;
    let at = FolderRef { name, validity };
    let looked_at = if asked.looks_at_files() {
        MOST_LOOKED_AT
    } else {
        most
    };
    // One more says whether there are more.
    let newest = u32::try_from(looked_at + 1).ok();
    let query = Query {
        conditions: asked.conditions.clone(),
        newest,
    };
    let uids = connection.search(at, &query).await?;
    let mut rest = uids.split_newest(looked_at as u64).0;
    let mut result = InFolder {
        token: token.clone(),
        name: name.clone(),
        validity,
        found: Vec::new(),
        is_cut: rest.len() < uids.len(),
    };
    while !rest.is_empty() {
        if result.found.len() >= most {
            result.is_cut = true;
            break;
        }
        let (mut now, older) = rest.split_newest(AT_ONCE);
        rest = older;
        // What does not fit into memory at once is left for another time, as long as it goes on.
        while !now.is_empty() {
            let batch = connection.messages(at, &now).await?;
            result.is_cut |= !batch.unreadable.is_empty();
            for record in batch.found {
                let placed = map::placed(token, validity, &record, None);
                if !record.flags.deleted && asked.admits(&record, &placed) {
                    result.found.push((record, placed));
                }
            }
            if batch.left.len() >= now.len() {
                result.is_cut = true;
                break;
            }
            now = batch.left;
        }
    }
    if result.found.len() > most {
        result
            .found
            .sort_by_key(|(record, _)| std::cmp::Reverse(record.uid));
        result.found.truncate(most);
        result.is_cut = true;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use my_mail_search::{Calendar, Places};

    use super::*;

    fn asked(text: &str) -> Asked {
        let now = "2026-03-10T12:00[UTC]".parse().unwrap();
        Asked::of(&Search {
            query: &search::Query::parse(text),
            places: &Places {
                accounts: &[],
                folders: &[],
            },
            calendar: &Calendar::at(&now, jiff::civil::Weekday::Monday),
        })
    }

    fn text(text: &str) -> String {
        text.to_owned()
    }

    fn march(day: u8) -> Day {
        Day::new(2026, 3, day).unwrap()
    }

    #[test]
    fn a_query_is_said_in_the_servers_words() {
        use Condition::{AnyOf, Is, Not};
        for (query, conditions) in [
            (
                "budget \"next  year\" -draft",
                vec![
                    Is(Term::Anywhere(text("budget"))),
                    Is(Term::Anywhere(text("next year"))),
                    Not(Term::Anywhere(text("draft"))),
                ],
            ),
            (
                "from:ann from:bob to:cem cc:me subject:q4",
                vec![
                    Is(Term::To(text("cem"))),
                    Is(Term::Cc(text("me"))),
                    Is(Term::Subject(text("q4"))),
                    AnyOf(vec![Term::From(text("ann")), Term::From(text("bob"))]),
                ],
            ),
            // Words of one letter are not on every server's list.
            (
                "\"plan b for you\" subject:\"number 2\" from:\"J Smith\"",
                vec![
                    Is(Term::Anywhere(text("plan"))),
                    Is(Term::Anywhere(text("for you"))),
                    Is(Term::Subject(text("number"))),
                    Is(Term::From(text("Smith"))),
                ],
            ),
            (
                "-\"plan b\" -from:\"J Smith\" x \"\u{4e2d} \u{6587}\"",
                vec![
                    Not(Term::Anywhere(text("plan b"))),
                    Not(Term::From(text("J Smith"))),
                    Is(Term::Anywhere(text("x"))),
                    Is(Term::Anywhere(text("\u{4e2d} \u{6587}"))),
                ],
            ),
            ("-from:ann", vec![Not(Term::From(text("ann")))]),
            (
                "is:unread is:flagged -is:read",
                vec![
                    Is(Term::Seen(false)),
                    Is(Term::Flagged(true)),
                    Is(Term::Seen(false)),
                ],
            ),
            ("after:2026-03-05", vec![Is(Term::Since(march(3)))]),
            ("-after:2026-03-05", vec![Is(Term::Before(march(7)))]),
            ("before:2026-03-05", vec![Is(Term::Before(march(7)))]),
            ("-before:2026-03-05", vec![Is(Term::Since(march(3)))]),
            (
                "on:2026-03-05 on:2026-03-08",
                vec![Is(Term::Since(march(3))), Is(Term::Before(march(11)))],
            ),
            ("-on:2026-03-05", vec![]),
            ("larger:2kb", vec![Is(Term::Larger(2_000))]),
            ("-larger:2kb smaller:5kb category:Red in:inbox", vec![]),
            ("... is:unr", vec![]),
            ("\u{1f389}", vec![Is(Term::Anywhere(text("\u{1f389}")))]),
        ] {
            let mut said = asked(query).conditions;
            if let Some(Is(Term::Larger(bytes))) = said.first_mut() {
                // A thousand or 1024: the query decides.
                *bytes = *bytes / 1_000 * 1_000;
            }
            assert_eq!(said, conditions, "{query}");
        }
    }

    #[test]
    fn files_are_looked_at_here() {
        let both = asked("has:attachment attachment:Report -attachment:draft");
        assert_eq!(both.has_files, Some(true));
        assert_eq!(
            both.file_names,
            [(text("report"), true), (text("draft"), false)]
        );
        assert!(both.conditions.is_empty() && !both.is_nothing());
        assert!(asked("category:Red").is_nothing());
    }

    #[test]
    fn a_long_query_stays_within_the_limit() {
        let words: Vec<String> = (0..200).map(|number| format!("w{number}")).collect();
        assert_eq!(asked(&words.join(" ")).conditions.len(), MOST_TERMS);
    }
}
