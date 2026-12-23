//! Fetching events and contacts, several at a time.
//!
//! **One bad one stops nothing.** An answer that can't be read, or a server that fails, is asked again for half as many,
//! down to one; that one is fetched by itself. If it came and can't be read, it is [named](Fetched::unreadable), and is not asked
//! for again before it changes.
//!
//! **What did not come is waited for.** A failure, a refusal or a stranger's answer says nothing about an event: it is
//! [unknown](Fetched::unknown) and is [tried again](Dav::fetch_again) after pauses that grow. No round would name it a second
//! time. `404` is no better by itself, as a proxy says that too: one is gone when the calendar is listed afterwards without
//! it.

use std::collections::HashMap;
use std::time::Duration;

use jiff::Timestamp;

use crate::answer::{Multi, problem};
use crate::changes::{Entry, content};
use crate::client::Dav;
use crate::collections::Collection;
use crate::error::{BadAnswer, DavError, Network, Result};
use crate::file::{self, File, Item, Problem};
use crate::href::Href;
use crate::http::Call;
use crate::service::Kind;
use crate::xml;

/// One that is there and can't be read. What is stored of it is old.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// Where it is, and its version: to be stored, so that it is asked for again only when it changed.
    pub entry: Entry,
    /// Why.
    pub problem: Problem,
}

/// One that did not come. What is stored of it is old, or nothing is.
///
/// It is stored until it comes ([`Dav::fetch_again`]) or a round names it, as changed or as gone. Its version is stored as
/// known like that of any other, or each round names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// Where it is, and its version.
    pub entry: Entry,
    /// What the server says about it: [`Problem::NotAllowed`] or [`Problem::ServerFails`]. `None` when it was not the
    /// server that answered, or its answers contradict each other.
    pub problem: Option<Problem>,
    /// How often it was asked for.
    pub tries: u32,
    /// When it is asked for again.
    pub next: Timestamp,
}

/// The first pause, and the longest; each is four times the one before.
const FIRST_PAUSE: Duration = Duration::from_mins(1);
const LONGEST_PAUSE: Duration = Duration::from_hours(24);
/// After so many tries the user should hear of it: that is an hour and a half.
const STUCK: u32 = 5;

impl Waiting {
    /// Whether it failed so often that it looks as if it stayed so: worth telling the user that it is missing or old. It
    /// is tried again all the same.
    #[must_use]
    pub const fn is_stuck(&self) -> bool {
        self.tries >= STUCK
    }

    fn new(entry: Entry, problem: Option<Problem>, before: u32, now: Timestamp) -> Self {
        let tries = before.saturating_add(1);
        let pause = 4_u32
            .checked_pow(before)
            .and_then(|times| FIRST_PAUSE.checked_mul(times))
            .map_or(LONGEST_PAUSE, |pause| pause.min(LONGEST_PAUSE));
        Self {
            entry,
            problem,
            tries,
            next: now.checked_add(pause).unwrap_or(Timestamp::MAX),
        }
    }
}

/// After so many in a row that did not come, the rest is not asked for.
const MAX_UNKNOWN: usize = 20;

/// What came of the [`Entry`]s that were asked for: each of them is in exactly one of the lists.
#[derive(Debug, Clone)]
pub struct Fetched<F> {
    /// Those that could be read.
    pub items: Vec<Item<F>>,
    /// Those that are gone by now.
    pub gone: Vec<Href>,
    /// Those that could not be read.
    pub unreadable: Vec<Unreadable>,
    /// Those that did not come, for whatever reason. What is stored of them stays, and they are
    /// [asked for again](Dav::fetch_again).
    pub unknown: Vec<Waiting>,
}

impl<F> Default for Fetched<F> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            gone: Vec::new(),
            unreadable: Vec::new(),
            unknown: Vec::new(),
        }
    }
}

/// What to do with a portion whose answer can't be used.
enum Portion {
    Answer(Multi),
    /// Fewer at a time.
    Halve,
    /// The server knows no such question.
    OneByOne,
}

/// What came of one that was asked for by itself.
enum One<F> {
    Item(Box<Item<F>>),
    /// `404`.
    Missing,
    Unreadable(Problem),
    Failed(Option<Problem>),
}

