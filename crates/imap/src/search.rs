//! Searching on the server, and finding one message by its `Message-ID`.

use my_mail_model::Day;

use crate::capability::Feature;
use crate::command::Command;
use crate::connection::{Connection, FolderRef, Incoming, keep_nothing};
use crate::copy::MOST_ARRIVALS;
use crate::error::ImapError;
use crate::gmail::GmailLabel;
use crate::response::{Keyword, Untagged, write_day};
use crate::scan::{MAX_SET, MOST_PAGES, PLACES_AT_ONCE, Until};
use crate::uids::{Uid, UidSet};

/// The most conditions of one search.
const MOST_TERMS: usize = 100;
/// The most messages whose headers are compared when one is looked for.
const MOST_CANDIDATES: u64 = 500;

/// One condition of a search. Texts match without regard to case, anywhere in the field; how whole
/// words are treated is the server's business.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Term {
    /// The text is anywhere in the message.
    Anywhere(String),
    /// The text is in the body.
    Body(String),
    /// The text is in the subject.
    Subject(String),
    /// The text is in the sender's name or address.
    From(String),
    /// The text is in a recipient's name or address.
    To(String),
    /// The text is in a name or an address of a copy.
    Cc(String),
    /// Arrived on this day or later, by the server's clock.
    Since(Day),
    /// Arrived before this day.
    Before(Day),
    /// Read, or not.
    Seen(bool),
    /// Flagged, or not.
    Flagged(bool),
    /// Answered, or not.
    Answered(bool),
    /// Has the keyword.
    Keyword(Keyword),
    /// Larger than so many bytes.
    Larger(u32),
    /// One of these messages.
    Uids(UidSet),
    /// Gmail's own search language (`has:attachment`), on Gmail only.
    Gmail(String),
    /// Has this label, on Gmail only.
    Label(GmailLabel),
    /// The message Gmail calls so ([`GmailData::message_id`](crate::GmailData::message_id)), on Gmail only.
    GmailMessage(u64),
}

/// `Debug` shows which kind of condition it is, never what is looked for.
impl std::fmt::Debug for Term {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Anywhere(_) => "Anywhere",
            Self::Body(_) => "Body",
            Self::Subject(_) => "Subject",
            Self::From(_) => "From",
            Self::To(_) => "To",
            Self::Cc(_) => "Cc",
            Self::Since(_) => "Since",
            Self::Before(_) => "Before",
            Self::Seen(_) => "Seen",
            Self::Flagged(_) => "Flagged",
            Self::Answered(_) => "Answered",
            Self::Keyword(_) => "Keyword",
            Self::Larger(_) => "Larger",
            Self::Uids(_) => "Uids",
            Self::Gmail(_) => "Gmail",
            Self::Label(_) => "Label",
            Self::GmailMessage(_) => "GmailMessage",
        })
    }
}

/// A condition, or several of which one is enough.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// This has to be so.
    Is(Term),
    /// This must not be so.
    Not(Term),
    /// One of these is enough. An empty list matches nothing and is refused.
    AnyOf(Vec<Term>),
}

/// What to look for: every condition has to hold. Without any, every message matches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// The conditions.
    pub conditions: Vec<Condition>,
    /// Only the newest so many, if there are more.
    pub newest: Option<u32>,
}

