//! A query for Microsoft Graph's `$search` on messages, in KQL (Keyword Query Language).
//!
//! Written from Microsoft's documentation ("Use the $search query parameter", "Keyword Query Language
//! syntax reference", and the mail properties and operators of Purview's "Keyword queries and
//! search conditions"; read on 2026-12-22), and careful where they differ or are silent:
//!
//! - Two expressions with a space between them mean *and* in `SharePoint`'s KQL and *or* in Exchange's,
//!   so `AND`, `OR` and `NOT` are always written, with parentheses.
//! - Only the properties Graph lists for messages are used: `from`, `to`, `cc`, `subject`,
//!   `attachment`, `hasAttachments`, `received`, `size`. Read, flagged and category are not among
//!   them; the messages that come back say it themselves ([`Reason::FilterResults`]).
//! - The wildcard `*` stands only at the end of a word and not in quotes. A value with anything but
//!   letters and digits has to be in quotes, so it matches whole words ([`Reason::WholeWords`]).
//! - KQL has no way to write a quote inside quotes; it becomes a space, as other punctuation does in
//!   the server's index.
//! - Dates are days in UTC, or in the mailbox's own zone, depending on whom one asks. They are asked
//!   for a day wider on both sides and always reported as [`Reason::FilterResults`].
//!
//! A `$search` gives at most 1000 messages, sorted by when they were sent.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp as Instant, ToSpan as _};
use my_mail_model::{Timestamp, is_default_ignorable};

use crate::dates::Calendar;
use crate::local::{Places, Reason, Unexpressed, time_of};
use crate::query::{Filter, Query, Term, Text};
use crate::tokens::fold;

/// The longest expression sent, in characters: the limit KQL's reference gives for the search box and
/// for a single restriction. Items that would go beyond it are left out and reported.
pub const MAX_KQL_CHARS: usize = 2048;

/// Words that are operators when they are in capitals.
const OPERATORS: [&str; 8] = ["AND", "OR", "NOT", "NEAR", "ONEAR", "WORDS", "XRANK", "ALL"];

/// The largest size asked for: an item cannot be larger than a signed 32-bit number says.
const MAX_SIZE: u64 = i32::MAX as u64;

/// A query for the server.
#[derive(Clone, PartialEq, Eq)]
pub struct Kql {
    expression: Option<String>,
    unexpressed: Vec<Unexpressed>,
}

impl std::fmt::Debug for Kql {
    /// Without the words.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kql")
            .field("has_expression", &self.expression.is_some())
            .field("unexpressed", &self.unexpressed)
            .finish()
    }
}

impl Kql {
    /// Says a query in KQL.
    #[must_use]
    pub fn new(query: &Query, places: &Places<'_>, calendar: &Calendar) -> Self {
        let mut parts = Parts::default();
        let mut unexpressed = Vec::new();
        for (item, part) in query.items().iter().enumerate() {
            let excluded = part.is_excluded();
            let (expression, reason) = match part.term() {
                Term::Unfinished(_) => (None, Some(Reason::Empty)),
                Term::Word(text) | Term::Phrase(text) => said(None, text),
                Term::Filter(filter) => filter_expression(filter, excluded, places, calendar),
            };
            let reason = match expression {
                Some(expression) if parts.length + expression.len() + JOINING > MAX_KQL_CHARS => {
                    Some(Reason::TooMuch)
                }
                Some(expression) => {
                    parts.length += expression.len() + JOINING;
                    parts.add(part.term(), excluded, expression);
                    reason
                }
                None => reason,
            };
            unexpressed.extend(reason.map(|reason| Unexpressed { item, reason }));
        }
        Self {
            expression: parts.join(),
            unexpressed,
        }
    }

    /// The expression; `None` when the server can be asked nothing of the query, and then there is
    /// nothing to search it for (an empty `$search` is an error).
    #[must_use]
    pub fn expression(&self) -> Option<&str> {
        self.expression.as_deref()
    }

    /// The value of the `$search` parameter: the expression in quotes, with those inside escaped. It
    /// still has to be encoded for the URL, as any parameter.
    #[must_use]
    pub fn search_parameter(&self) -> Option<String> {
        let expression = self.expression.as_ref()?;
        let escaped = expression.replace('\\', "\\\\").replace('"', "\\\"");
        Some(format!("\"{escaped}\""))
    }

    /// The items that did not count as they were meant, and why.
    #[must_use]
    pub fn unexpressed(&self) -> &[Unexpressed] {
        &self.unexpressed
    }
}

/// What joins an expression to the rest at most: ` AND ()`, `NOT ()`.
const JOINING: usize = 12;

#[derive(Default)]
struct Parts {
    length: usize,
    wanted: Vec<String>,
    from: Vec<String>,
    days: Vec<String>,
    unwanted: Vec<String>,
}

impl Parts {
    fn add(&mut self, term: &Term, excluded: bool, expression: String) {
        let side = match term {
            _ if excluded => &mut self.unwanted,
            Term::Filter(Filter::From(_)) => &mut self.from,
            Term::Filter(Filter::On(_)) => &mut self.days,
            _ => &mut self.wanted,
        };
        side.push(expression);
    }

