//! Finding messages at Gmail, in the words of its own search box.
//!
//! - **What cannot be asked is left out**, so it finds more and the caller looks at each message.
//! - Gmail looks for whole words, and knows their other forms.
//! - A date alone is midnight in California to the API, so times are said in seconds.
//! - A search goes on from page to page: Gmail names five hundred messages at once, and each of them has to be read.
//! - Spam and the bin are searched too, as everywhere in my-mail.
//!
//! Written from <https://support.google.com/mail/answer/7190> and
//! <https://developers.google.com/workspace/gmail/api/guides/filtering>.

use std::sync::Arc;

use jiff::civil::Date;
use my_mail_gmail::{ListQuery, MessageId, PageToken};
use my_mail_model::{ServerId, Timestamp};
use my_mail_search::{Filter, State, Term, Text, fold, quotable};

use super::labels::Target;
use super::{GmailMailbox, NAME, map};
use crate::error::ProviderError;
use crate::reading::{Found, Rest, Search, SearchOn};
use crate::sync::Placed;

/// The most messages given at once: about a third of what Gmail reads in a minute.
const MOST_FOUND: usize = 100;
/// The longest search. Nobody says how long one may be; whatever is beyond this is left out.
const MOST_LETTERS: usize = 1_500;
/// Words that join others when they are in capitals.
const OPERATORS: [&str; 3] = ["and", "or", "around"];

/// What a search has left: messages that were named and not read, and the page after them.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SearchRest {
    named: Vec<MessageId>,
    page: Option<PageToken>,
}

/// Text as Gmail takes it, in quotes when it is more than one plain word; `None` when nothing in it can be found.
fn said(text: &Text) -> Option<String> {
    let clean = quotable(text.as_str());
    if !clean.chars().any(char::is_alphanumeric) {
        return None;
    }
    let is_plain = !text.is_exact() && clean.chars().all(char::is_alphanumeric);
    // Wide letters mean the same to a search as the narrow ones.
    let folded = fold(&clean);
    Some(if !is_plain {
        format!("\"{clean}\"")
    } else if OPERATORS.contains(&folded.trim()) {
        folded.trim().to_owned()
    } else {
        clean
    })
}

/// Any of these.
fn any_of(mut words: Vec<String>) -> Option<String> {
    match words.len() {
        0 | 1 => words.pop(),
        _ => Some(format!("{{{}}}", words.join(" "))),
    }
}

/// The user's own addresses, when the word means the user.
fn me<'a>(search: &Search<'a>, text: &Text) -> Vec<&'a str> {
    if text.is_exact() || !text.as_str().eq_ignore_ascii_case("me") {
        return Vec::new();
    }
    let accounts = search.places.accounts.iter();
    accounts
        .filter(|account| !account.removal_pending)
        .map(|account| account.address.as_str())
        .collect()
}

/// A person, each way the query can mean one.
fn person(search: &Search<'_>, field: &str, text: &Text) -> Option<String> {
    let me = me(search, text);
    if me.is_empty() {
        return said(text).map(|text| format!("{field}:{text}"));
    }
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "@.-_+".contains(letter);
    let each = me.into_iter().map(|address| {
        // "-ada@example.com" would be everybody but her, and "+" asks for a word as it is.
        if address.starts_with(|first: char| first.is_ascii_alphanumeric())
            && address.chars().all(is_plain)
        {
            format!("{field}:{address}")
        } else {
            format!("{field}:\"{}\"", quotable(address))
        }
    });
    any_of(each.collect())
}

fn seconds(time: Timestamp) -> i64 {
    time.unix_millis().div_euclid(1000)
}

/// From the beginning of a day on. Gmail finds what is later than the second it is told.
fn since(search: &Search<'_>, day: Date) -> Option<String> {
    let start = seconds(search.calendar.start_of(day)?);
    Some(format!("after:{}", start - 1))
}

fn until(search: &Search<'_>, day: Date) -> Option<String> {
    let start = seconds(search.calendar.start_of(day)?);
    Some(format!("before:{start}"))
}

