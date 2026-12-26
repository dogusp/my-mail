//! The calendars at a `CalDAV` server, whose events are files: a series with everything that is different about single
//! occurrences is one, and every change writes the whole of it.
//!
//! - The id of an event is the address of its file; that of an occurrence with something of its own is made of it.
//! - One kept text holds the file. Occurrences have none, unless the file says nothing of the series.
//! - Whether the server tells people is found out at the start, and once more when it did not say it.
//! - A round lists first and fetches then, some hundred files at a time: the cursor holds what is still to come, and what
//!   the server lists, as many servers have no other way to say what changed.

mod asking;
mod carrying;
mod cut;
mod managing;
pub(super) mod moving;
mod saving;
mod taking;
mod visible;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use my_mail_dav::{
    BadAnswer, Choice, Collection, Dav, DavError, Deleted, Entry, Fetched, Homes, Href, Item,
    Known, Mark, Outcome, Problem, Waiting, name_for,
};
use my_mail_ical::{
    Address, AlarmAction, Attendee, Calendar, CalendarTime, Component, Differences, Event,
    Organizer, Property, Series, Status, Trigger,
};
use my_mail_model::{
    Answer, CalendarAbilities, CalendarHabits, CalendarRecord, CalendarRights, CategoryName,
    Changeable, Clock, CountedBy, Description, EmailAddress, EventCall, EventDraft, EventField,
    EventKind, EventNews, EventOutcome, EventRecord, EventSaved, EventSeen, EventTime, EventWish,
    EventWork, Invitations, Invitee, Kept, NewItemKey, Online, PlaceName, Reminder, ReminderAt,
    Reminders, RemoteCalendar, RemoteId, Reply, Rgb, ShortMonths, ShowAs, StoredEvent, Subject,
    Telling, TellingChoice, Timestamp, Told, stored,
};
use serde::{Deserialize, Serialize};

use super::error::{CalendarError, Refusal};
use super::{
    Attempt, CalendarList, CalendarRound, Cursor, FORM, aside, check_rule, remote_id, rules, times,
    words,
};

pub(super) use saving::Reading;
pub use taking::is_answered_by_mail;
pub use visible::{looks_as_wished, moved_looks_the_same};

pub(super) const HABITS: CalendarHabits = CalendarHabits {
    counted_by: CountedBy::Us,
    short_months: ShortMonths::None,
    series_change_resets: false,
    rich_text: false,
    moves_files: true,
};
/// How many files one round fetches: as many as are stored in one transaction.
const PORTION: usize = 200;
/// How long a listing says how a calendar is now. Rounds of all calendars follow one another.
const FRESH: Duration = Duration::from_secs(60);
const FILE: &str = "calendar file";
/// How often a call begins again because others answered meanwhile.
const LOOKS: usize = 3;

/// The calendars at a server.
#[derive(Debug, Clone)]
pub struct CalDav {
    client: Dav,
    me: EmailAddress,
    pub(super) own: TimeZone,
    session: Arc<Mutex<Session>>,
}

/// What is asked once: where the calendars are, and what the server said of each.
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
struct File {
    href: String,
    version: Option<String>,
    listed: Option<String>,
    text: String,
    is_whole: bool,
}

/// The meeting in what was kept of an event at a `CalDAV` server, as a message about it is judged against it. `None` for what
/// another provider kept, for a task, and for a file that was not read whole, which is never written.
#[must_use]
pub fn meeting_of(kept: &Kept) -> Option<Series> {
    let item = read_item(kept).ok().filter(Item::is_whole)?;
    item.file.series.into_iter().next()
}

pub(super) fn read_item(kept: &Kept) -> Result<Item<Calendar>, Refusal> {
    let file: File = stored::read(FILE, FORM, kept.as_str()).map_err(|_| Refusal::Kept)?;
    let href = file.href.parse().map_err(|_| Refusal::Kept)?;
    Item::of_stored(href, file.version, file.listed, &file.text, file.is_whole)
        .map_err(|_| Refusal::Kept)
}

fn keep(item: &Item<Calendar>) -> Option<Kept> {
    let file = File {
        href: item.href.as_str().to_owned(),
        version: item.version().map(str::to_owned),
        listed: item.listed().map(str::to_owned),
        text: item.to_text(),
        is_whole: item.is_whole(),
    };
    stored::write(FILE, FORM, &file).ok().map(Kept::new)
}

/// Where a round ended. Addresses within the calendar are kept without what they all begin with.
#[derive(Default, Serialize, Deserialize)]
struct Place {
    mark: Option<String>,
    known: BTreeMap<String, Option<String>>,
    waiting: Vec<WaitingFile>,
    pending: Vec<(String, Option<String>)>,
    /// The first reading is not through yet.
    is_full: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Marked {
    Dav(Place),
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

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WaitingFor {
    NotAllowed,
    ServerFails,
}

fn short<'a>(calendar: &str, href: &'a Href) -> &'a str {
    let whole = href.as_str();
    whole
        .strip_prefix(calendar)
        .filter(|rest| !rest.contains(':'))
        .unwrap_or(whole)
}

fn long(calendar: &str, name: &str) -> Option<Href> {
    if name.contains("://") {
        return name.parse().ok();
    }
    format!("{calendar}{name}").parse().ok()
}

impl WaitingFile {
    fn of(calendar: &str, one: &Waiting) -> Self {
        Self {
            name: short(calendar, &one.entry.href).to_owned(),
            listed: one.entry.listed.clone(),
            problem: one.problem.map(|problem| {
                if problem == Problem::NotAllowed {
                    WaitingFor::NotAllowed
                } else {
                    WaitingFor::ServerFails
                }
            }),
            tries: one.tries,
            since: times::to_model(one.since),
            next: times::to_model(one.next),
        }
    }

    fn read(&self, calendar: &str) -> Option<Waiting> {
        Some(Waiting {
            entry: Entry {
                href: long(calendar, &self.name)?,
                listed: self.listed.clone(),
            },
            problem: self.problem.as_ref().map(|problem| match problem {
                WaitingFor::NotAllowed => Problem::NotAllowed,
                WaitingFor::ServerFails => Problem::ServerFails,
            }),
            tries: self.tries,
            since: times::from_model(self.since)?,
            next: times::from_model(self.next)?,
        })
    }
}

