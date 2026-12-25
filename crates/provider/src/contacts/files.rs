//! A server whose things are files: which collections it has, what changed in one of them, and one file by itself. It knows
//! nothing of what is in a file.
//!
//! A round lists first and fetches then, some hundred files at a time: the cursor holds what is still to come, and what the
//! server lists, as many servers have no other way to say what changed.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use my_mail_dav::{
    BadAnswer, Collection, Collections, Dav, DavError, Entry, Fetched, File, Homes, Href, Item,
    Known, Mark, Problem, Waiting,
};
use my_mail_model::{Kept, RemoteId, Timestamp, stored};
use serde::{Deserialize, Serialize};

use super::error::{ContactError, ContactRefusal};
use super::{FORM, remote_id};

/// How many files one round fetches: as many as are stored in one transaction.
const PORTION: usize = 200;
/// How long a listing says how a collection is now. Rounds of all of them follow one another.
const FRESH: Duration = Duration::from_secs(60);
/// What a card says that is shown, or is about the card itself.
pub(super) const SHOWN: [&str; 20] = [
    "VERSION",
    "PRODID",
    "UID",
    "REV",
    "KIND",
    "FN",
    "N",
    "NICKNAME",
    "ORG",
    "TITLE",
    "EMAIL",
    "TEL",
    "ADR",
    "URL",
    "IMPP",
    "BDAY",
    "NOTE",
    "CATEGORIES",
    "X-ABLABEL",
    "X-ABADR",
];
const FILE: &str = "contact file";

/// A server, and what is asked of it once.
#[derive(Debug, Clone)]
pub(super) struct Server {
    pub(super) client: Dav,
    session: Arc<Mutex<Session>>,
}

#[derive(Debug, Default)]
struct Session {
    homes: Option<Homes>,
    collections: HashMap<Href, Listed>,
}

#[derive(Debug, Clone)]
struct Listed {
    collection: Collection,
    /// Until when it says whether anything changed; it says so once.
    fresh: Option<Instant>,
}

/// A file as it is kept.
#[derive(Serialize, Deserialize)]
struct KeptFile {
    href: String,
    version: Option<String>,
    listed: Option<String>,
    text: String,
    is_whole: bool,
    /// The version it was made from by a change of ours alone, so that whoever knows that one knows everything in this one.
    #[serde(default)]
    made_from: Option<String>,
}

/// A file from what was kept of it, when it is the one with this id.
pub(super) fn read_kept<F: File>(kept: &Kept, id: &RemoteId) -> Result<Item<F>, ContactRefusal> {
    let file: KeptFile =
        stored::read(FILE, FORM, kept.as_str()).map_err(|_| ContactRefusal::Kept)?;
    if file.href != id.as_str() {
        return Err(ContactRefusal::Kept);
    }
    let href = file.href.parse().map_err(|_| ContactRefusal::Kept)?;
    Item::of_stored(href, file.version, file.listed, &file.text, file.is_whole)
        .map_err(|_| ContactRefusal::Kept)
}

/// Whether a card in a file says something else than what is shown; `None` when it is no such file, or not all of it.
pub(super) fn holds_more(kept: &Kept) -> Option<bool> {
    let file: KeptFile = stored::read(FILE, FORM, kept.as_str()).ok()?;
    let cards = my_mail_ical::Contact::read_all(file.text.as_bytes()).ok()?;
    let says_more = cards.iter().any(|card| {
        let properties = card.component().properties();
        properties
            .iter()
            .any(|one| !SHOWN.iter().any(|name| one.is(name)))
    });
    (says_more || file.is_whole).then_some(says_more)
}

/// Whether what was kept says that it was made from this version by a change of ours alone.
pub(super) fn is_made_from<F>(kept: &Kept, seen: &Item<F>) -> bool
where
    F: File,
{
    let made: Option<KeptFile> = stored::read(FILE, FORM, kept.as_str()).ok();
    let from = made.and_then(|file| file.made_from);
    from.is_some() && from.as_deref() == seen.version()
}

pub(super) fn keep<F: File>(item: &Item<F>, made_from: Option<&str>) -> Option<Kept> {
    let file = KeptFile {
        href: item.href.as_str().to_owned(),
        version: item.version().map(str::to_owned),
        listed: item.listed().map(str::to_owned),
        text: item.to_text(),
        is_whole: item.is_whole(),
        made_from: made_from.map(str::to_owned),
    };
    stored::write(FILE, FORM, &file).ok().map(Kept::new)
}

/// Where a round ended. Addresses within the collection are kept without what they all begin with.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Place {
    mark: Option<String>,
    known: BTreeMap<String, Option<String>>,
    waiting: Vec<WaitingFile>,
    pending: Vec<(String, Option<String>)>,
    /// The first reading is not through yet.
    is_full: bool,
}