impl Dav {
    /// Fetches what [`changes`](Self::changes) named. When it fails, nothing of it is known; so the core gives it as many
    /// as it stores at once (a hundred or so), not a whole calendar.
    ///
    /// # Errors
    /// The network, the sign-in, a busy server, or one that fails with everything.
    pub async fn fetch<F: File>(&self, at: &Collection, entries: &[Entry]) -> Result<Fetched<F>> {
        if F::KIND != self.kind() {
            return Err(DavError::Unsupported);
        }
        let mut fetched = Fetched::default();
        // Those that are gone, if the calendar says so too.
        let mut missing: Vec<Entry> = Vec::new();
        let mut one_by_one = false;
        let mut single: Vec<Entry> = Vec::new();
        let size = self.limits().portion.max(1);
        let mut portions: Vec<&[Entry]> = entries.chunks(size).rev().collect();
        while let Some(portion) = portions.pop() {
            if one_by_one || portion.len() == 1 {
                single.extend_from_slice(portion);
                continue;
            }
            match self.portion::<F>(at, portion).await? {
                Portion::Answer(multi) => {
                    self.sort(&multi, portion, &mut fetched, &mut missing, &mut single)
                        .await?;
                }
                Portion::Halve if portion.len() > 1 => {
                    let (first, second) = portion.split_at(portion.len() / 2);
                    portions.push(second);
                    portions.push(first);
                }
                Portion::Halve => single.extend_from_slice(portion),
                Portion::OneByOne => {
                    one_by_one = true;
                    single.extend_from_slice(portion);
                }
            }
        }
        let now = Timestamp::now();
        let mut in_a_row = 0;
        for entry in single {
            if in_a_row == MAX_UNKNOWN && !missing.is_empty() {
                // Many can really be gone.
                let before = fetched.unknown.len();
                self.settle_missing(at, &mut missing, &mut fetched, now)
                    .await;
                if fetched.unknown.len() == before {
                    in_a_row = 0;
                }
            }
            if in_a_row == MAX_UNKNOWN {
                fetched.unknown.push(Waiting {
                    entry,
                    problem: None,
                    tries: 0,
                    next: now,
                });
                continue;
            }
            in_a_row += 1;
            match self.one::<F>(at, &entry).await? {
                One::Item(item) => {
                    fetched.items.push(*item);
                    in_a_row = 0;
                }
                One::Unreadable(problem) => {
                    tracing::debug!(?problem, "one at a calendar server can't be read");
                    fetched.unreadable.push(Unreadable { entry, problem });
                    in_a_row = 0;
                }
                One::Missing => missing.push(entry),
                One::Failed(problem) => {
                    tracing::debug!(?problem, "one at a calendar server did not come");
                    fetched.unknown.push(Waiting::new(entry, problem, 0, now));
                }
            }
        }
        self.settle_missing(at, &mut missing, &mut fetched, now)
            .await;
        Ok(fetched)
    }

    /// Asks again for those that did not come, as far as it is time for them. The others are
    /// [unknown](Fetched::unknown) as before.
    ///
    /// # Errors
    /// As [`fetch`](Self::fetch); then nothing of it is known, and the same ones are waited for.
    pub async fn fetch_again<F: File>(
        &self,
        at: &Collection,
        waiting: &[Waiting],
        now: Timestamp,
    ) -> Result<Fetched<F>> {
        let (due, later): (Vec<&Waiting>, Vec<&Waiting>) =
            waiting.iter().partition(|one| one.next <= now);
        let entries: Vec<Entry> = due.iter().map(|one| one.entry.clone()).collect();
        let mut fetched = self.fetch(at, &entries).await?;
        let tries: HashMap<&Href, u32> =
            due.iter().map(|one| (&one.entry.href, one.tries)).collect();
        for one in &mut fetched.unknown {
            let before = tries.get(&one.entry.href).copied().unwrap_or(0);
            *one = if one.tries == 0 {
                // It was not its turn.
                Waiting {
                    tries: before,
                    ..one.clone()
                }
            } else {
                Waiting::new(one.entry.clone(), one.problem, before, now)
            };
        }
        fetched.unknown.extend(later.into_iter().cloned());
        Ok(fetched)
    }

    /// Those the server had nothing for are gone if the calendar, listed now, is without them.
    async fn settle_missing<F>(
        &self,
        at: &Collection,
        missing: &mut Vec<Entry>,
        fetched: &mut Fetched<F>,
        now: Timestamp,
    ) {
        if missing.is_empty() {
            return;
        }
        // Whatever goes wrong here, the others came.
        let list = self.list(&at.href).await.ok();
        for entry in missing.drain(..) {
            if list
                .as_ref()
                .is_some_and(|list| !list.contains(&entry.href))
            {
                fetched.gone.push(entry.href);
            } else {
                fetched.unknown.push(Waiting::new(entry, None, 0, now));
            }
        }
    }

