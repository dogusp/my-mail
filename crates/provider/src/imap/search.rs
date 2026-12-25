//! Finding messages at the server.
//!
//! **What the server cannot be asked is left out**, so it finds more and never less, and the caller looks at each message. Two
//! things only the parts of a message say, whether it has files and what they are called, and nobody but this module sees them:
//! they are looked at here.
//!
//! - A word is looked for as letters in a row, wherever they are: such a server knows no beginnings of words.
//! - Days are the server's own, by its clock, so two more are asked for on each side.
//! - Whom a message is from and to, and its subject, are looked at here again: a server finds `joanna` for `from:ann`.
//! - What somebody does not want to see is never left to the server, which would leave out a party for `-art` and every mail for
//!   `-plain`. It is only asked which of the messages it found have those letters, and the texts of these are read and looked at here.
//!   What stands over a message is looked at here in each.
//! - Servers search one folder at a time. Of every folder the newest messages are taken, then of all of them the newest, and the next
//!   page goes on in each folder where that ended. Where the labels of a Gmail account are followed ([`super::labelled`]), these are the three that hold every
//!   message once, and a folder of a label is All Mail with one condition more. When a server is slow, a page ends after some time, with folders left for the next.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use jiff::ToSpan as _;
use jiff::civil::Date;
use my_mail_imap::{
    Condition, Connection, FolderRef, ImapError, MailboxName, MessageRecord, Query, Term, Uid,
    UidSet, UidValidity,
};
use my_mail_model::{Day, Mailbox, Place as Label, ServerId, Timestamp};
use my_mail_search::{self as search, Filter, Headers, State, Text};
use tokio::time::Instant;

use super::labelled::{Holder, Labelled, Target};
use super::reading::file_names;
use super::{ImapMailbox, NAME, folders, ids, map, preview, validity_of};
use crate::error::ProviderError;
use crate::reading::{Found, Rest, Search, SearchOn};
use crate::sync::Placed;

/// The most messages given at once.
const MOST_FOUND: usize = 200;
/// The most that are taken of one folder when all are searched.
const OF_A_FOLDER: usize = 50;
/// How many are looked at in one folder for the files they have.
const MOST_LOOKED_AT: usize = 1_000;
/// How many messages are read at a time.
const AT_ONCE: u64 = 100;
/// How long a page may take before the folders that were not looked in yet are left for the next.
const LONG_ENOUGH: Duration = Duration::from_secs(10);
/// How much of a text is read to see whether an unwanted word is in it: as good as all of what people write.
const TEXT_READ: usize = 64 * 1024;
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
    /// Somebody or a subject nobody wants to see: the server is not asked, and each message is looked at here.
    without: bool,
    /// Letters of words nobody wants to see. A message without any of them is fine, and one with some is read.
    unwanted: Vec<Term>,
    terms: usize,
}

/// A folder and how far it was searched.
#[derive(Clone, PartialEq, Eq)]
struct Place {
    token: ServerId,
    name: MailboxName,
    /// It goes on below this message; `None` from the newest on.
    below: Option<(UidValidity, Uid)>,
    /// The labels its messages have to have, and those they must not.
    labels: Vec<(Label, bool)>,
}

impl Place {
    fn holder(holder: &Holder, labels: Vec<(Label, bool)>) -> Self {
        Self {
            token: holder.token.clone(),
            name: holder.name.clone(),
            below: None,
            labels,
        }
    }

    /// Where the messages are that a folder shows; `None` for one that is not there.
    fn labelled(labelled: &Labelled, folder: &ServerId) -> Option<Self> {
        let Target(place) = labelled.target(folder)?;
        let labels = match place {
            None => [Label::Inbox, Label::Sent, Label::Drafts, Label::Snoozed]
                .map(|place| (place, false))
                .to_vec(),
            // They are folders.
            Some(Label::Spam | Label::Bin) => Vec::new(),
            Some(place) => vec![(place, true)],
        };
        Some(Self::holder(labelled.holder_of(place)?, labels))
    }
}

