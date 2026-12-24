//! What changed in a calendar or an address book since the last time.
//!
//! | The server | A round is |
//! | --- | --- |
//! | keeps a record of changes (RFC 6578) | the question "what since this mark?" |
//! | tells a version of the whole (`getctag`) | nothing while it is the same, else the list compared |
//! | neither | the list compared |
//!
//! **Missing is not gone.** A list can be cut short, be empty by mistake, or leave out what lies far ahead. What is
//! known and not in a list is asked for by its own address, and is gone only when the server says so there. What nobody can say
//! stays, and the next round begins again. A bare `404` can come from a proxy whose server is away for a moment: it
//! counts only when the calendar itself is listed after it, and without that one.
//!
//! **A mark is for this calendar.** An answer that names anything outside of it is about another one, and no mark is
//! taken from it.
//!
//! The first round never asks for "all changes since ever", though the standard has it: Zoho answers that with an
//! empty list, and the list of what is there says the same.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::str::FromStr;

use crate::answer::{Multi, Reply};
use crate::client::Dav;
use crate::collections::Collection;
use crate::error::{BadAnswer, DavError, Result};
use crate::href::Href;
use crate::http::Call;
use crate::service::Kind;
use crate::xml::{self, Space, escape};

/// How many answers in a row may say "there is more".
const MAX_PARTS: usize = 1000;
/// How many addresses are asked about in one request, when only their version is wanted.
const PORTION: usize = 200;
/// How many are asked about one by one in one round.
const MAX_SINGLE: usize = 100;
/// After so many the server fails with, the rest stays open.
const MAX_FAILED: usize = 20;

/// What is known of a calendar or address book: every address with the version it was listed with
/// ([`Item::listed`](crate::Item::listed)), those that could not be read too.
pub type Known = HashMap<Href, Option<String>>;

/// Where the last round ended. To be stored, as text.
#[derive(Clone, PartialEq, Eq)]
pub enum Mark {
    /// The server's word for "until here".
    Changes(String),
    /// The version of the whole.
    Version(String),
}

impl fmt::Debug for Mark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Changes(_) => "Changes",
            Self::Version(_) => "Version",
        })
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changes(token) => write!(formatter, "changes {token}"),
            Self::Version(version) => write!(formatter, "version {version}"),
        }
    }
}

/// A text that is no mark. The next round then begins without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a mark")]
pub struct InvalidMark;

impl FromStr for Mark {
    type Err = InvalidMark;

    fn from_str(text: &str) -> std::result::Result<Self, InvalidMark> {
        match text.split_once(' ') {
            Some(("changes", token)) => Ok(Self::Changes(token.to_owned())),
            Some(("version", version)) => Ok(Self::Version(version.to_owned())),
            _ => Err(InvalidMark),
        }
    }
}

/// Something that is new or changed and has to be [fetched](crate::Dav::fetch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Where it is.
    pub href: Href,
    /// The version it is listed with.
    pub listed: Option<String>,
}

/// One round.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    /// New or changed, to be fetched.
    pub changed: Vec<Entry>,
    /// Surely gone.
    pub gone: Vec<Href>,
    /// Where to begin next time, **once everything in this round was stored**. `None`: from the beginning, because
    /// something could not be found out.
    pub mark: Option<Mark>,
    /// How many could not be found out. What is known of them stays.
    pub doubtful: usize,
}

/// What a sync report says.
enum Report {
    Done(Changes),
    /// It can't be used: the mark is too old, or the server fails with it.
    FromTheBeginning,
}

impl Dav {
    /// What changed since `since`. Without a mark, or with one the server no longer knows, the whole list is compared
    /// with `known`: the result is the same, only slower.
    ///
    /// # Errors
    /// What can go wrong with any question. [`DavError::NotFound`]: the calendar itself is gone, which
    /// [`Dav::collections`] confirms.
    pub async fn changes(
        &self,
        at: &Collection,
        since: Option<&Mark>,
        known: &Known,
    ) -> Result<Changes> {
        if let Some(Mark::Changes(token)) = since
            && let Report::Done(changes) = self.report(at, token, known).await?
        {
            return Ok(changes);
        }
        self.compare(at, since, known).await
    }