const fn telling(asked: Telling) -> my_mail_dav::Telling {
    use my_mail_dav::Telling as Dav;
    match asked {
        Telling::People => Dav::People,
        // The second never comes as far as this (`Client::settled`): it would be refused, and nobody told.
        Telling::Nobody | Telling::ByServerOnly => Dav::Nobody,
        Telling::Chosen(TellingChoice::ByMail) => Dav::Chosen(Choice::ByMail),
        Telling::Chosen(TellingChoice::Nobody) => Dav::Chosen(Choice::Nobody),
    }
}

/// The whole file went.
fn removed(item: &Item<Calendar>, told: Told) -> EventOutcome {
    let id = remote_id(item.href.as_str());
    EventOutcome::Done(EventSaved {
        news: id.map(EventNews::Removed).into_iter().collect(),
        told,
        is_as_wished: true,
    })
}

fn told(said: my_mail_dav::Told) -> Told {
    use my_mail_dav::Told as Dav;
    match said {
        Dav::Nobody => Told::Nobody,
        Dav::ByServer { not_reached } => Told::ByServer {
            not_reached: words::emails(&not_reached),
        },
        Dav::ByMail => Told::ByMail,
        Dav::Unknown => Told::Unknown,
    }
}

const fn invitations(said: my_mail_dav::Invitations) -> Invitations {
    use my_mail_dav::Invitations as Dav;
    match said {
        Dav::ByServer => Invitations::ByServer,
        Dav::ByMail => Invitations::ByMail,
        Dav::Unknown => Invitations::Unknown,
        Dav::Undecided => Invitations::Undecided,
    }
}

/// What a change is made with.
struct Writer<'a> {
    /// The user's addresses, the account's own first.
    me: &'a [Address],
    own: &'a TimeZone,
    at: Timestamp,
    /// my-mail tells the people, by mail: so they can be told more than a file has room for.
    is_by_mail: bool,
}

impl Writer<'_> {
    fn is_me(&self, address: &Address) -> bool {
        self.me.iter().any(|own| own.is_same(address))
    }

    fn is_own(&self, event: &Event) -> bool {
        event
            .organizer()
            .is_none_or(|organizer| self.is_me(&organizer.address))
    }
}

impl CalDav {
    pub(super) fn new(client: Dav, me: EmailAddress, own: TimeZone) -> Self {
        Self {
            client,
            me,
            own,
            session: Arc::default(),
        }
    }

    fn session<T>(&self, use_it: impl FnOnce(&mut Session) -> T) -> T {
        // What it holds is whole after every step, whoever stopped in the middle.
        use_it(&mut self.session.lock().unwrap_or_else(PoisonError::into_inner))
    }

    async fn homes(&self) -> Result<Homes, DavError> {
        if let Some(homes) = self.session(|session| session.homes.clone()) {
            return Ok(homes);
        }
        self.ask_homes().await
    }

    async fn ask_homes(&self) -> Result<Homes, DavError> {
        let homes = self.client.homes().await?;
        self.session(|session| session.homes = Some(homes.clone()));
        Ok(homes)
    }

    fn addresses(&self, homes: &Homes) -> Vec<Address> {
        let me = Address::mailbox(self.me.as_str());
        let others = homes.addresses().iter().filter(|other| !other.is_same(&me));
        std::iter::once(me.clone()).chain(others.cloned()).collect()
    }

    pub(super) async fn own_addresses(&self) -> Result<Vec<Address>, CalendarError> {
        Ok(self.addresses(&self.homes().await?))
    }