#[derive(Serialize, Deserialize)]
struct WaitingFile {
    name: String,
    listed: Option<String>,
    problem: Option<WaitingFor>,
    tries: u32,
    since: Timestamp,
    next: Timestamp,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WaitingFor {
    NotAllowed,
    ServerFails,
}

/// What a portion of a round came to.
pub(super) struct Portion<F> {
    /// Those that could be read.
    pub(super) items: Vec<Item<F>>,
    /// Those that are gone.
    pub(super) gone: Vec<RemoteId>,
    /// Those that are there and whose text did not come or could not be read.
    pub(super) unreadable: Vec<RemoteId>,
    /// Those the user should hear of.
    pub(super) stuck: Vec<RemoteId>,
    /// How many could not be named or found out.
    pub(super) unnamed: usize,
    /// It is a part of a reading from the start.
    pub(super) is_full: bool,
    /// There is more now.
    pub(super) has_more: bool,
}

fn short<'a>(base: &str, href: &'a Href) -> &'a str {
    let whole = href.as_str();
    whole
        .strip_prefix(base)
        .filter(|rest| !rest.contains(':'))
        .unwrap_or(whole)
}

fn long(base: &str, name: &str) -> Option<Href> {
    if name.contains("://") {
        return name.parse().ok();
    }
    format!("{base}{name}").parse().ok()
}

fn to_model(at: jiff::Timestamp) -> Timestamp {
    Timestamp::from_unix_millis(at.as_millisecond())
}

fn from_model(at: Timestamp) -> Option<jiff::Timestamp> {
    jiff::Timestamp::from_millisecond(at.unix_millis()).ok()
}

impl WaitingFile {
    fn of(base: &str, one: &Waiting) -> Self {
        Self {
            name: short(base, &one.entry.href).to_owned(),
            listed: one.entry.listed.clone(),
            problem: one.problem.map(|problem| {
                if problem == Problem::NotAllowed {
                    WaitingFor::NotAllowed
                } else {
                    WaitingFor::ServerFails
                }
            }),
            tries: one.tries,
            since: to_model(one.since),
            next: to_model(one.next),
        }
    }

    fn read(&self, base: &str) -> Option<Waiting> {
        Some(Waiting {
            entry: Entry {
                href: long(base, &self.name)?,
                listed: self.listed.clone(),
            },
            problem: self.problem.map(|problem| match problem {
                WaitingFor::NotAllowed => Problem::NotAllowed,
                WaitingFor::ServerFails => Problem::ServerFails,
            }),
            tries: self.tries,
            since: from_model(self.since)?,
            next: from_model(self.next)?,
        })
    }
}

impl Place {
    /// Where the first reading begins.
    pub(super) fn start() -> Self {
        Self {
            is_full: true,
            ..Self::default()
        }
    }

    fn forget(&mut self, base: &str, gone: &Href) {
        if self.known.remove(short(base, gone)).is_none() {
            // The server writes it in another way than before.
            let is_it = |name: &str| long(base, name).as_ref() == Some(gone);
            self.known.retain(|name, _| !is_it(name));
        }
    }

    fn note(&mut self, base: &str, entry: &Entry) -> Option<RemoteId> {
        let name = short(base, &entry.href).to_owned();
        self.known.insert(name, entry.listed.clone());
        remote_id(entry.href.as_str())
    }

    /// Takes in what was fetched.
    fn take<F: File>(&mut self, base: &str, fetched: Fetched<F>, portion: &mut Portion<F>) {
        for gone in &fetched.gone {
            self.forget(base, gone);
            portion.gone.extend(remote_id(gone.as_str()));
        }
        for item in fetched.items {
            let entry = Entry {
                href: item.href.clone(),
                listed: item.listed().map(str::to_owned),
            };
            match self.note(base, &entry) {
                Some(_) => portion.items.push(item),
                None => portion.unnamed += 1,
            }
        }
        for one in &fetched.unreadable {
            match self.note(base, &one.entry) {
                Some(id) => portion.unreadable.push(id),
                None => portion.unnamed += 1,
            }
        }
        for one in &fetched.unknown {
            let Some(id) = self.note(base, &one.entry) else {
                portion.unnamed += 1;
                continue;
            };
            if one.is_stuck() {
                portion.stuck.push(id.clone());
            }
            if portion.is_full {
                // It is there, whatever is stored of it.
                portion.unreadable.push(id);
            }
        }
        let waiting = fetched.unknown.iter();
        self.waiting = waiting.map(|one| WaitingFile::of(base, one)).collect();
    }
}

impl Server {
    pub(super) fn new(client: Dav) -> Self {
        Self {
            client,
            session: Arc::default(),
        }
    }