    async fn report(&self, at: &Collection, token: &str, known: &Known) -> Result<Report> {
        let mut token = token.to_owned();
        let mut seen: HashMap<Href, Option<Entry>> = HashMap::new();
        let mut doubtful = 0;
        for _ in 0..MAX_PARTS {
            let call = Call::new("REPORT", at.href.url())
                .depth("0")
                .xml(xml::document(
                    "D:sync-collection",
                    &format!(
                        "<D:sync-token>{}</D:sync-token><D:sync-level>1</D:sync-level>\
                         <D:prop><D:getetag/><D:resourcetype/></D:prop>",
                        escape(&token)
                    ),
                ));
            let multi = match self.listing(call).await {
                Ok(multi) => multi,
                Err(
                    DavError::Refused { .. }
                    | DavError::Forbidden(_)
                    | DavError::NotFound
                    | DavError::Unsupported
                    | DavError::Server(_)
                    | DavError::Full
                    | DavError::BadAnswer(_),
                ) => {
                    tracing::debug!("a mark can't be used any more");
                    return Ok(Report::FromTheBeginning);
                }
                Err(error) => return Err(error),
            };
            let Some(next) = multi.token.clone() else {
                return Ok(Report::FromTheBeginning);
            };
            doubtful += multi.unreadable;
            let mut has_more = false;
            let mut elsewhere = 0;
            let members = self.members(&multi, at, &mut elsewhere)?;
            if elsewhere > 0 {
                tracing::debug!("the answer about changes is not about this calendar alone");
                return Ok(Report::FromTheBeginning);
            }
            for (href, reply) in members {
                if href == at.href {
                    has_more |= reply.status == Some(507);
                } else if reply.is_gone() {
                    seen.insert(href, None);
                } else if !reply.is_there() {
                    doubtful += 1;
                } else if !reply.is_collection() {
                    let listed = reply.version();
                    seen.insert(href.clone(), Some(Entry { href, listed }));
                }
            }
            if !has_more {
                let missing = seen
                    .iter()
                    .filter(|(href, entry)| entry.is_none() && known.contains_key(href))
                    .map(|(href, _)| href.clone())
                    .collect();
                let changed = seen.into_values().flatten().collect();
                let round = self
                    .settle(at, changed, missing, known, doubtful, Mark::Changes(next))
                    .await?;
                return Ok(Report::Done(round));
            }
            if next == token {
                return Ok(Report::FromTheBeginning);
            }
            token = next;
        }
        Ok(Report::FromTheBeginning)
    }

    async fn compare(
        &self,
        at: &Collection,
        since: Option<&Mark>,
        known: &Known,
    ) -> Result<Changes> {
        // The mark first and the list after it: what happens in between comes twice, not never.
        let now = self.look_at(&at.href).await?.ok_or(DavError::NotFound)?;
        let mark = match (now.can_sync, now.token, now.version) {
            (true, Some(token), _) => Some(Mark::Changes(token)),
            (_, _, Some(version)) => Some(Mark::Version(version)),
            _ => None,
        };
        if let (Some(Mark::Version(old)), Some(Mark::Version(new))) = (since, &mark)
            && old == new
        {
            return Ok(Changes {
                mark,
                ..Changes::default()
            });
        }
        let call = Call::new("PROPFIND", at.href.url())
            .depth("1")
            .xml(xml::document(
                "D:propfind",
                "<D:prop><D:getetag/><D:resourcetype/></D:prop>",
            ));
        let multi = self.listing(call).await?;
        let mut doubtful = multi.unreadable;
        let mut has_itself = false;
        let mut changed = Vec::new();
        let mut there = HashSet::new();
        for (href, reply) in self.members(&multi, at, &mut doubtful)? {
            if href == at.href {
                has_itself = true;
                if reply.status == Some(507) {
                    doubtful += 1;
                }
            } else if reply.is_gone() {
                // It is asked about below.
            } else if !reply.is_there() {
                doubtful += 1;
                there.insert(href);
            } else if !reply.is_collection() && there.insert(href.clone()) {
                let listed = reply.version();
                changed.push(Entry { href, listed });
            }
        }
        if !has_itself && there.is_empty() {
            // An answer to another question than ours.
            return Err(BadAnswer::Incomplete.into());
        }
        let missing = known
            .keys()
            .filter(|href| !there.contains(*href))
            .cloned()
            .collect();
        let mut round = self
            .settle(
                at,
                changed,
                missing,
                known,
                doubtful,
                Mark::Version(String::new()),
            )
            .await?;
        round.mark = round.mark.and(mark);
        Ok(round)
    }