    async fn portion<F: File>(&self, at: &Collection, entries: &[Entry]) -> Result<Portion> {
        let (root, data) = match F::KIND {
            Kind::Calendars => ("C:calendar-multiget", "<C:calendar-data/>"),
            // Without a version a server makes a 3.0 of everything, and then that is what would be written back.
            Kind::Contacts if at.card_versions.v4 => (
                "A:addressbook-multiget",
                "<A:address-data content-type=\"text/vcard\" version=\"4.0\"/>",
            ),
            Kind::Contacts => ("A:addressbook-multiget", "<A:address-data/>"),
        };
        let hrefs = xml::hrefs(entries.iter().map(|entry| &entry.href));
        let call = Call::new("REPORT", at.href.url())
            .depth("1")
            .xml(xml::document(
                root,
                &format!("<D:prop><D:getetag/>{data}</D:prop>{hrefs}"),
            ));
        match self.listing(call).await {
            Ok(multi) => Ok(Portion::Answer(multi)),
            Err(
                DavError::BadAnswer(BadAnswer::Malformed | BadAnswer::TooLarge)
                | DavError::Server(_)
                | DavError::Offline(Network::Timeout | Network::Broken),
            ) => Ok(Portion::Halve),
            Err(
                DavError::Refused { .. }
                | DavError::Unsupported
                | DavError::Forbidden(_)
                | DavError::NotFound
                | DavError::BadAnswer(_),
            ) => Ok(Portion::OneByOne),
            Err(error) => Err(error),
        }
    }

    async fn sort<F: File>(
        &self,
        multi: &Multi,
        entries: &[Entry],
        fetched: &mut Fetched<F>,
        missing: &mut Vec<Entry>,
        single: &mut Vec<Entry>,
    ) -> Result<()> {
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        let mut open: HashMap<&Href, &Entry> =
            entries.iter().map(|entry| (&entry.href, entry)).collect();
        let mut texts = Vec::new();
        for reply in &multi.replies {
            let Ok(href) = self.resolve(base, &reply.href) else {
                continue;
            };
            let Some((_, entry)) = open.remove_entry(&href) else {
                continue;
            };
            if reply.is_gone() {
                missing.push(entry.clone());
                continue;
            }
            match content(F::KIND, reply).filter(|_| reply.is_there()) {
                // A letter was no text: the event by itself says which one it was.
                Some(text) if !(multi.is_damaged && text.contains('\u{fffd}')) => {
                    texts.push((entry.clone(), reply.version(), text.to_owned()));
                }
                _ => single.push(entry.clone()),
            }
        }
        // What the server said nothing about is neither gone nor there.
        single.extend(open.into_values().cloned());
        let read = tokio::task::spawn_blocking(move || {
            texts
                .into_iter()
                .map(|(entry, version, text)| {
                    let version = version.or_else(|| entry.listed.clone());
                    Item::read(
                        entry.href.clone(),
                        version,
                        entry.listed.clone(),
                        text.as_bytes(),
                    )
                    .map_err(|problem| Box::new(Unreadable { entry, problem }))
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|_| DavError::from(BadAnswer::Malformed))?;
        for one in read {
            match one {
                Ok(item) => fetched.items.push(item),
                Err(unreadable) => fetched.unreadable.push(*unreadable),
            }
        }
        Ok(())
    }

    async fn one<F: File>(&self, at: &Collection, entry: &Entry) -> Result<One<F>> {
        let accept = match F::KIND {
            Kind::Calendars => file::CALENDAR,
            Kind::Contacts => file::card_form(at.card_versions.v4),
        };
        let error = match self.get::<F>(&entry.href, accept).await {
            Ok(Ok(mut item)) => {
                item.listed.clone_from(&entry.listed);
                return Ok(One::Item(Box::new(item)));
            }
            Ok(Err(problem)) => return Ok(One::Unreadable(problem)),
            Err(error) => error,
        };
        match error {
            DavError::NotFound => Ok(One::Missing),
            DavError::BadAnswer(BadAnswer::SomethingElse) => Ok(One::Failed(None)),
            DavError::BadAnswer(BadAnswer::TooLarge) => Ok(One::Unreadable(Problem::TooLarge)),
            DavError::Server(_)
            | DavError::Forbidden(_)
            | DavError::Refused { .. }
            | DavError::Busy { .. }
            | DavError::Offline(Network::Timeout | Network::Broken) => {
                // Is it this one, or the server?
                if self.look_at(&at.href).await.is_err() {
                    return Err(error);
                }
                Ok(One::Failed(Some(match error {
                    DavError::Forbidden(_) => Problem::NotAllowed,
                    _ => Problem::ServerFails,
                })))
            }
            error => Err(error),
        }
    }

    /// Fetches one by its address, with the version it has now.
    pub(crate) async fn get<F: File>(
        &self,
        href: &Href,
        accept: &str,
    ) -> Result<std::result::Result<Item<F>, Problem>> {
        let call = Call::new("GET", href.url()).header("accept", accept);
        let answer = self.ask(call).await?;
        if !answer.is_success() {
            return Err(problem(&answer));
        }
        let version = answer.header("etag").map(str::to_owned);
        let href = href.clone();
        tokio::task::spawn_blocking(move || {
            Item::read(href, version.clone(), version, &answer.body)
        })
        .await
        .map_err(|_| BadAnswer::Malformed.into())
    }
}