    async fn list(&self, known: &[Href]) -> Result<my_mail_dav::Collections, DavError> {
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

    /// The calendar at `href`; `is_new` when it has to say whether anything changed.
    async fn collection(&self, href: &Href, is_new: bool) -> Result<Collection, DavError> {
        let known = self.session(|session| {
            let listed = session.collections.get_mut(href)?;
            let is_fresh = listed.fresh.is_some_and(|until| Instant::now() < until);
            if is_new {
                listed.fresh = None;
            }
            (is_fresh || !is_new).then(|| listed.collection.clone())
        });
        if let Some(known) = known {
            return Ok(known);
        }
        let found = self.list(std::slice::from_ref(href)).await?;
        if found.gone.contains(href) {
            return Err(DavError::NotFound);
        }
        if is_new {
            self.session(|session| {
                if let Some(listed) = session.collections.get_mut(href) {
                    listed.fresh = None;
                }
            });
        }
        let one = found.list.into_iter().find(|one| one.href == *href);
        // The server said neither that it is there nor that it is not.
        one.ok_or(DavError::BadAnswer(BadAnswer::Incomplete))
    }

    pub(super) async fn abilities(&self) -> Result<CalendarAbilities, CalendarError> {
        let mut homes = self.homes().await?;
        if homes.abilities().invitations == my_mail_dav::Invitations::Unknown {
            // Once more: if it still doesn't say who invites people, the user is asked before anything is changed.
            homes = self.ask_homes().await?;
        }
        let can = homes.abilities();
        Ok(CalendarAbilities {
            invitations: invitations(can.invitations),
            telling_is_a_choice: false,
            free_busy: can.free_busy,
            colleagues_calendars: false,
            // The mail that calls it off carries it; a server has no place for it.
            cancel_message: can.invitations == my_mail_dav::Invitations::ByMail,
            propose_time: false,
            categories: true,
            private: true,
            shared_reminders: false,
            reminders: None,
            files: false,
            new_calendars: can.new_collections,
            show_as: vec![
                ShowAs::Free,
                ShowAs::Tentative,
                ShowAs::Busy,
                ShowAs::Away,
                ShowAs::Elsewhere,
            ],
        })
    }

    pub(super) async fn calendars(
        &self,
        known: &[RemoteId],
    ) -> Result<CalendarList, CalendarError> {
        let known: Vec<Href> = known
            .iter()
            .filter_map(|id| id.as_str().parse().ok())
            .collect();
        let found = self.list(&known).await?;
        // Some are for tasks only.
        let main = self.main(&found).await?;
        let homes = self.homes().await?;
        let events = found.list.iter().filter(|one| one.takes_events);
        let all: Vec<_> = events.map(|one| calendar(one, &main, &homes)).collect();
        let count = all.len();
        let calendars: Vec<_> = all.into_iter().flatten().collect();
        Ok(CalendarList {
            unreadable: found.doubtful + count - calendars.len(),
            calendars,
        })
    }

    /// The main calendar among those `found`: where the server puts invitations. Where it names none, the only one that can take
    /// events is it, as there would be no place for them without it.
    async fn main(&self, found: &my_mail_dav::Collections) -> Result<Main, DavError> {
        let homes = self.homes().await?;
        let named = match self.client.invitations_calendar(&homes).await {
            // It does not say. Anything else that goes wrong leaves it open, and is no reason to delete one.
            Err(
                DavError::NotFound
                | DavError::Forbidden(_)
                | DavError::Refused { .. }
                | DavError::Unsupported,
            ) => None,
            named => named?,
        };
        let mut own = found
            .list
            .iter()
            .filter(|one| one.takes_events && one.rights.add);
        let only = own.next().filter(|_| own.next().is_none());
        Ok(match (named, only) {
            (Some(named), _) => Main::Named(named),
            (None, Some(only)) => Main::Only(only.href.clone()),
            (None, None) => Main::Unknown,
        })
    }

    pub(super) async fn has_events(&self, calendar: &RemoteId) -> Result<bool, CalendarError> {
        let href: Href = calendar
            .as_str()
            .parse()
            .map_err(|_| Refusal::Invalid("no calendar of a server"))?;
        let at = self.collection(&href, true).await?;
        // Everything there is, by name alone.
        let all = self.client.changes(&at, None, &Known::new()).await?;
        Ok(!all.changed.is_empty() || all.doubtful > 0)
    }

    pub(super) async fn round(
        &self,
        calendar: &RemoteId,
        cursor: Option<&Cursor>,
    ) -> Result<CalendarRound, CalendarError> {
        let base = calendar.as_str();
        let href: Href = base
            .parse()
            .map_err(|_| Refusal::Invalid("no calendar of a server"))?;
        let known = cursor.and_then(Cursor::read);
        let begins = known.is_none();
        let mut place = match known {
            Some(Marked::Dav(place)) => place,
            None => Place {
                is_full: true,
                ..Place::default()
            },
        };
        let is_full = place.is_full;
        let mut news = Vec::new();
        let mut unnamed = 0;
        let me = self.addresses(&self.homes().await?);
        let at = self.collection(&href, place.pending.is_empty()).await?;
        if place.pending.is_empty() {
            let known: Known = place
                .known
                .iter()
                .filter_map(|(name, listed)| Some((long(base, name)?, listed.clone())))
                .collect();
            let mark: Option<Mark> = place.mark.as_deref().and_then(|mark| mark.parse().ok());
            let changes = self.client.changes(&at, mark.as_ref(), &known).await?;
            for gone in &changes.gone {
                forget(&mut place, base, gone);
                news.extend(remote_id(gone.as_str()).map(EventNews::Removed));
            }
            unnamed = changes.doubtful;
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
        let waiting: Vec<Waiting> = place
            .waiting
            .iter()
            .filter_map(|one| one.read(base))
            .collect();
        let mut round = CalendarRound {
            news,
            cursor: Cursor(String::new()),
            is_full,
            begins,
            unnamed,
            has_more: !place.pending.is_empty(),
            stuck: Vec::new(),
        };
        if !named.is_empty() || !waiting.is_empty() {
            let now = jiff::Timestamp::now();
            let fetched = self.client.fetch(&at, &named, &waiting, now).await?;
            let own = self.own.clone();
            let (fetched, read) = aside(move || {
                let items = fetched.items.iter();
                let read: Vec<_> = items.map(|item| read_file(item, &me, &own)).collect();
                (fetched, read)
            })
            .await?;
            take(&fetched, read, &mut place, base, &mut round);
        }
        place.is_full &= round.has_more;
        round.cursor = Cursor::write(&Marked::Dav(place))?;
        Ok(round)
    }

    fn news(&self, item: &Item<Calendar>, me: &[Address]) -> Option<Vec<EventNews>> {
        read_file(item, me, &self.own)
    }

    pub(super) async fn write(
        &self,
        call: &EventCall,
        from: Option<&Kept>,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let href: Href = call
            .calendar
            .as_str()
            .parse()
            .map_err(|_| Refusal::Invalid("no calendar of a server"))?;
        let homes = self.homes().await?;
        match self.write_with(call, from, attempt, &href, &homes).await {
            // It is asked once more, as the server may have been in trouble the first time.
            Err(CalendarError::Dav(DavError::InvitationsUnknown)) => {
                let homes = self.ask_homes().await?;
                self.write_with(call, from, attempt, &href, &homes).await
            }
            written => written,
        }
    }

    async fn write_with(
        &self,
        call: &EventCall,
        from: Option<&Kept>,
        attempt: Attempt,
        calendar: &Href,
        homes: &Homes,
    ) -> Result<EventOutcome, CalendarError> {
        let me = self.addresses(homes);
        let writer = Writer {
            me: &me,
            own: &self.own,
            at: call.at,
            is_by_mail: homes.abilities().invitations == my_mail_dav::Invitations::ByMail
                || call.telling == Telling::Chosen(TellingChoice::ByMail),
        };
        let at = self.collection(calendar, false).await?;
        let asked = telling(call.telling);
        if let EventWork::Create { key, draft } = &call.work {
            let file = writer.create(key, draft)?;
            let name = name_for::<Calendar>(&key.id());
            let made = self.client.create(homes, &at, &name, &file, asked).await?;
            return Ok(self.outcome(made, &me));
        }
        if let EventWork::Take { .. } = &call.work {
            // It takes several calls; the others need not carry them.
            return Box::pin(self.take(call, &writer, &at, homes)).await;
        }
        let seen = call.work.seen().ok_or(Refusal::Kept)?;
        let mut item = read_item(from.ok_or(Refusal::Kept)?)?;
        if seen.id.as_str().split('#').next() != Some(item.href.as_str()) {
            return Err(Refusal::Kept.into());
        }
        if let EventWork::Cut { wish, key, .. } = &call.work {
            let (before, mut after) = writer.split(&item, seen, wish, key)?;
            let name = name_for::<Calendar>(&key.id());
            if attempt == Attempt::Again {
                let later = writer.later_version(&after);
                let version = self.client.version_to_split(&at, &name, &after, &later);
                after = version.await?.clone();
            }
            let split = self
                .client
                .split(homes, &at, &item, &before, &after, &name, asked);
            return self.after_split(split.await, attempt, &me);
        }
        // What is only the user's own is no news for the people.
        let is_own_part =
            matches!(&call.work, EventWork::Change { wish, .. } if wish.is_own_part());
        let asked = if is_own_part {
            my_mail_dav::Telling::Nobody
        } else {
            asked
        };
        let is_end = matches!(call.work, EventWork::End { .. });
        let begins = |item: &Item<Calendar>| item.file.series.first()?.master()?.start();
        let first = begins(&item);
        let mut now = None;
        for _ in 0..LOOKS {
            let (made, file) = writer.make(&item, seen, call)?;
            let there = match made {
                Made::Changed => match self.client.change(homes, &at, &item, &file, asked).await? {
                    Outcome::ChangedElsewhere(there) => there,
                    outcome => {
                        let mut outcome = self.outcome(outcome, &me);
                        if let EventWork::Answer { reply, .. } = &call.work
                            && let EventOutcome::Done(saved) = &mut outcome
                            && matches!(saved.told, Told::ByServer { .. })
                            && writer.has_answered(&item, seen, reply.answer)
                        {
                            // Servers write of another answer. Whether they do of new words alone is said nowhere.
                            saved.told = Told::Unknown;
                        }
                        return Ok(outcome);
                    }
                },
                Made::Emptied => match self.client.delete(homes, &item, asked).await? {
                    Deleted::Done(said) => {
                        return Ok(removed(&item, told(said)));
                    }
                    Deleted::ChangedElsewhere(there) => there,
                },
                // It has nothing from this one on because the whole of it was moved.
                Made::Nothing if is_end && begins(&item) != first => break,
                Made::Nothing => {
                    // An earlier try of this call can have done it.
                    let is_done_before = now.is_some() || attempt == Attempt::Again;
                    let is_heard = is_done_before && call.telling.is_wanted() && !is_own_part;
                    return Ok(EventOutcome::Done(EventSaved {
                        news: self.news(&item, &me).unwrap_or_default(),
                        told: told_before(homes, &item, is_heard),
                        is_as_wished: true,
                    }));
                }
                // In what the user saw it was there.
                Made::NoSuch if now.is_some() => break,
                Made::NoSuch => return Ok(EventOutcome::Gone),
            };
            let goes_on = is_own_part
                || lines(&item.file, &me) == lines(&there.file, &me)
                || matches!(writer.make(&there, seen, call), Ok((Made::Nothing, _)));
            if !goes_on {
                now = Some(there);
                break;
            }
            item = (*there).clone();
            now = Some(there);
        }
        let news = now.and_then(|now| self.news(&now, &me));
        Ok(EventOutcome::ChangedElsewhere(news.unwrap_or_default()))
    }

    fn outcome(&self, outcome: Outcome<Calendar>, me: &[Address]) -> EventOutcome {
        match outcome {
            Outcome::Saved(saved) => EventOutcome::Done(EventSaved {
                news: self.news(&saved.item, me).unwrap_or_default(),
                told: told(saved.told),
                is_as_wished: saved.is_as_wished,
            }),
            Outcome::ChangedElsewhere(now) => {
                EventOutcome::ChangedElsewhere(self.news(&now, me).unwrap_or_default())
            }
            Outcome::Gone => EventOutcome::Gone,
        }
    }
}

/// Everything a file says. `None` when its address cannot be an id.
fn read_file(item: &Item<Calendar>, me: &[Address], own: &TimeZone) -> Option<Vec<EventNews>> {
    let id = remote_id(item.href.as_str())?;
    let mut news = vec![EventNews::Replaced(id.clone())];
    // Without one it is a task: kept at the server, and not shown.
    let Some(series) = item.file.series.first() else {
        return Some(news);
    };
    let reader = Reader {
        id: &id,
        series,
        version: item.version(),
        is_whole: item.is_whole(),
        me,
        own,
    };
    let kept = keep(item);
    // The one that has the file for all: a copy with each could be hundreds of megabytes.
    let mut with = series.master().is_some().then(|| id.clone());
    let mut is_kept = with.is_none();
    let mut has_all = true;
    for event in series.events() {
        let is_master = series
            .master()
            .is_some_and(|master| std::ptr::eq(master, event));
        is_kept |= is_master;
        match reader.event(event) {
            Some(record) => {
                let has_it = is_master || with.is_none();
                let kept_with = with.clone().filter(|_| !has_it);
                with.get_or_insert_with(|| record.id.clone());
                news.push(EventNews::Event(Box::new(StoredEvent {
                    event: record,
                    kept: kept.clone().filter(|_| has_it),
                    kept_with,
                })));
            }
            None => has_all &= !is_master,
        }
    }
    // An event without a time that can be read.
    Some(if has_all && is_kept && news.len() > 1 {
        news
    } else {
        vec![EventNews::Unreadable(id)]
    })
}

fn forget(place: &mut Place, calendar: &str, gone: &Href) {
    if place.known.remove(short(calendar, gone)).is_none() {
        // The server writes it in another way than before.
        let is_it = |name: &str| long(calendar, name).as_ref() == Some(gone);
        place.known.retain(|name, _| !is_it(name));
    }
}

/// Takes in what a portion of files came to. `read` is what the items say.
fn take(
    fetched: &Fetched<Calendar>,
    read: Vec<Option<Vec<EventNews>>>,
    place: &mut Place,
    base: &str,
    round: &mut CalendarRound,
) {
    for gone in &fetched.gone {
        forget(place, base, gone);
        let id = remote_id(gone.as_str());
        round.news.extend(id.map(EventNews::Removed));
    }
    let mut note = |entry: &Entry| {
        let name = short(base, &entry.href).to_owned();
        place.known.insert(name, entry.listed.clone());
        remote_id(entry.href.as_str())
    };
    for (item, news) in fetched.items.iter().zip(read) {
        note(&Entry {
            href: item.href.clone(),
            listed: item.listed().map(str::to_owned),
        });
        match news {
            Some(all) => round.news.extend(all),
            None => round.unnamed += 1,
        }
    }
    for one in &fetched.unreadable {
        match note(&one.entry) {
            Some(id) => round.news.push(EventNews::Unreadable(id)),
            None => round.unnamed += 1,
        }
    }
    for one in &fetched.unknown {
        let Some(id) = note(&one.entry) else {
            round.unnamed += 1;
            continue;
        };
        if one.is_stuck() {
            round.stuck.push(id.clone());
        }
        if round.is_full {
            // It is there, whatever is stored of it.
            round.news.push(EventNews::Unreadable(id));
        }
    }
    let waiting = fetched.unknown.iter();
    place.waiting = waiting.map(|one| WaitingFile::of(base, one)).collect();
}

/// What a wish made of a file.
enum Made {
    /// It is another one.
    Changed,
    /// It is as it was.
    Nothing,
    /// It has no such occurrence.
    NoSuch,
    /// Nothing is left in it.
    Emptied,
}

/// Who heard of something that was done before anybody could say so.
fn told_before(homes: &Homes, item: &Item<Calendar>, is_heard: bool) -> Told {
    let mut events = item.file.series.iter().flat_map(Series::events);
    if !is_heard || !events.any(Event::has_people) {
        return Told::Nobody;
    }
    match invitations(homes.abilities().invitations) {
        Invitations::ByServer => Told::ByServer {
            not_reached: Vec::new(),
        },
        Invitations::ByMail => Told::ByMail,
        Invitations::Unknown | Invitations::Undecided => Told::Unknown,
    }
}

/// What a file says, without what others answered and when it was written: when that is all that changed, whoever changes
/// or deletes the event still means the same.
fn lines(file: &Calendar, me: &[Address]) -> Vec<String> {
    /// `path` tells the lines of a reminder from those of its event, and one event from another.
    fn add(component: &Component, path: &str, me: &[Address], lines: &mut Vec<String>) {
        for property in component.properties() {
            let name = property.name().to_ascii_uppercase();
            let is_mine = |value: &str| {
                let address = Address::parse(value);
                address.is_some_and(|address| me.iter().any(|own| own.is_same(&address)))
            };
            let said = match name.as_str() {
                "DTSTAMP" | "LAST-MODIFIED" | "CREATED" | "SEQUENCE" => continue,
                "ORGANIZER" => String::new(),
                "ATTENDEE" if !is_mine(property.value()) => {
                    let of = |name| property.parameter(name).unwrap_or_default();
                    format!("{};{};{}", of("ROLE"), of("CUTYPE"), of("CN"))
                }
                _ => {
                    let said = property.parameters().iter();
                    let mut said: Vec<String> = said
                        .map(|one| {
                            let values: Vec<String> = one.values().collect();
                            format!("{}={values:?}", one.name().to_ascii_uppercase())
                        })
                        .collect();
                    said.sort_unstable();
                    said.concat()
                }
            };
            lines.push(format!("{path}{name};{said}:{}", property.value()));
        }
        for (at, inside) in component.components().iter().enumerate() {
            add(inside, &format!("{path}{at}/"), me, lines);
        }
    }
    let mut all = Vec::new();
    for event in file.series.iter().flat_map(Series::events) {
        let which = event.component().property("RECURRENCE-ID");
        let which = which.map(Property::value).unwrap_or_default();
        add(event.component(), &format!("{which}/"), me, &mut all);
    }
    all.sort_unstable();
    all
}

impl Writer<'_> {
    /// What a call makes of a file.
    fn make(
        &self,
        item: &Item<Calendar>,
        seen: &EventSeen,
        call: &EventCall,
    ) -> Result<(Made, Calendar), Refusal> {
        // What was not understood can be deleted, not changed.
        let is_deletion =
            matches!(call.work, EventWork::Delete { .. }) && seen.occurrence.is_none();
        if !item.is_whole() && !is_deletion {
            return Err(Refusal::NotReadWhole);
        }
        let mut file = item.file.clone();
        let series = file.series.first_mut().ok_or(Refusal::Kept)?;
        let made = match &call.work {
            EventWork::Create { .. } | EventWork::Cut { .. } | EventWork::Take { .. } => {
                return Err(Refusal::Kept);
            }
            EventWork::End { seen } => self.end(series, seen)?,
            EventWork::Change { wish, .. } => self.change(series, seen, wish)?,
            EventWork::Answer { reply, .. } => self.answer(series, seen, reply, call.telling)?,
            EventWork::Delete { note, .. } => self.delete(series, seen, note)?,
        };
        Ok((made, file))
    }

    fn moment(&self) -> jiff::Timestamp {
        times::from_model(self.at).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
    }

    /// Writes down that it was changed.
    fn stamp(&self, event: &mut Event, is_news: bool) {
        if self.is_own(event) {
            event.touch(self.moment(), is_news);
        } else {
            event.set_modified(self.moment());
        }
    }

    fn create(&self, key: &NewItemKey, draft: &EventDraft) -> Result<Calendar, Refusal> {
        let (start, end) = times::calendar_times(&draft.time)?;
        let now = times::from_model(key.at()).ok_or(Refusal::Invalid("no key of a new event"))?;
        let mut event = Event::new(&key.id(), &start, &end, now);
        self.say(&mut event, &draft.says)?;
        if let Some(Some(rule)) = &draft.says.repeats {
            check_rule(Some(rule), &draft.time)?;
            event.set_rule(Some(&rules::to_ical(rule, &start, self.own)?));
        }
        Ok(Series::new(event).to_calendar())
    }

    fn change(
        &self,
        series: &mut Series,
        seen: &EventSeen,
        wish: &EventWish,
    ) -> Result<Made, Refusal> {
        let is_own = series.any().is_some_and(|event| self.is_own(event));
        if !is_own && !wish.is_own_part() {
            return Err(Refusal::NotYours);
        }
        let before = series.clone();
        if let Some(key) = seen.occurrence {
            let id = times::instance(key).ok_or(Refusal::Kept)?;
            let Some(event) = series.change(id, self.own) else {
                return Ok(Made::NoSuch);
            };
            if let Some(time) = &wish.time {
                let (start, end) = times::calendar_times(time)?;
                event.set_time(&start, &end);
            }
            self.say(event, wish)?;
        } else {
            self.change_times(series, wish)?;
            self.say_to_all(series, wish, false)?;
        }
        if *series == before {
            return Ok(Made::Nothing);
        }
        let which = seen.occurrence.and_then(times::instance);
        let old = before.about(which, self.own);
        let has_new_time = |event: &Event| {
            let old = old.as_ref();
            old.is_none_or(|old| Differences::of(old, event).time)
        };
        let event = match which {
            Some(id) => series.change(id, self.own),
            None => series.master_mut(),
        };
        let event = event.ok_or(Refusal::Kept)?;
        let is_another_time = has_new_time(event);
        // Whoever is uninvited could not be invited again with the version they were taken out of.
        let is_somebody_out = old.as_ref().is_some_and(|old| {
            let there = event.attendees();
            let mut were = old.attendees().into_iter();
            were.any(|was| !there.iter().any(|one| one.address.is_same(&was.address)))
        });
        let is_news = is_another_time
            || is_somebody_out
            || wish.time.is_some()
            || wish.place.is_some()
            || wish.repeats.is_some();
        self.stamp(event, is_news);
        if is_another_time && is_own {
            // What they answered was about the other time. With the whole, its single ones moved too.
            if which.is_some() {
                event.ask_again();
            } else {
                series.events_mut().for_each(Event::ask_again);
            }
        }
        Ok(Made::Changed)
    }

    /// When the whole takes place, and how it repeats.
    fn change_times(&self, series: &mut Series, wish: &EventWish) -> Result<(), Refusal> {
        if let Some(time) = &wish.time {
            let (start, end) = times::calendar_times(time)?;
            series.move_to(&start, &end, self.own);
        }
        match &wish.repeats {
            None => {}
            Some(None) => {
                if series.repeats() && !series.stop_repeating() {
                    return Err(Refusal::Kept);
                }
            }
            Some(Some(rule)) => {
                let master = series.master_mut().ok_or(Refusal::Kept)?;
                let start = master.start().ok_or(Refusal::Kept)?;
                let day = times::day(start.date()).ok_or(Refusal::Kept)?;
                rule.check(day)?;
                master.set_rule(Some(&rules::to_ical(rule, &start, self.own)?));
            }
        }
        Ok(())
    }

    /// Everything but the times, of one event. For a whole series there is [`say_to_all`](Self::say_to_all).
    fn say(&self, event: &mut Event, wish: &EventWish) -> Result<(), Refusal> {
        if let Some(title) = &wish.title {
            event.set_summary(title.trim());
        }
        match &wish.description {
            None => {}
            Some(Description::Plain(text)) => event.set_description(text),
            Some(Description::Html(_)) => {
                return Err(Refusal::Unsupported(EventField::Description));
            }
        }
        if let Some(place) = &wish.place {
            event.set_location(place.trim());
        }
        if let Some(people) = &wish.people {
            self.invite(event, people);
        }
        if let Some(show_as) = wish.show_as {
            event.set_show_as(words::to_show_as(show_as));
        }
        if let Some(privacy) = wish.privacy {
            event.set_class(words::to_class(privacy));
        }
        if let Some(categories) = &wish.categories {
            let names: Vec<&str> = categories.iter().map(CategoryName::as_str).collect();
            event.set_categories(&names);
        }
        if let Some(minutes) = wish.reminder {
            let there: Vec<Reminder> = event.alarms().iter().filter_map(reminder).collect();
            let wanted = words::with_reminder(&there, minutes);
            let shown = wanted.iter().filter(|one| !one.by_mail);
            let triggers: Vec<Trigger> = shown.filter_map(|one| trigger(one.at)).collect();
            event.set_reminders(&triggers);
        }
        match wish.online {
            // A server has no service of its own to hold it with.
            Some(true) if event.meeting_links().is_empty() => {
                return Err(Refusal::Unsupported(EventField::Online));
            }
            Some(false) => event.set_conference(None, ""),
            _ => {}
        }
        Ok(())
    }

    /// Everybody who is invited from now on. Whoever has no mail address stays: nobody could name them.
    fn invite(&self, event: &mut Event, people: &[Invitee]) {
        let there = event.attendees();
        let organizer = event.organizer();
        let is_organizer = |address: &Address| {
            organizer
                .as_ref()
                .is_some_and(|organizer| organizer.address.is_same(address))
        };
        let mut invited: Vec<_> = there
            .iter()
            .filter(|person| person.address.email().is_none() || is_organizer(&person.address))
            .cloned()
            .collect();
        for who in people {
            let mut person = words::attendee(who);
            if let Some(known) = there
                .iter()
                .find(|known| known.address.is_same(&person.address))
            {
                person = known.clone();
                words::set_kind(&mut person, who.kind);
            }
            if !invited
                .iter()
                .any(|known| known.address.is_same(&person.address))
            {
                invited.push(person);
            }
        }
        self.seat(event, &invited);
    }

    /// Writes down who is in a meeting. Without guests there is nobody who holds it either.
    fn seat(&self, event: &mut Event, people: &[Attendee]) {
        let organizer = event.organizer();
        let has_guests = people.iter().any(|person| {
            let organizer = organizer.as_ref();
            organizer.is_none_or(|organizer| !organizer.address.is_same(&person.address))
        });
        if !has_guests {
            event.set_attendees(&[]);
            event.set_organizer(None);
            return;
        }
        if organizer.is_none()
            && let Some(me) = self.me.first()
        {
            event.set_organizer(Some(&Organizer::new(me.clone(), "")));
        }
        event.set_attendees(people);
    }

    fn answer(
        &self,
        series: &mut Series,
        seen: &EventSeen,
        reply: &Reply,
        telling: Telling,
    ) -> Result<Made, Refusal> {
        if series.any().is_none_or(|event| self.is_own(event)) {
            return Err(Refusal::NotInvited);
        }
        if reply.proposes.is_some() {
            return Err(Refusal::Unsupported(EventField::Proposal));
        }
        if !reply.note.trim().is_empty() && !telling.is_wanted() {
            return Err(Refusal::WouldTell);
        }
        let before = series.clone();
        let is_found = match seen.occurrence {
            Some(key) => {
                let id = times::instance(key).ok_or(Refusal::Kept)?;
                match series.change(id, self.own) {
                    Some(event) => self.give(event, reply),
                    None => return Ok(Made::NoSuch),
                }
            }
            None => {
                series
                    .events_mut()
                    .filter_map(|event| self.give(event, reply).then_some(()))
                    .count()
                    > 0
            }
        };
        if !is_found {
            return Err(Refusal::NotInvited);
        }
        if *series == before {
            return Ok(Made::Nothing);
        }
        Ok(Made::Changed)
    }

    /// Whether the user has said this already of what is meant.
    fn has_answered(&self, item: &Item<Calendar>, seen: &EventSeen, answer: Answer) -> bool {
        let answer = words::to_answer(answer);
        let Some(series) = item.file.series.first() else {
            return false;
        };
        let has_said = |event: &Event| {
            let mut people = event.attendees().into_iter();
            people.any(|person| self.is_me(&person.address) && person.answer == answer)
        };
        match seen.occurrence.and_then(times::instance) {
            Some(id) => {
                let mut series = series.clone();
                series
                    .change(id, self.own)
                    .is_some_and(|event| has_said(event))
            }
            None => series.events().all(has_said),
        }
    }

    /// Writes the answer into one event; `false` when the user is not invited to it by name.
    fn give(&self, event: &mut Event, reply: &Reply) -> bool {
        let answer = words::to_answer(reply.answer);
        let mut people = event.attendees();
        let Some(me) = people.iter_mut().find(|person| self.is_me(&person.address)) else {
            return false;
        };
        if me.answer == answer && me.comment == reply.note.trim() {
            return true;
        }
        me.answer = answer;
        me.asks = false;
        reply.note.trim().clone_into(&mut me.comment);
        event.set_attendees(&people);
        event.set_modified(self.moment());
        true
    }

    fn delete(&self, series: &mut Series, seen: &EventSeen, note: &str) -> Result<Made, Refusal> {
        let has_people = series.events().any(Event::has_people);
        if has_people && !note.trim().is_empty() && !self.is_by_mail {
            return Err(Refusal::Unsupported(EventField::Note));
        }
        let Some(key) = seen.occurrence else {
            return Ok(Made::Emptied);
        };
        let id = times::instance(key).ok_or(Refusal::Kept)?;
        if series.master().is_some() && series.instance(id, self.own).is_none() {
            let except = series.master().map(|master| master.repeats().except);
            let mut except = except.iter().flatten();
            let is_off = except.any(|time| series.id_of(time, self.own) == Some(id));
            // Without it the series is another one than the user saw: that it is gone would be a guess.
            return Ok(if is_off { Made::Nothing } else { Made::NoSuch });
        }
        if !series.leave_out(id, self.own) {
            return Err(Refusal::Unsupported(EventField::Repeats));
        }
        if series.any().is_none() || series.bounds(self.own).is_none() {
            return Ok(Made::Emptied);
        }
        if let Some(master) = series.master_mut() {
            self.stamp(master, true);
        }
        Ok(Made::Changed)
    }
}

fn trigger(at: ReminderAt) -> Option<Trigger> {
    use my_mail_ical::Length;
    Some(match at {
        ReminderAt::BeforeStart(minutes) => Trigger::Start(Length::minutes(minutes.checked_neg()?)),
        ReminderAt::BeforeEnd(minutes) => Trigger::End(Length::minutes(minutes.checked_neg()?)),
        ReminderAt::At(at) => Trigger::At(times::from_model(at)?),
    })
}

fn reminder(alarm: &my_mail_ical::Alarm) -> Option<Reminder> {
    if alarm.action == AlarmAction::Other {
        return None;
    }
    // To the minute, as it is shown.
    let before =
        |length: my_mail_ical::Length| i32::try_from(-(length.exact().as_secs() / 60)).ok();
    Some(Reminder {
        at: match alarm.trigger {
            Trigger::Start(length) => ReminderAt::BeforeStart(before(length)?),
            Trigger::End(length) => ReminderAt::BeforeEnd(before(length)?),
            Trigger::At(at) => ReminderAt::At(times::to_model(at)),
        },
        by_mail: alarm.action == AlarmAction::Mail,
    })
}

/// The main calendar of the account, and how that is known.
enum Main {
    /// The server says that it puts invitations there.
    Named(Href),
    /// The only one events can be added to.
    Only(Href),
    Unknown,
}

impl Main {
    fn is(&self, one: &Href) -> bool {
        matches!(self, Self::Named(main) | Self::Only(main) if main == one)
    }