    fn join(mut self) -> Option<String> {
        self.wanted.extend(any_of(&self.from));
        self.wanted.extend(any_of(&self.days));
        let wanted = self.wanted.join(" AND ");
        match any_of(&self.unwanted) {
            None if wanted.is_empty() => None,
            None => Some(wanted),
            Some(unwanted) if wanted.is_empty() => Some(format!("NOT {unwanted}")),
            Some(unwanted) if self.wanted.len() == 1 => Some(format!("{wanted} NOT {unwanted}")),
            Some(unwanted) => Some(format!("({wanted}) NOT {unwanted}")),
        }
    }
}

fn any_of(expressions: &[String]) -> Option<String> {
    match expressions {
        [] => None,
        [one] => Some(one.clone()),
        several => Some(format!("({})", several.join(" OR "))),
    }
}

/// A filter in KQL, and what it does not say.
fn filter_expression(
    filter: &Filter,
    excluded: bool,
    places: &Places<'_>,
    calendar: &Calendar,
) -> (Option<String>, Option<Reason>) {
    match filter {
        Filter::From(text) => person("from", text, places),
        Filter::To(text) => person("to", text, places),
        Filter::Cc(text) => person("cc", text, places),
        Filter::Subject(text) => said(Some("subject"), text),
        Filter::Attachment(text) => said(Some("attachment"), text),
        Filter::HasAttachment => (Some("hasAttachments:true".to_owned()), None),
        Filter::In(text) | Filter::Account(text) => {
            let empty = fold(text.as_str()).is_empty();
            let reason = if empty {
                Reason::Empty
            } else {
                Reason::AskThere
            };
            (None, Some(reason))
        }
        Filter::Larger(bytes) if *bytes < MAX_SIZE => {
            (Some(format!("size:{}..{MAX_SIZE}", bytes + 1)), None)
        }
        Filter::Smaller(bytes) if *bytes > 1 => {
            (Some(format!("size:1..{}", (bytes - 1).min(MAX_SIZE))), None)
        }
        // The sizes left are those of nothing or of everything.
        Filter::Is(_) | Filter::Category(_) | Filter::Larger(_) | Filter::Smaller(_) => {
            (None, Some(Reason::FilterResults))
        }
        Filter::Before(_) | Filter::After(_) | Filter::On(_) => {
            let Some((from, until)) = time_of(filter, calendar) else {
                return (None, Some(Reason::Empty));
            };
            // What is excluded is asked for a day narrower instead, so that nothing is lost.
            let wider = if excluded { -1 } else { 1 };
            (received(from, until, wider), Some(Reason::FilterResults))
        }
    }
}

/// Received in a span of time, in days of UTC, with so many days more on each side. `None` when no day
/// is left, or the calendar has none there.
fn received(from: Option<Timestamp>, until: Option<Timestamp>, wider: i64) -> Option<String> {
    let first = |from| day_near(from, -wider);
    // The last moment before `until` can be a day earlier.
    let last = |until: Timestamp| {
        let before = Timestamp::from_unix_millis(until.unix_millis().saturating_sub(1));
        day_near(before, wider)
    };
    match (from, until) {
        (Some(from), None) => Some(format!("received>={}", first(from)?)),
        (None, Some(until)) => Some(format!("received<={}", last(until)?)),
        (Some(from), Some(until)) => {
            let (first, last) = (first(from)?, last(until)?);
            (first <= last).then(|| format!("received:{first}..{last}"))
        }
        (None, None) => None,
    }
}

/// The day of a point in time in UTC, some days on; `None` beyond the calendar.
fn day_near(time: Timestamp, days: i64) -> Option<Date> {
    let instant = Instant::from_millisecond(time.unix_millis()).ok()?;
    let day = instant.to_zoned_datetime(TimeZone::UTC).date();
    day.checked_add(days.days()).ok()
}

fn person(property: &str, text: &Text, places: &Places<'_>) -> (Option<String>, Option<Reason>) {
    let me = places.me(text);
    if me.is_empty() {
        return said(Some(property), text);
    }
    let each: Vec<String> = me
        .iter()
        .map(|address| format!("{property}:\"{}\"", quotable(address)))
        .collect();
    (any_of(&each), None)
}

/// Text in KQL, in a property or anywhere.
fn said(property: Option<&str>, text: &Text) -> (Option<String>, Option<Reason>) {
    if fold(text.as_str()).is_empty() {
        return (None, Some(Reason::Empty));
    }
    let clean = quotable(text.as_str());
    let property = property.map_or(String::new(), |property| format!("{property}:"));
    let is_word = clean
        .chars()
        .all(|c| c.is_alphanumeric() || (!c.is_ascii() && !c.is_whitespace()));
    if text.is_exact() || !is_word {
        let reason = (!text.is_exact()).then_some(Reason::WholeWords);
        return (Some(format!("{property}\"{clean}\"")), reason);
    }
    let word = if OPERATORS.contains(&clean.as_str()) {
        clean.to_lowercase()
    } else {
        clean
    };
    (Some(format!("{property}{word}*")), None)
}

/// Text that can stand in the quotes of a server's language: without quotes of any kind, wildcards and backslashes, on one line.
/// What is between quotes there is never read as a command.
#[must_use]
pub fn quotable(text: &str) -> String {
    let spaced: String = text
        .chars()
        .filter(|&c| !is_default_ignorable(c))
        .map(|c| {
            if matches!(c, '"' | '“' | '”' | '„' | '‟' | '*' | '\\') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}