impl Term {
    /// Whether only Gmail knows it.
    const fn is_gmails(&self) -> bool {
        matches!(
            self,
            Self::Gmail(_) | Self::Label(_) | Self::GmailMessage(_)
        )
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Anywhere(text)
            | Self::Body(text)
            | Self::Subject(text)
            | Self::From(text)
            | Self::To(text)
            | Self::Cc(text)
            | Self::Gmail(text) => Some(text),
            _ => None,
        }
    }

    fn write(&self, command: Command) -> Result<Command, ImapError> {
        let either = |yes: bool, is: &'static str, not: &'static str| if yes { is } else { not };
        let day = |day: Day| write_day(day).ok_or(ImapError::InvalidInput("not a usable day"));
        let key = match self {
            Self::Anywhere(_) => "TEXT",
            Self::Body(_) => "BODY",
            Self::Subject(_) => "SUBJECT",
            Self::From(_) => "FROM",
            Self::To(_) => "TO",
            Self::Cc(_) => "CC",
            Self::Gmail(_) => "X-GM-RAW",
            Self::Since(date) => return Ok(command.word("SINCE").word(day(*date)?)),
            Self::Before(date) => return Ok(command.word("BEFORE").word(day(*date)?)),
            Self::Seen(yes) => return Ok(command.word(either(*yes, "SEEN", "UNSEEN"))),
            Self::Flagged(yes) => return Ok(command.word(either(*yes, "FLAGGED", "UNFLAGGED"))),
            Self::Answered(yes) => {
                return Ok(command.word(either(*yes, "ANSWERED", "UNANSWERED")));
            }
            Self::Keyword(keyword) => return Ok(command.word("KEYWORD").word(keyword.as_str())),
            Self::Larger(size) => return Ok(command.word("LARGER").word(size.to_string())),
            Self::Label(label) => return label.search(command),
            Self::GmailMessage(id) => {
                return Ok(command.word("X-GM-MSGID").word(id.to_string()));
            }
            Self::Uids(uids) if uids.is_empty() => {
                return Err(ImapError::InvalidInput("a search in no messages"));
            }
            Self::Uids(uids) => return Ok(command.word("UID").uids(uids)),
        };
        let text = self.text().unwrap_or_default();
        if text.is_empty() {
            return Err(ImapError::InvalidInput("a search for nothing"));
        }
        Ok(command.word(key).string(text.as_bytes())?)
    }
}

impl Query {
    fn terms(&self) -> impl Iterator<Item = &Term> {
        self.conditions
            .iter()
            .flat_map(|condition| match condition {
                Condition::Is(term) | Condition::Not(term) => std::slice::from_ref(term),
                Condition::AnyOf(terms) => terms.as_slice(),
            })
    }

    fn write(&self, mut command: Command) -> Result<Command, ImapError> {
        if self.conditions.is_empty() {
            return Ok(command.word("ALL"));
        }
        for condition in &self.conditions {
            command = match condition {
                Condition::Is(term) => term.write(command)?,
                Condition::Not(term) => term.write(command.word("NOT"))?,
                Condition::AnyOf(terms) => {
                    let (last, others) = terms
                        .split_last()
                        .ok_or(ImapError::InvalidInput("a choice of nothing"))?;
                    for term in others {
                        command = term.write(command.word("OR"))?;
                    }
                    last.write(command)?
                }
            };
        }
        Ok(command)
    }
}

impl Connection {
    /// Searches the folder on the server. A large one is looked through in portions, the newest first, because no answer
    /// has room for every message of it; with [`Query::newest`] only until so many are found.
    ///
    /// # Errors
    ///
    /// [`ImapError::InvalidInput`] for a search that cannot be asked, [`ImapError::Unsupported`] for
    /// what only Gmail knows elsewhere, [`ImapError::Refused`] when the server cannot search for such
    /// text (`BADCHARSET`), [`ImapError::Renumbered`], or the connection's own errors.
    pub async fn search(
        &mut self,
        folder: FolderRef<'_>,
        query: &Query,
    ) -> Result<UidSet, ImapError> {
        if query.terms().count() > MOST_TERMS {
            return Err(ImapError::InvalidInput("a search with too many conditions"));
        }
        if !self.can(Feature::Gmail) && query.terms().any(Term::is_gmails) {
            return Err(ImapError::Unsupported(Feature::Gmail));
        }
        let exists = self.at(folder).await?.exists;
        let is_short = query.newest.is_some() && self.can(Feature::Partial);
        let mut found = UidSet::new();
        // From the last place to the first: a message removed meanwhile only moves others to where is still to be looked.
        let step = PLACES_AT_ONCE.max(exists / MOST_PAGES + 1);
        let mut last = exists;
        loop {
            let from = last.saturating_sub(step - 1);
            let is_all = is_short || (last == exists && from <= 1);
            // The end may be past the last message by now, which some servers refuse. `*` is not.
            let places = if is_all {
                None
            } else if last == exists {
                Some(format!("{from}:*"))
            } else {
                Some(format!("{}:{last}", from.max(1)))
            };
            let some = match self.search_at(query, places.as_deref()).await {
                // Others do not know `*` among the places (GreenMail), and take the number.
                Err(ImapError::Refused(_))
                    if places.is_some_and(|places| places.ends_with('*')) =>
                {
                    self.search_at(query, Some(&format!("{from}:{last}")))
                        .await?
                }
                some => some?,
            };
            found = found.union(&some);
            let has_enough = query
                .newest
                .is_some_and(|count| found.len() >= u64::from(count));
            if is_all || from <= 1 || has_enough {
                break;
            }
            last = from - 1;
        }
        Ok(match query.newest {
            Some(count) => found.split_newest(u64::from(count)).0,
            None => found,
        })
    }