/// The folders a search has not finished.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SearchRest {
    places: Vec<Place>,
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
fn person(search: &Search<'_>, text: &Text, term: fn(String) -> Term) -> Vec<Term> {
    let me = me(search, text);
    if me.is_empty() {
        let said = said(text).and_then(longest);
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
                search::Term::Word(text) | search::Term::Phrase(text) if excluded => {
                    asked
                        .unwanted
                        .extend(said(text).and_then(longest).map(Term::Anywhere));
                }
                search::Term::Word(text) | search::Term::Phrase(text) => {
                    asked.text(text, Term::Anywhere);
                }
                // A message is from one, so several mean any of them.
                search::Term::Filter(Filter::From(text)) if !excluded => {
                    from.extend(person(search, text, Term::From));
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
        asked.add(from);
        if let Some((first, end)) = on {
            asked.add(
                day(first, -DAYS_APART)
                    .map(Term::Since)
                    .into_iter()
                    .collect(),
            );
            asked.add(day(end, DAYS_APART).map(Term::Before).into_iter().collect());
        }
        asked
    }

    /// Adds a condition: any of these.
    fn add(&mut self, mut terms: Vec<Term>) {
        if terms.is_empty() || self.terms + terms.len() > MOST_TERMS {
            return;
        }
        self.terms += terms.len();
        if terms.len() == 1 {
            self.conditions.extend(terms.pop().map(Condition::Is));
        } else {
            self.conditions.push(Condition::AnyOf(terms));
        }
    }

    /// Adds a text that is there.
    fn text(&mut self, text: &Text, term: fn(String) -> Term) {
        let Some(said) = said(text) else {
            return;
        };
        for piece in pieces(said) {
            self.add(vec![term(piece)]);
        }
    }

    fn filter(&mut self, search: &Search<'_>, filter: &Filter, excluded: bool) {
        match filter {
            Filter::From(text) | Filter::To(text) | Filter::Cc(text) | Filter::Subject(text)
                if excluded =>
            {
                self.without |= said(text).is_some();
            }
            Filter::From(text) => self.add(person(search, text, Term::From)),
            Filter::To(text) => self.add(person(search, text, Term::To)),
            Filter::Cc(text) => self.add(person(search, text, Term::Cc)),
            Filter::Subject(text) => self.text(text, Term::Subject),
            Filter::Attachment(text) => {
                if let Some(name) = said(text) {
                    self.file_names.push((name.to_lowercase(), !excluded));
                }
            }
            Filter::HasAttachment => self.has_files = Some(!excluded),
            Filter::Is(State::Read) => self.add(vec![Term::Seen(!excluded)]),
            Filter::Is(State::Unread) => self.add(vec![Term::Seen(excluded)]),
            Filter::Is(State::Flagged) => self.add(vec![Term::Flagged(!excluded)]),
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
                self.add(term.into_iter().collect());
            }
            Filter::Larger(bytes) => {
                if let Some(bytes) = u32::try_from(*bytes).ok().filter(|_| !excluded) {
                    self.add(vec![Term::Larger(bytes)]);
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
        self.conditions.is_empty()
            && !self.looks_at_files()
            && !self.without
            && self.unwanted.is_empty()
    }

    /// Whether the people, the subject and the files of a message are as they were asked for.
    fn admits(&self, search: &Search<'_>, record: &MessageRecord, placed: &Placed) -> bool {
        let from = senders(placed);
        if !search::names(search.query, &headers(placed, &from), search.places) {
            return false;
        }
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

/// Who a message is from, and who sent it for them.
fn senders(placed: &Placed) -> Vec<Mailbox> {
    let message = &placed.message;
    let sender = message.sender.iter();
    message.from.iter().chain(sender).cloned().collect()
}

fn headers<'a>(placed: &'a Placed, from: &'a [Mailbox]) -> Headers<'a> {
    Headers {
        subject: placed.message.subject.as_str(),
        from,
        to: &placed.message.to,
        cc: &placed.message.cc,
    }
}

/// Which of these messages, at most a few hundred, may have something nobody wants to see in their text; `None`: any may.
async fn doubtful(
    connection: &mut Connection,
    at: FolderRef<'_>,
    asked: &Asked,
    uids: UidSet,
) -> Result<Option<UidSet>, ImapError> {
    // One more says which messages.
    if asked.unwanted.len() >= MOST_TERMS {
        return Ok(None);
    }
    let query = Query {
        conditions: vec![
            Condition::Is(Term::Uids(uids)),
            Condition::AnyOf(asked.unwanted.clone()),
        ],
        newest: None,
    };
    connection.search(at, &query).await.map(Some)
}

/// Takes out of `found` what has a word nobody wants to see. What stands over a message is looked at in each, as a server can miss a
/// word in a subject that is encoded; its text only where the server found the letters. Of a text that is not given, or is longer
/// than anybody writes, the message stays: it is rather one too many than one that is missing without a word.
async fn without_unwanted(
    connection: &mut Connection,
    at: FolderRef<'_>,
    search: &Search<'_>,
    asked: &Asked,
    found: Vec<(MessageRecord, Placed)>,
) -> Result<Vec<(MessageRecord, Placed)>, ImapError> {
    if asked.unwanted.is_empty() || found.is_empty() {
        return Ok(found);
    }
    let uids = found.iter().map(|(record, _)| record.uid).collect();
    let doubtful = doubtful(connection, at, asked, uids).await?;
    let read: Vec<&MessageRecord> = found
        .iter()
        .map(|(record, _)| record)
        .filter(|record| {
            doubtful
                .as_ref()
                .is_none_or(|doubtful| doubtful.contains(record.uid))
        })
        .collect();
    let texts = if read.is_empty() {
        HashMap::new()
    } else {
        preview::texts(connection, at, &read, TEXT_READ).await?
    };
    wanted(search.query.clone(), found, texts).await
}

/// Those of `found` in which nothing is unwanted. Looking through many long texts takes a while: it is not done where everything
/// else waits for it.
async fn wanted(
    query: search::Query,
    found: Vec<(MessageRecord, Placed)>,
    texts: HashMap<Uid, String>,
) -> Result<Vec<(MessageRecord, Placed)>, ImapError> {
    let is_wanted = move |(record, placed): &(MessageRecord, Placed)| {
        let from = senders(placed);
        let files = file_names(record).unwrap_or_default();
        let text = texts.get(&record.uid).map_or("", String::as_str);
        !search::has_unwanted(&query, &headers(placed, &from), &files, text)
    };
    tokio::task::spawn_blocking(move || found.into_iter().filter(is_wanted).collect())
        .await
        .map_err(|_| ImapError::Interrupted)
}

/// What one folder gave.
struct InFolder {
    place: Place,
    validity: UidValidity,
    /// The newest first.
    found: Vec<(MessageRecord, Placed)>,
    /// How many of them are given.
    taken: usize,
    /// The oldest message that was looked at, when there are older ones.
    more_below: Option<Uid>,
    is_cut: bool,
}

impl InFolder {
    /// The newest message that is not given.
    fn next(&self) -> Option<Timestamp> {
        let (_, placed) = self.found.get(self.taken)?;
        Some(placed.message.received_at)
    }

    /// The place where it goes on, and the date of what comes there when that can be told; `None` at its end.
    fn rest(&self) -> Option<(Place, Option<Timestamp>)> {
        let last = self.taken.checked_sub(1).and_then(|at| self.found.get(at));
        let (below, reached) = if self.taken < self.found.len() {
            let below = last.map(|(record, _)| (self.validity, record.uid));
            (below.or(self.place.below), self.next())
        } else {
            let below = Some((self.validity, self.more_below?));
            (below, last.map(|(_, placed)| placed.message.received_at))
        };
        let place = Place {
            below,
            ..self.place.clone()
        };
        Some((place, reached))
    }
}

/// Whether the failure is this folder's alone.
const fn is_the_folders(error: &ImapError) -> bool {
    matches!(
        error,
        ImapError::NotFound(_)
            | ImapError::AccessDenied(_)
            | ImapError::Refused(_)
            | ImapError::Unavailable(_)
            | ImapError::Incomplete
            | ImapError::NoUids
    )
}

impl ImapMailbox {
    /// Whether a mail server knows anything of the query.
    pub(crate) fn can_search(search: Search<'_>) -> bool {
        !Asked::of(&search).is_nothing()
    }

    /// Searches the mailbox, or one of its folders, from the beginning or where it ended. What the server cannot be asked is not left
    /// out of what is found: the caller looks at each message.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; "not found" when the folder is gone. When all folders are searched, one that cannot be is left out,
    /// and [`Found::is_cut`] says that there may be more.
    pub async fn search(
        &self,
        search: Search<'_>,
        folder: Option<&ServerId>,
        after: Option<&SearchOn>,
    ) -> Result<Found, ProviderError> {
        let asked = Asked::of(&search);
        if asked.is_nothing() {
            return Ok(Found::default());
        }
        let labelled = self.labelled_now().await?;
        let mut connection;
        let mut is_cut = false;
        let mut places = match after {
            Some(SearchOn(Rest::Imap(rest))) => {
                connection = self.connection().await?;
                rest.places.clone()
            }
            _ if let Some((labelled, token)) = labelled.as_deref().zip(folder) => {
                let place = Place::labelled(labelled, token);
                let place = place.ok_or(ProviderError::Gone(NAME))?;
                connection = self.connection_for(&place.name).await?;
                vec![place]
            }
            _ if let Some(token) = folder => {
                let name = self.place(token)?.name;
                connection = self.connection_for(&name).await?;
                vec![Place {
                    token: token.clone(),
                    name,
                    below: None,
                    labels: Vec::new(),
                }]
            }
            _ if let Some(labelled) = &labelled => {
                connection = self.connection().await?;
                let holders = labelled.holders().iter();
                holders
                    .map(|holder| Place::holder(holder, Vec::new()))
                    .collect()
            }
            _ => {
                connection = self.connection().await?;
                let (places, all) = self.searchable(&mut connection).await?;
                is_cut = !all;
                places
            }
        };
        let most = if folder.is_some() || places.len() == 1 {
            MOST_FOUND
        } else {
            OF_A_FOLDER
        };
        let looking = Looking {
            search,
            asked: &asked,
            labelled,
            most,
        };
        let mut found: Vec<InFolder> = Vec::new();
        let mut refused = None;
        let started = Instant::now();
        let mut looked_in = 0;
        for place in &places {
            if looked_in > 0 && started.elapsed() >= LONG_ENOUGH {
                break;
            }
            looked_in += 1;
            match in_folder(&mut connection, place, &looking).await {
                Ok(more) => found.push(more),
                Err(error) if folder.is_none() && is_the_folders(&error) => {
                    tracing::debug!(%error, "a folder could not be searched");
                    refused = Some(error);
                }
                Err(error) => return Err(error.into()),
            }
        }
        // Those that were not looked in are the first of the next page.
        let mut rest = places.split_off(looked_in);
        is_cut |= refused.is_some() || found.iter().any(|folder| folder.is_cut);
        if let Some(error) = refused
            && found.is_empty()
            && rest.is_empty()
            && after.is_none()
        {
            return Err(error.into());
        }
        take_newest(&mut found);
        // The date where the rest begins in each folder: one that nobody can tell may be of any.
        let mut dates: Vec<Option<Timestamp>> = rest.iter().map(|_| None).collect();
        for (place, date) in found.iter().filter_map(InFolder::rest) {
            rest.push(place);
            dates.push(date);
        }
        let dates: Option<Vec<Timestamp>> = dates.into_iter().collect();
        let messages = given(&mut connection, looking.labelled.as_deref(), &found).await?;
        Ok(Found {
            messages,
            is_cut,
            next: (!rest.is_empty()).then_some(SearchOn(Rest::Imap(SearchRest { places: rest }))),
            reached: dates.and_then(|dates| dates.into_iter().max()),
        })
    }

    /// Every folder that has mail of its own, those people use most first; and whether they are all. One that was made a moment ago
    /// has no token before the next round of the folder list.
    async fn searchable(
        &self,
        connection: &mut Connection,
    ) -> Result<(Vec<Place>, bool), ProviderError> {
        let mut all = connection.folders().await?;
        all.retain(|folder| folder.selectable && !folders::is_view(folder));
        all.sort_by_key(|folder| !(folder.name.is_inbox() || folder.role.is_some()));
        let count = all.len();
        let places = all.into_iter().filter_map(|folder| {
            let path = ids::path_of(&folder)?;
            Some(Place {
                token: self.paths.token(&path)?,
                name: folder.name,
                below: None,
                labels: Vec::new(),
            })
        });
        let places: Vec<Place> = places.collect();
        let is_all = places.len() == count;
        Ok((places, is_all))
    }
}

fn when(placed: &Placed) -> Timestamp {
    let message = &placed.message;
    message.sent_at.unwrap_or(message.received_at)
}

/// Takes as many as are given at once, the newest of all folders. In a folder the order is the one they came in, so that each can go on
/// where it ended.
fn take_newest(found: &mut [InFolder]) {
    for _ in 0..MOST_FOUND {
        let newest = found
            .iter_mut()
            .filter(|folder| folder.next().is_some())
            .max_by_key(|folder| folder.next());
        let Some(folder) = newest else { return };
        folder.taken += 1;
    }
}

/// The messages that are given, with their first words, those sent last first.
async fn given(
    connection: &mut Connection,
    labelled: Option<&Labelled>,
    found: &[InFolder],
) -> Result<Vec<Placed>, ProviderError> {
    let mut messages = Vec::new();
    for folder in found.iter().filter(|folder| folder.taken > 0) {
        let at = FolderRef {
            name: &folder.place.name,
            validity: folder.validity,
        };
        let records: Vec<MessageRecord> = folder
            .found
            .iter()
            .take(folder.taken)
            .map(|(record, _)| record.clone())
            .collect();
        let words = preview::of(connection, at, &records).await?;
        messages.extend(records.iter().filter_map(|record| {
            let words = words.get(&record.uid);
            let token = &folder.place.token;
            map::placed_by(labelled, token, folder.validity, record, words)
        }));
    }
    messages.sort_by_key(|placed| std::cmp::Reverse(when(placed)));
    Ok(messages)
}

/// What is looked for in every folder.
struct Looking<'a> {
    search: Search<'a>,
    asked: &'a Asked,
    labelled: Option<Arc<Labelled>>,
    /// How many messages of a folder.
    most: usize,
}

/// The newest messages of a folder that are as asked for, at most so many, from where the page before ended.
async fn in_folder(
    connection: &mut Connection,
    place: &Place,
    looking: &Looking<'_>,
) -> Result<InFolder, ImapError> {
    let Looking {
        search,
        asked,
        labelled,
        most,
    } = looking;
    let (labelled, most) = (labelled.as_deref(), *most);
    let validity = validity_of(connection, &place.name).await?;
    let mut result = InFolder {
        place: place.clone(),
        validity,
        found: Vec::new(),
        taken: 0,
        more_below: None,
        is_cut: false,
    };
    let mut conditions = asked.conditions.clone();
    for (label, has) in &place.labels {
        let label = labelled.and_then(|labelled| labelled.label_of(*label));
        match label.map(Term::Label) {
            Some(label) if *has => conditions.push(Condition::Is(label)),
            Some(label) => conditions.push(Condition::Not(label)),
            // No message has a label that is not there.
            None if *has => return Ok(result),
            None => {}
        }
    }
    if let Some((before, below)) = place.below {
        if before != validity {
            // The messages have other numbers now: where it ended cannot be told.
            result.is_cut = true;
            return Ok(result);
        }
        let (Some(first), Some(last)) = (Uid::new(1), Uid::new(below.get() - 1)) else {
            return Ok(result);
        };
        conditions.push(Condition::Is(Term::Uids(UidSet::range(first, last))));
    }
    let looked_at = if asked.looks_at_files() {
        MOST_LOOKED_AT
    } else {
        most
    };
    // One more says whether there are more.
    let newest = u32::try_from(looked_at + 1).ok();
    let at = FolderRef {
        name: &place.name,
        validity,
    };
    let query = Query { conditions, newest };
    let uids = connection.search(at, &query).await?;
    let mut rest = uids.split_newest(looked_at as u64).0;
    let mut oldest = None;
    while !rest.is_empty() && result.found.len() < most {
        let (mut now, older) = rest.split_newest(AT_ONCE);
        rest = older;
        oldest = now.first();
        // What does not fit into memory at once is left for another time, as long as it goes on.
        while !now.is_empty() {
            let batch = connection.messages(at, &now).await?;
            result.is_cut |= !batch.unreadable.is_empty();
            let mut found = Vec::new();
            for record in batch.found {
                let placed = map::placed_by(labelled, &place.token, validity, &record, None);
                let Some(placed) = placed else {
                    // Without its labels nobody can say where it is.
                    result.is_cut = true;
                    continue;
                };
                if !record.flags.deleted && asked.admits(search, &record, &placed) {
                    found.push((record, placed));
                }
            }
            let found = without_unwanted(connection, at, search, asked, found).await?;
            result.found.extend(found);
            if batch.left.len() >= now.len() {
                result.is_cut = true;
                break;
            }
            now = batch.left;
        }
    }
    result
        .found
        .sort_by_key(|(record, _)| std::cmp::Reverse(record.uid));
    result.more_below = oldest.filter(|oldest| uids.first().is_some_and(|first| first < *oldest));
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

    /// Long texts are looked through on another thread: while that one is held up, everything else goes on.
    #[test]
    fn nothing_waits_while_texts_are_looked_through() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let (go_on, wait) = std::sync::mpsc::channel::<()>();
            let held_up = tokio::task::spawn_blocking(move || wait.recv());
            let query = search::Query::parse("-art");
            let mut looking = std::pin::pin!(wanted(query, Vec::new(), HashMap::new()));
            let first = std::future::poll_fn(|context| {
                std::task::Poll::Ready(looking.as_mut().poll(context).is_pending())
            });
            assert!(first.await);
            go_on.send(()).unwrap();
            assert_eq!(looking.await.unwrap(), []);
            held_up.await.unwrap().unwrap();
        });
    }

    fn march(day: u8) -> Day {
        Day::new(2026, 3, day).unwrap()
    }

    #[test]
    fn a_query_is_said_in_the_servers_words() {
        use Condition::{AnyOf, Is};
        for (query, conditions) in [
            (
                "budget \"next  year\" -draft",
                vec![
                    Is(Term::Anywhere(text("budget"))),
                    Is(Term::Anywhere(text("next year"))),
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
                "-from:\"J Smith\" x \"\u{4e2d} \u{6587}\"",
                vec![
                    Is(Term::Anywhere(text("x"))),
                    Is(Term::Anywhere(text("\u{4e2d} \u{6587}"))),
                ],
            ),
            // Looked at here.
            ("-from:ann -to:bob -cc:cem -subject:q4", vec![]),
            (
                "is:unread is:flagged -is:read",
                vec![
                    Is(Term::Seen(false)),
                    Is(Term::Flagged(true)),
                    Is(Term::Seen(false)),
                ],
            ),
            ("-is:flagged", vec![Is(Term::Flagged(false))]),
            ("-is:unread", vec![Is(Term::Seen(true))]),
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
    fn what_nobody_wants_to_see_is_no_condition() {
        let both = asked("budget -art -\"plan b\" -!");
        assert_eq!(
            both.conditions,
            [Condition::Is(Term::Anywhere(text("budget")))]
        );
        // A server that knows no words of one letter finds nothing for the whole of it.
        assert_eq!(
            both.unwanted,
            [Term::Anywhere(text("art")), Term::Anywhere(text("plan"))]
        );
        assert!(!asked("-art").is_nothing());
        assert!(asked("-!").is_nothing());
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
        // Whom nobody wants to see is a question too, and the answer is found here.
        assert!(!asked("-from:ann").is_nothing());
        assert!(asked("-from:!").is_nothing());
    }

    #[test]
    fn a_long_query_stays_within_the_limit() {
        let words: Vec<String> = (0..200).map(|number| format!("w{number}")).collect();
        assert_eq!(asked(&words.join(" ")).conditions.len(), MOST_TERMS);
    }
}