    fn is_about(&self, multi: &Multi, reply: &Reply, href: &Href) -> bool {
        multi
            .base
            .as_ref()
            .and_then(|base| self.resolve(base, &reply.href).ok())
            .is_some_and(|about| about == *href)
    }

    /// The replies about what is directly in the collection, and about itself.
    fn members<'a>(
        &self,
        multi: &'a Multi,
        at: &Collection,
        doubtful: &mut usize,
    ) -> Result<Vec<(Href, &'a Reply)>> {
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        let mut members = Vec::with_capacity(multi.replies.len());
        for reply in &multi.replies {
            match self.resolve(base, &reply.href) {
                Ok(href) if href == at.href || href.is_in(&at.href) => members.push((href, reply)),
                // Something deeper, which is not asked for.
                Ok(href) if href.is_below(&at.href) => {}
                // It is about another calendar, or partly.
                Ok(_) | Err(_) => *doubtful += 1,
            }
        }
        Ok(members)
    }

    async fn settle(
        &self,
        at: &Collection,
        mut changed: Vec<Entry>,
        missing: Vec<Href>,
        known: &Known,
        mut doubtful: usize,
        mark: Mark,
    ) -> Result<Changes> {
        let mut gone = Vec::new();
        self.look_for(at, missing, &mut changed, &mut gone, &mut doubtful)
            .await?;
        // One without a version could have changed at any time.
        changed.retain(|entry| {
            entry.listed.is_none() || known.get(&entry.href) != Some(&entry.listed)
        });
        Ok(Changes {
            changed,
            gone,
            mark: (doubtful == 0).then_some(mark),
            doubtful,
        })
    }

    /// Asks about each of `missing` by its own address.
    async fn look_for(
        &self,
        at: &Collection,
        missing: Vec<Href>,
        there: &mut Vec<Entry>,
        gone: &mut Vec<Href>,
        doubtful: &mut usize,
    ) -> Result<()> {
        let mut single = Vec::new();
        for portion in missing.chunks(PORTION) {
            let mut open: HashSet<Href> = portion.iter().cloned().collect();
            match self.versions(at, portion).await {
                Ok(multi) => {
                    for (href, reply) in self.members(&multi, at, &mut 0)? {
                        if !open.contains(&href) {
                            continue;
                        }
                        if reply.is_gone() {
                            open.remove(&href);
                            gone.push(href);
                        } else if let (true, Some(listed)) = (reply.is_there(), reply.version()) {
                            open.remove(&href);
                            there.push(Entry {
                                href,
                                listed: Some(listed),
                            });
                        }
                    }
                }
                // One of them can be the reason: each is asked about by itself.
                Err(error) => self.is_only_there(at, error).await?,
            }
            single.extend(open);
        }
        *doubtful += single.len().saturating_sub(MAX_SINGLE);
        let mut away = Vec::new();
        let mut failed = 0;
        for href in single.into_iter().take(MAX_SINGLE) {
            if failed == MAX_FAILED {
                *doubtful += 1;
                continue;
            }
            let call = Call::new("PROPFIND", href.url())
                .lone()
                .depth("0")
                .xml(xml::document("D:propfind", "<D:prop><D:getetag/></D:prop>"));
            match self.listing(call).await {
                Ok(multi) => match multi.replies.first() {
                    Some(reply) if reply.is_gone() && self.is_about(&multi, reply, &href) => {
                        gone.push(href);
                    }
                    Some(reply) if reply.is_there() && self.is_about(&multi, reply, &href) => {
                        there.push(Entry {
                            listed: reply.version(),
                            href,
                        });
                    }
                    _ => *doubtful += 1,
                },
                Err(DavError::NotFound) => away.push(href),
                Err(error) => {
                    self.is_only_there(at, error).await?;
                    failed += 1;
                    *doubtful += 1;
                }
            }
        }
        if away.is_empty() {
            return Ok(());
        }
        match self.list(&at.href).await {
            Ok(list) => {
                let (still, away): (Vec<_>, Vec<_>) =
                    away.into_iter().partition(|href| list.contains(href));
                *doubtful += still.len();
                gone.extend(away);
            }
            Err(
                error @ (DavError::Offline(_) | DavError::Busy { .. } | DavError::SignInRefused),
            ) => return Err(error),
            Err(_) => *doubtful += away.len(),
        }
        Ok(())
    }

    /// After an error with single events or contacts: is it about them alone, or does nothing work?
    ///
    /// # Errors
    /// The same error, when the calendar itself doesn't answer either.
    pub(crate) async fn is_only_there(&self, at: &Collection, error: DavError) -> Result<()> {
        match self.look_at(&at.href).await {
            Ok(_) => Ok(()),
            Err(_) => Err(error),
        }
    }

    /// Every address in the collection `at`, as it lists them now.
    ///
    /// # Errors
    /// [`BadAnswer::Incomplete`] for a list with anything doubtful in it: what is missing in it says nothing.
    pub(crate) async fn list(&self, at: &Href) -> Result<HashSet<Href>> {
        let call = Call::new("PROPFIND", at.url())
            .depth("1")
            .xml(xml::document(
                "D:propfind",
                "<D:prop><D:getetag/><D:resourcetype/></D:prop>",
            ));
        let multi = self.listing(call).await?;
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        let mut there = HashSet::with_capacity(multi.replies.len());
        let mut has_itself = false;
        let mut is_whole = multi.unreadable == 0;
        for reply in &multi.replies {
            match self.resolve(base, &reply.href) {
                Ok(href) if href == *at => {
                    has_itself = true;
                    // `507`: the list was cut short.
                    is_whole &= reply.is_there();
                }
                Ok(href) if href.is_below(at) => {
                    if !reply.is_gone() {
                        there.insert(href);
                    }
                }
                Ok(_) | Err(_) => is_whole = false,
            }
        }
        if has_itself && is_whole {
            Ok(there)
        } else {
            Err(BadAnswer::Incomplete.into())
        }
    }

    /// Whether something is really gone after its address said `404`: the collection it was in is listed, and without it.
    ///
    /// # Errors
    /// [`DavError::OutcomeUnknown`] when nobody can say.
    pub(crate) async fn is_absent(&self, href: &Href) -> Result<bool> {
        match self.list(&href.parent()).await {
            Ok(list) => Ok(!list.contains(href)),
            Err(_) => Err(DavError::OutcomeUnknown),
        }
    }

    /// The versions of these alone.
    async fn versions(&self, at: &Collection, hrefs: &[Href]) -> Result<Multi> {
        let root = match self.kind() {
            Kind::Calendars => "C:calendar-multiget",
            Kind::Contacts => "A:addressbook-multiget",
        };
        let hrefs = xml::hrefs(hrefs);
        let call = Call::new("REPORT", at.href.url())
            .lone()
            .depth("1")
            .xml(xml::document(
                root,
                &format!("<D:prop><D:getetag/></D:prop>{hrefs}"),
            ));
        self.listing(call).await
    }
}

/// Whether an answer about one address holds its content.
pub(crate) fn content(kind: Kind, reply: &Reply) -> Option<&str> {
    let (space, name) = match kind {
        Kind::Calendars => (Space::CalDav, "calendar-data"),
        Kind::Contacts => (Space::CardDav, "address-data"),
    };
    reply.property(space, name).map(|data| &*data.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_stored_as_text() {
        for mark in [
            Mark::Changes("http://sabre.io/ns/sync/12".into()),
            Mark::Version("\"a b\"".into()),
        ] {
            assert_eq!(mark.to_string().parse(), Ok(mark.clone()));
            assert!(!format!("{mark:?}").contains("a b"));
        }
        for text in ["", "changes", "other 1"] {
            assert_eq!(text.parse::<Mark>(), Err(InvalidMark), "{text}");
        }
    }
}