    /// Searches among the messages at some places of the open folder, or among all.
    async fn search_at(
        &mut self,
        query: &Query,
        places: Option<&str>,
    ) -> Result<UidSet, ImapError> {
        let mut command = self.command("UID SEARCH");
        match query.newest {
            Some(count) if self.can(Feature::Partial) => {
                command = command.word(format!("RETURN (PARTIAL -1:-{})", count.max(1)));
            }
            _ if self.can(Feature::ESearch) => command = command.word("RETURN (ALL)"),
            _ => {}
        }
        let ascii = query.terms().filter_map(Term::text).all(str::is_ascii);
        // Where everything is UTF-8 already, naming it is an error (RFC 9755).
        if !ascii && !self.utf8() {
            command = command.word("CHARSET UTF-8");
        }
        if let Some(places) = places {
            command = command.word(places);
        }
        let command = query.write(command)?;
        let until = Until {
            enough: query.newest.map(u64::from),
            ..Until::default()
        };
        let listing = self.found_by(command, until).await?;
        if !listing.whole {
            return Err(ImapError::Incomplete);
        }
        Ok(listing.uids)
    }

    /// Finds the messages in the folder with exactly this `Message-ID` (with its angle brackets).
    ///
    /// A server's search finds parts of a header too, and its index can be behind, so the headers of
    /// what it finds, and of every message from `since` on, are compared here. Pass the
    /// [`crate::OpenFolder::uid_next`] noted before a message was moved or added.
    ///
    /// Finding nothing does not prove that the message is not there, unless `since` was given.
    ///
    /// # Errors
    ///
    /// As [`Connection::search`], and [`ImapError::Incomplete`] when the server did not show every
    /// message from `since` on, or one that its own search found.
    pub async fn find_message(
        &mut self,
        folder: FolderRef<'_>,
        message_id: &str,
        since: Option<Uid>,
    ) -> Result<UidSet, ImapError> {
        if message_id.is_empty() || !message_id.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ImapError::InvalidInput("not a usable message id"));
        }
        self.at(folder).await?;
        // Whatever arrived while this connection was looking elsewhere is seen after this.
        self.keep_alive().await?;
        self.at(folder).await?;
        let mut command = self.command("UID SEARCH");
        if self.can(Feature::ESearch) {
            command = command.word("RETURN (ALL)");
        }
        let command = command
            .word("HEADER Message-ID")
            .string(message_id.as_bytes())?;
        let hits = self.found_by(command, Until::default()).await?.uids;
        let (hits, _) = hits.split_newest(MOST_CANDIDATES);
        let mut candidates = hits.clone();
        let mut must_be_read = UidSet::new();
        if let Some(since) = since
            && self.open.as_ref().is_some_and(|open| open.exists > 0)
        {
            let (listing, _) = self.uids_from(since).await?;
            // So many can't have come since; a server that says so would have us ask for each of them.
            if !(listing.said && listing.whole) || listing.uids.len() > MOST_ARRIVALS {
                return Err(ImapError::Incomplete);
            }
            must_be_read = listing.uids;
            candidates = candidates.union(&must_be_read);
        }
        let mut read = Vec::new();
        let mut found = Vec::new();
        for portion in candidates.portions(self.batch(), MAX_SET) {
            let command = self
                .command("UID FETCH")
                .uids(&portion)
                .word("(UID BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])")
                .expecting(2_000, 64 * 1024);
            self.ask(command, &mut |incoming| match incoming {
                Incoming::Data(Untagged::Fetch(message)) => {
                    let header = message
                        .contents
                        .iter()
                        .find(|content| content.section.starts_with("HEADER.FIELDS"))
                        .and_then(|content| content.bytes.as_deref());
                    match (message.uid, header) {
                        (Some(uid), Some(header)) if portion.contains(uid) => {
                            read.push(uid);
                            if is_message_id(header, message_id) {
                                found.push(uid);
                            }
                            None
                        }
                        _ => Some(Untagged::Fetch(message)),
                    }
                }
                other => keep_nothing(other),
            })
            .await?;
        }
        // "Not there" is only said when every message it could be was looked at, and "this one" only when each that the server
        // itself takes for one was: whoever wants to change a message has to know that there is no other.
        let must_be_read = if found.is_empty() {
            must_be_read.union(&hits)
        } else {
            hits
        };
        let unread = must_be_read.difference(&read.into_iter().collect());
        if !unread.is_empty()
            && self
                .present(&unread)
                .await?
                .is_none_or(|there| !there.is_empty())
        {
            return Err(ImapError::Incomplete);
        }
        Ok(found.into_iter().collect())
    }
}