    fn session<T>(&self, use_it: impl FnOnce(&mut Session) -> T) -> T {
        // What it holds is whole after every step, whoever stopped in the middle.
        use_it(&mut self.session.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(super) async fn homes(&self) -> Result<Homes, DavError> {
        if let Some(homes) = self.session(|session| session.homes.clone()) {
            return Ok(homes);
        }
        let homes = self.client.homes().await?;
        self.session(|session| session.homes = Some(homes.clone()));
        Ok(homes)
    }

    pub(super) async fn list(&self, known: &[Href]) -> Result<Collections, DavError> {
        let homes = self.homes().await?;
        let found = self.client.collections(&homes, known).await?;
        let fresh = Instant::now().checked_add(FRESH);
        self.session(|session| {
            for gone in &found.gone {
                session.collections.remove(gone);
            }
            for collection in &found.list {
                let listed = Listed {
                    collection: collection.clone(),
                    fresh,
                };
                session.collections.insert(collection.href.clone(), listed);
            }
        });
        Ok(found)
    }

    fn listed(&self, href: &Href, is_new: bool) -> Option<Collection> {
        self.session(|session| {
            let listed = session.collections.get_mut(href)?;
            let is_fresh = listed.fresh.is_some_and(|until| Instant::now() < until);
            if is_new {
                listed.fresh = None;
            }
            (is_fresh || !is_new).then(|| listed.collection.clone())
        })
    }

    /// The collection at `id`; `is_new` when it has to say whether anything changed.
    pub(super) async fn collection(
        &self,
        id: &RemoteId,
        is_new: bool,
    ) -> Result<Collection, ContactError> {
        let href: Href = id
            .as_str()
            .parse()
            .map_err(|_| ContactRefusal::Invalid("no address book of a server"))?;
        if let Some(known) = self.listed(&href, is_new) {
            return Ok(known);
        }
        let found = self.list(std::slice::from_ref(&href)).await?;
        if found.gone.contains(&href) {
            return Err(DavError::NotFound.into());
        }
        // `None`: the server said neither that it is there nor that it is not.
        let now = found.list.iter().any(|one| one.href == href);
        let now = now.then(|| self.listed(&href, is_new)).flatten();
        now.ok_or_else(|| DavError::BadAnswer(BadAnswer::Incomplete).into())
    }

    /// What changed in the collection at `id` since `place`, as much as is stored at once.
    pub(super) async fn round<F: File>(
        &self,
        id: &RemoteId,
        place: &mut Place,
    ) -> Result<Portion<F>, ContactError> {
        let base = id.as_str();
        let mut portion = Portion {
            items: Vec::new(),
            gone: Vec::new(),
            unreadable: Vec::new(),
            stuck: Vec::new(),
            unnamed: 0,
            is_full: place.is_full,
            has_more: false,
        };
        let at = self.collection(id, place.pending.is_empty()).await?;
        if place.pending.is_empty() {
            let known = place.known.iter();
            let known: Known = known
                .filter_map(|(name, listed)| Some((long(base, name)?, listed.clone())))
                .collect();
            let mark: Option<Mark> = place.mark.as_deref().and_then(|mark| mark.parse().ok());
            let changes = self.client.changes(&at, mark.as_ref(), &known).await?;
            for gone in &changes.gone {
                place.forget(base, gone);
                portion.gone.extend(remote_id(gone.as_str()));
            }
            portion.unnamed = changes.doubtful;
            place.mark = changes.mark.map(|mark| mark.to_string());
            let new = changes.changed.into_iter();
            place.pending = new
                .map(|entry| (short(base, &entry.href).to_owned(), entry.listed))
                .collect();
        }
        let rest = place.pending.split_off(place.pending.len().min(PORTION));
        let named: Vec<Entry> = std::mem::replace(&mut place.pending, rest)
            .into_iter()
            .filter_map(|(name, listed)| {
                let href = long(base, &name)?;
                Some(Entry { href, listed })
            })
            .collect();
        let waiting = place.waiting.iter();
        let waiting: Vec<Waiting> = waiting.filter_map(|one| one.read(base)).collect();
        portion.has_more = !place.pending.is_empty();
        if !named.is_empty() || !waiting.is_empty() {
            let now = jiff::Timestamp::now();
            let fetched = self.client.fetch(&at, &named, &waiting, now).await?;
            place.take(base, fetched, &mut portion);
        }
        place.is_full &= portion.has_more;
        Ok(portion)
    }

    /// The file at `id` as it is now; `None` when it is not there.
    pub(super) async fn file<F: File>(
        &self,
        at: &Collection,
        id: &RemoteId,
    ) -> Result<Option<Item<F>>, ContactError> {
        let href: Href = id
            .as_str()
            .parse()
            .map_err(|_| ContactRefusal::Invalid("no file of a server"))?;
        let entry = Entry { href, listed: None };
        let now = jiff::Timestamp::now();
        let fetched = self.client.fetch(at, &[entry], &[], now).await?;
        if let Some(item) = fetched.items.into_iter().next() {
            return Ok(Some(item));
        }
        if !fetched.gone.is_empty() {
            return Ok(None);
        }
        if !fetched.unreadable.is_empty() {
            return Err(DavError::NotReadWhole.into());
        }
        Err(DavError::BadAnswer(BadAnswer::Incomplete).into())
    }
}

/// What is kept of a file with this text.
#[cfg(test)]
pub(super) fn kept_text(text: &str, is_whole: bool) -> Kept {
    let file = KeptFile {
        href: "/book/ann.vcf".to_owned(),
        version: None,
        listed: None,
        text: text.to_owned(),
        is_whole,
        made_from: None,
    };
    Kept::new(stored::write(FILE, FORM, &file).unwrap())
}