/// The query in Gmail's words.
pub(super) fn words_of(search: &Search<'_>) -> Vec<String> {
    let mut words = Vec::new();
    let mut from = Vec::new();
    let mut on: Option<(Date, Date)> = None;
    for item in search.query.items() {
        let excluded = item.is_excluded();
        let word = match item.term() {
            Term::Unfinished(_) => None,
            Term::Word(text) | Term::Phrase(text) => said(text),
            Term::Filter(filter) => match filter {
                // A message is from one, so several mean any of them.
                Filter::From(text) if !excluded => {
                    from.extend(person(search, "from", text));
                    None
                }
                Filter::From(text) => person(search, "from", text),
                Filter::To(text) => person(search, "to", text),
                Filter::Cc(text) => person(search, "cc", text),
                Filter::Subject(text) => said(text).map(|text| format!("subject:{text}")),
                Filter::Attachment(text) => said(text).map(|text| format!("filename:{text}")),
                Filter::HasAttachment => Some("has:attachment".to_owned()),
                Filter::Is(State::Read) => Some("is:read".to_owned()),
                Filter::Is(State::Unread) => Some("is:unread".to_owned()),
                Filter::Is(State::Flagged) => Some("is:starred".to_owned()),
                Filter::Before(when) | Filter::After(when) => {
                    // What is not before a day is after it.
                    let is_until = matches!(filter, Filter::Before(_)) != excluded;
                    let word = when.days(search.calendar).and_then(|days| {
                        if is_until {
                            until(search, days.start)
                        } else {
                            since(search, days.start)
                        }
                    });
                    words.extend(word);
                    None
                }
                Filter::On(when) => {
                    if let Some(days) = when.days(search.calendar).filter(|_| !excluded) {
                        on = Some(match on {
                            Some((first, last)) => (first.min(days.start), last.max(days.end)),
                            None => (days.start, days.end),
                        });
                    }
                    None
                }
                Filter::Larger(bytes) if !excluded => Some(format!("larger:{bytes}")),
                Filter::Smaller(bytes) if !excluded => Some(format!("smaller:{bytes}")),
                // Which folders and accounts are searched is the caller's choice, and the labels he sees himself.
                Filter::Larger(_)
                | Filter::Smaller(_)
                | Filter::In(_)
                | Filter::Account(_)
                | Filter::Category(_) => None,
            },
        };
        words.extend(word.map(|word| if excluded { format!("-{word}") } else { word }));
    }
    words.extend(any_of(from));
    if let Some((first, end)) = on {
        words.extend(since(search, first));
        words.extend(until(search, end));
    }
    let mut room = MOST_LETTERS;
    words.retain(|word| {
        let fits = word.len() < room;
        room -= if fits { word.len() + 1 } else { 0 };
        fits
    });
    words
}

fn when(placed: &Placed) -> Timestamp {
    let message = &placed.message;
    message.sent_at.unwrap_or(message.received_at)
}

impl GmailMailbox {
    /// Whether Gmail knows anything of the query.
    pub(crate) fn can_search(search: Search<'_>) -> bool {
        !words_of(&search).is_empty()
    }

    /// Searches the mailbox, or one of its folders, from the beginning or where it ended.
    pub(crate) async fn search(
        &self,
        search: Search<'_>,
        folder: Option<&ServerId>,
        after: Option<&SearchOn>,
    ) -> Result<Found, ProviderError> {
        let words = words_of(&search);
        if words.is_empty() {
            return Ok(Found::default());
        }
        let labels = match folder {
            Some(_) => self.labels_to_move().await?,
            None => Arc::default(),
        };
        let mut query = match folder {
            None => ListQuery::all().with_spam_and_trash(),
            Some(folder) => match labels.target(folder).ok_or(ProviderError::Gone(NAME))? {
                Target::In(place) => {
                    ListQuery::labelled(labels.of_place(place).ok_or(ProviderError::Gone(NAME))?)
                }
                Target::AllMail => {
                    let elsewhere = ["-in:inbox", "-in:sent", "-in:drafts"];
                    // Spam and the bin are in no list that does not ask for them.
                    elsewhere
                        .into_iter()
                        .fold(ListQuery::all(), ListQuery::matching)
                }
            },
        };
        for word in &words {
            query = query.matching(word);
        }
        let mut rest = match after {
            Some(SearchOn(Rest::Gmail(rest))) => rest.clone(),
            _ => SearchRest {
                named: Vec::new(),
                page: None,
            },
        };
        if rest.named.is_empty() {
            let page = self.client.message_page(&query, rest.page.as_ref()).await?;
            rest = SearchRest {
                named: page.items.into_iter().map(|one| one.id).collect(),
                page: page.next,
            };
        }
        let later = rest.named.split_off(rest.named.len().min(MOST_FOUND));
        let ids = std::mem::replace(&mut rest.named, later);
        let mut found = Vec::new();
        let mut refused = None;
        for answer in self.client.message_summaries_each(&ids).await? {
            match answer {
                Ok(message) => found.extend(message),
                Err(error) => refused = Some(error),
            }
        }
        // One nobody can read does not hide the others.
        let is_cut = refused.is_some();
        if let Some(error) = refused.filter(|_| found.is_empty()) {
            return Err(error.into());
        }
        let labels = self.labels_of(found.iter()).await?;
        let mut messages: Vec<Placed> = found
            .iter()
            .filter_map(|message| map::placed(message, &labels))
            .collect();
        messages.sort_by_key(|placed| std::cmp::Reverse(when(placed)));
        let has_more = !rest.named.is_empty() || rest.page.is_some();
        // Gmail names the newest first.
        let oldest = messages.iter().map(|placed| placed.message.received_at);
        Ok(Found {
            reached: oldest.min().filter(|_| has_more),
            messages,
            is_cut,
            next: has_more.then_some(SearchOn(Rest::Gmail(rest))),
        })
    }
}