/// Whether a raw `Message-ID` header has exactly this value. It may be folded over lines.
fn is_message_id(header: &[u8], wanted: &str) -> bool {
    let Some(colon) = header.iter().position(|b| *b == b':') else {
        return false;
    };
    let (name, value) = header.split_at(colon);
    name.trim_ascii().eq_ignore_ascii_case(b"message-id")
        && value[1..].trim_ascii() == wanted.as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Step;

    fn written(query: &Query) -> Result<String, ImapError> {
        let command = query.write(Command::new("UID SEARCH", true))?;
        let steps = command.into_steps("A1", true);
        assert_eq!(steps.len(), 1);
        match &steps[0] {
            Step::Send(bytes) => Ok(String::from_utf8(bytes.to_vec())
                .unwrap()
                .trim_end()
                .to_owned()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn queries_are_written() {
        assert_eq!(written(&Query::default()).unwrap(), "A1 UID SEARCH ALL");
        let day = Day::new(2026, 3, 9).unwrap();
        let query = Query {
            conditions: vec![
                Condition::Is(Term::From("Zoë \"Z\"".to_owned())),
                Condition::Not(Term::Seen(true)),
                Condition::AnyOf(vec![
                    Term::Subject("a".to_owned()),
                    Term::Body("b".to_owned()),
                    Term::Flagged(false),
                ]),
                Condition::Is(Term::Since(day)),
                Condition::Is(Term::Before(day)),
                Condition::Is(Term::Keyword(Keyword::junk())),
                Condition::Is(Term::Larger(5)),
                Condition::Is(Term::Answered(true)),
                Condition::Is(Term::Uids(UidSet::from(Uid::new(4).unwrap()))),
            ],
            newest: None,
        };
        assert_eq!(
            written(&query).unwrap(),
            "A1 UID SEARCH FROM \"Zoë \\\"Z\\\"\" NOT SEEN OR SUBJECT \"a\" OR BODY \"b\" UNFLAGGED \
             SINCE 9-Mar-2026 BEFORE 9-Mar-2026 KEYWORD $Junk LARGER 5 ANSWERED UID 4"
        );
        assert!(!format!("{query:?}").contains("Zoë"));
    }

    #[test]
    fn queries_that_ask_nothing_are_refused() {
        for condition in [
            Condition::Is(Term::Cc(String::new())),
            Condition::AnyOf(Vec::new()),
            Condition::Is(Term::Uids(UidSet::new())),
            Condition::Is(Term::To("a\r\nA2 LOGOUT".to_owned())),
        ] {
            let query = Query {
                conditions: vec![condition],
                newest: None,
            };
            assert!(matches!(written(&query), Err(ImapError::InvalidInput(_))));
        }
    }

    #[test]
    fn message_ids_are_compared_exactly() {
        let is = |header: &str| is_message_id(header.as_bytes(), "<a@b>");
        assert!(is("Message-ID: <a@b>\r\n\r\n"));
        assert!(is("message-id:\r\n <a@b>\r\n\r\n"));
        assert!(!is("Message-ID: <xa@b>\r\n\r\n"));
        assert!(!is("Message-ID: <A@b>\r\n"));
        assert!(!is("\r\n"));
        assert!(!is("References: <a@b>\r\n"));
    }
}