    fn is_named(&self, one: &Href) -> bool {
        matches!(self, Self::Named(main) if main == one)
    }
}

/// Whether it is the user's own. The rights don't say it: whoever shares a calendar can let others do everything in it, and a server gives
/// the user every right to its copy of one they subscribed to.
fn is_own(said: &Collection, homes: &Homes, main: &Main) -> bool {
    // Where the user's own invitations land is theirs, whoever is said to own it: a server can know one person under two addresses.
    if main.is_named(&said.href) {
        return true;
    }
    let is_mine = said.owner.as_ref().and_then(|owner| homes.is_me(owner));
    // Where nobody says whose it is, whoever may only read or write in it has it from somebody else.
    !said.is_subscribed
        && !said.is_shared
        && is_mine.unwrap_or(main.is(&said.href) || said.rights.rename)
}

fn calendar(said: &Collection, main: &Main, homes: &Homes) -> Option<CalendarRecord> {
    let digits = said
        .colour
        .as_deref()
        .and_then(|colour| colour.strip_prefix('#'));
    let colour = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
    let can = |right: bool| right && !said.is_subscribed;
    let is_main = main.is(&said.href);
    Some(CalendarRecord {
        calendar: RemoteCalendar {
            id: remote_id(said.href.as_str())?,
            version: None,
            name: said.name.clone(),
            colour: colour.map(|colour| {
                let [_, red, green, blue] = colour.to_be_bytes();
                Rgb([red, green, blue])
            }),
            is_main,
            is_own: is_own(said, homes, main),
            rights: CalendarRights {
                see_details: said.rights.read,
                see_private: said.rights.read,
                add: can(said.rights.add),
                change: can(said.rights.change),
                delete: can(said.rights.delete),
                rename: said.rights.rename,
                remove: said.rights.delete && !is_main,
            },
        },
        keeps_colour: said.rights.rename,
        usual_reminders: Vec::new(),
        makes_links: None,
    })
}

/// A file while its events are read.
pub(super) struct Reader<'a> {
    pub(super) id: &'a RemoteId,
    pub(super) series: &'a Series,
    /// The version the server gave it, if it is one of a server's.
    pub(super) version: Option<&'a str>,
    /// Everything in it was understood.
    pub(super) is_whole: bool,
    pub(super) me: &'a [Address],
    pub(super) own: &'a TimeZone,
}

impl Reader<'_> {
    fn is_me(&self, address: &Address) -> bool {
        self.me.iter().any(|own| own.is_same(address))
    }

    /// Its id and what it is.
    fn kind(&self, event: &Event, start: &CalendarTime) -> Option<(RemoteId, EventKind)> {
        let Some(occurrence) = event.occurrence() else {
            let repeats = rules::of_event(event, start, self.own);
            let kind = repeats.map_or(EventKind::Single, EventKind::Series);
            return Some((self.id.clone(), kind));
        };
        let key = self.series.id_of(&occurrence.original, self.own)?;
        let id = remote_id(&format!("{}#{key}", self.id.as_str()))?;
        let kind = EventKind::Occurrence {
            series: self.id.clone(),
            key: times::key(key)?,
            differs: true,
        };
        Some((id, kind))
    }

    /// What one of its events says. `None` without a time that can be read.
    pub(super) fn event(&self, event: &Event) -> Option<EventRecord> {
        let (start, end) = (event.start()?, event.end()?);
        let zones = self.series.zones();
        let (time, zone_is_guessed) = times::event_time(&start, &end, Some(zones), self.own)?;
        let (id, kind) = self.kind(event, &start)?;
        let organizer = event.organizer();
        let is_own = organizer
            .as_ref()
            .is_none_or(|organizer| self.is_me(&organizer.address));
        let people = event.attendees();
        let me = people.iter().find(|person| self.is_me(&person.address));
        let me = me.filter(|_| !is_own);
        let named: Vec<_> = people
            .iter()
            .filter(|person| person.address.email().is_some())
            .map(words::invited)
            .collect();
        let moments = match &time {
            // Whoever shows it says which clock is at hand: it goes along when the computer is somewhere else.
            EventTime::Timed { start, end } if [&start.1, &end.1].contains(&&Clock::Floating) => {
                None
            }
            EventTime::Timed { .. } => zones
                .moment(&start, self.own)
                .zip(zones.moment(&end, self.own))
                .map(|(start, end)| (times::to_model(start), times::to_model(end))),
            EventTime::AllDay { .. } => None,
        };
        let link = event
            .meeting_links()
            .into_iter()
            .find(|link| link.url.scheme() == "https");
        Some(EventRecord {
            id,
            version: self.version.and_then(|version| version.parse().ok()),
            uid: event.uid(),
            kind,
            title: Subject::new(&event.summary()),
            description: Some(event.html().map_or_else(
                || Description::Plain(event.description()),
                Description::Html,
            )),
            place: PlaceName::new(&event.location()),
            time,
            moments,
            zone_is_guessed,
            organizer: organizer
                .as_ref()
                .map(|who| words::mailbox(&who.name, &words::shown(&who.address))),
            is_own,
            unread_people: people.len() - named.len(),
            people: named,
            answer: me.map(|me| words::answer(me.answer)),
            wants_answer: me.is_some_and(|me| me.asks),
            takes_proposals: false,
            show_as: words::show_as(event.show_as()),
            privacy: words::privacy(event.class()),
            categories: event
                .categories()
                .iter()
                .filter_map(|name| CategoryName::new(name))
                .collect(),
            reminders: Reminders::Own(event.alarms().iter().filter_map(reminder).collect()),
            online: link.map_or(Online::No, |link| Online::Link {
                url: link.url.to_string(),
                service: link.service,
            }),
            has_files: event.attachments().next().is_some(),
            is_cancelled: event.status() == Status::Cancelled,
            is_tentative: event.status() == Status::Tentative,
            changeable: match (self.is_whole, is_own) {
                (false, _) => Changeable::Nothing,
                (true, true) => Changeable::All,
                (true, false) => Changeable::OwnPart,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: &str = "https://dav.example.org/calendars/ann/work/";

    #[test]
    fn addresses_in_a_cursor_are_short_and_come_back() {
        for (address, name) in [
            (
                "https://dav.example.org/calendars/ann/work/one.ics",
                "one.ics",
            ),
            (
                "https://dav.example.org/calendars/ann/work/a%20b.ics",
                "a%20b.ics",
            ),
            // It would look like an address of its own.
            (
                "https://dav.example.org/calendars/ann/work/a:b.ics",
                "https://dav.example.org/calendars/ann/work/a:b.ics",
            ),
            (
                "https://dav.example.org/elsewhere/one.ics",
                "https://dav.example.org/elsewhere/one.ics",
            ),
        ] {
            let href: Href = address.parse().unwrap();
            assert_eq!(short(WORK, &href), name);
            assert_eq!(long(WORK, name), Some(href));
        }
        assert_eq!(long("nowhere", "one.ics"), None);
    }

    #[test]
    fn what_is_gone_is_forgotten_however_it_is_written() {
        let mut place = Place::default();
        for name in ["one%2eics", "two.ics", "three.ics"] {
            place.known.insert(name.to_owned(), None);
        }
        for name in ["one.ics", "two.ics", "four.ics"] {
            forget(&mut place, WORK, &long(WORK, name).unwrap());
        }
        assert_eq!(place.known.keys().collect::<Vec<_>>(), ["three.ics"]);
    }

    #[test]
    fn a_file_that_did_not_come_is_waited_for_as_before() {
        for problem in [None, Some(Problem::NotAllowed), Some(Problem::ServerFails)] {
            let waiting = Waiting {
                entry: Entry {
                    href: long(WORK, "one.ics").unwrap(),
                    listed: Some("v1".to_owned()),
                },
                problem,
                tries: 3,
                since: jiff::Timestamp::from_second(1_800_000_000).unwrap(),
                next: jiff::Timestamp::from_second(1_800_000_900).unwrap(),
            };
            assert_eq!(WaitingFile::of(WORK, &waiting).read(WORK), Some(waiting));
        }
    }
}
