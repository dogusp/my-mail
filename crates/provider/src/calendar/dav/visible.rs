//! Whether what a server made of a change looks to the user as they wished it.
//!
//! A server may write a file in its own way: it leaves out a line it has no use for, or adds a word to a guest's. Whether every line
//! that was sent is there ([`EventSaved::is_as_wished`](my_mail_model::EventSaved::is_as_wished)) is what later changes go by. The user is
//! only told of what they can see: the title, the time and how it repeats, the place, the words about it, the people and what they are to
//! it, the reminders, how it shows them, who may see it, the categories, the link and the files.

use std::collections::{BTreeMap, BTreeSet};

use jiff::tz::TimeZone;
use my_mail_dav::Item;
use my_mail_ical::{Calendar, Event, Message, Method, Series};
use my_mail_model::{
    AttendeeKind, CameByMail, EventCall, EventDraft, EventKind, EventNews, EventRecord, EventSeen,
    EventWish, EventWork, Kept, NewItemKey, OccurrenceKey, Reminder, Reminders, RemoteId, Repeats,
    Reply,
};
use my_mail_sanitize::{Policy, sanitize};

use super::{Reader, Writer, read_item, remote_id};
use crate::calendar::{moving, times};

/// Whether `news`, what is there after `call`, shows all that was wished. `kept` is what the call was made with. `false` also where nobody
/// can say it: for a server whose events are no files, and for wishes about files.
///
/// A large series takes a moment. It need only be asked when the server says that something is otherwise.
#[must_use]
pub fn looks_as_wished(call: &EventCall, kept: Option<&Kept>, news: &[EventNews]) -> bool {
    looks(call, kept, news, &TimeZone::system()).unwrap_or(false)
}

/// The same for an event that was moved: whether `there`, what the other calendar has of it now, looks as it did.
#[must_use]
pub fn moved_looks_the_same(kept: &Kept, there: &[EventNews]) -> bool {
    let from = moving::moved(kept);
    let before = held(from.as_ref().unwrap_or(kept));
    let is_same = before.and_then(|before| {
        let there = files(there).into_iter().next()?;
        is_seen_same(&before, there.file.series.first()?, &TimeZone::system())
    });
    is_same.unwrap_or(false)
}

fn looks(
    call: &EventCall,
    kept: Option<&Kept>,
    news: &[EventNews],
    own: &TimeZone,
) -> Option<bool> {
    // Whoever holds the meeting is left out of what is compared, so nobody has to know here which addresses the user has.
    let writer = Writer {
        me: &[],
        own,
        at: call.at,
        is_by_mail: false,
    };
    let files = files(news);
    let is_of = |seen: &EventSeen, file: &Item<Calendar>| {
        seen.id.as_str().split('#').next() == Some(file.href.as_str())
    };
    let the_same = |seen: &EventSeen| {
        let file = files.iter().find(|file| is_of(seen, file))?;
        file.file.series.first()
    };
    match &call.work {
        EventWork::Create { key, draft } => {
            let wanted = writer.wished_new(key, draft)?;
            is_seen_same(&wanted, files.first()?.file.series.first()?, own)
        }
        EventWork::Change { seen, wish, .. } => {
            let wanted = writer.wished(held(kept?)?, seen.occurrence, wish)?;
            is_seen_same(&wanted, the_same(seen)?, own)
        }
        EventWork::Answer { seen, reply } => {
            let is_asked =
                |key: Option<OccurrenceKey>| seen.occurrence.is_none() || key == seen.occurrence;
            let is_same = is_seen_same(&held(kept?)?, the_same(seen)?, own)?;
            Some(is_same && has_answered(news, is_asked, reply))
        }
        EventWork::Delete { seen, .. } => {
            let mut wanted = held(kept?)?;
            let is_out = wanted.leave_out(times::instance(seen.occurrence?)?, own);
            is_seen_same(&wanted, the_same(seen)?, own).map(|is_same| is_out && is_same)
        }
        EventWork::End { seen } => {
            let mut wanted = held(kept?)?;
            let first = times::instance(seen.occurrence?)?;
            wanted.try_end_before(first, own).ok()?;
            is_seen_same(&wanted, the_same(seen)?, own)
        }
        EventWork::Cut { seen, wish, key } => {
            if wish.files.is_some() {
                return None;
            }
            let first = times::instance(seen.occurrence?)?;
            let (before, mut after) = held(kept?)?
                .try_split_at(first, &key.id(), writer.moment(), own)
                .ok()?;
            writer.change_times(&mut after, wish).ok()?;
            writer.say_to_all(&mut after, wish, true).ok()?;
            let new = files.iter().find(|file| !is_of(seen, file))?;
            let is_same = is_seen_same(&after, new.file.series.first()?, own)?;
            Some(is_same && is_seen_same(&before, the_same(seen)?, own)?)
        }
        EventWork::Take { came, answer, .. } => {
            let there = files.first()?.file.series.first()?;
            has_taken(came, answer.as_ref(), there, news, own)
        }
    }
}

impl Writer<'_> {
    fn wished_new(&self, key: &NewItemKey, draft: &EventDraft) -> Option<Series> {
        if draft.says.files.is_some() {
            return None;
        }
        let file = self.create(key, draft).ok()?;
        file.series.into_iter().next()
    }

    /// What was sent, as far as it can be seen.
    fn wished(
        &self,
        mut series: Series,
        occurrence: Option<OccurrenceKey>,
        wish: &EventWish,
    ) -> Option<Series> {
        if wish.files.is_some() {
            return None;
        }
        if let Some(key) = occurrence {
            let event = series.change(times::instance(key)?, self.own)?;
            if let Some(time) = &wish.time {
                let (start, end) = times::calendar_times(time).ok()?;
                event.set_time(&start, &end);
            }
            self.say(event, wish).ok()?;
        } else {
            self.change_times(&mut series, wish).ok()?;
            self.say_to_all(&mut series, wish, true).ok()?;
        }
        Some(series)
    }
}

/// The files of these news that were read whole.
fn files(news: &[EventNews]) -> Vec<Item<Calendar>> {
    let kept = news.iter().filter_map(|news| match news {
        EventNews::Event(stored) => stored.kept.as_ref(),
        _ => None,
    });
    kept.filter_map(|kept| read_item(kept).ok())
        .filter(Item::is_whole)
        .collect()
}

fn held(kept: &Kept) -> Option<Series> {
    let item = read_item(kept).ok().filter(Item::is_whole)?;
    item.file.series.into_iter().next()
}

/// One event as the user sees it.
struct Shown {
    record: EventRecord,
    /// The words about it, and what else says the same: a text can be there twice, with its look and without.
    words: Vec<String>,
    files: usize,
}

impl Shown {
    fn of(series: &Series, event: &Event, own: &TimeZone) -> Option<Self> {
        let id: RemoteId = remote_id("event")?;
        let reader = Reader {
            id: &id,
            series,
            version: None,
            is_whole: true,
            me: &[],
            own,
        };
        Some(Self {
            record: reader.event(event)?,
            words: words(event),
            files: event.attachments().count(),
        })
    }

    fn repeats(&self) -> Option<&Repeats> {
        match &self.record.kind {
            EventKind::Series(repeats) => Some(repeats),
            _ => None,
        }
    }

    /// Everybody but whoever holds it: servers write them among the guests or not.
    fn people(&self, holders: &[String]) -> BTreeMap<String, AttendeeKind> {
        let people = self.record.people.iter();
        people
            .map(|one| (one.who.address.key(), one.kind))
            .filter(|(address, _)| !holders.contains(address))
            .collect()
    }

    /// What an invitation says: the rest is the user's own.
    fn is_the_same_meeting(&self, there: &Self) -> bool {
        let (one, other) = (&self.record, &there.record);
        // For what takes place once only the moment counts, whatever the clock is called.
        let is_same_moment =
            self.repeats().is_none() && one.moments.is_some() && one.moments == other.moments;
        one.title == other.title
            && (one.time == other.time || is_same_moment)
            && self.repeats() == there.repeats()
            && one.place == other.place
            && there
                .words
                .first()
                .is_none_or(|words| self.words.contains(words))
            && one.online == other.online
            && self.files == there.files
            && (one.is_cancelled, one.is_tentative) == (other.is_cancelled, other.is_tentative)
    }

    fn looks_like(&self, there: &Self) -> bool {
        let (one, other) = (&self.record, &there.record);
        let holders = holders(one, other);
        let categories =
            |record: &EventRecord| record.categories.iter().cloned().collect::<BTreeSet<_>>();
        self.is_the_same_meeting(there)
            && one.unread_people == other.unread_people
            && self.people(&holders) == there.people(&holders)
            && one.show_as == other.show_as
            && one.privacy == other.privacy
            && categories(one) == categories(other)
            && are_same_reminders(&one.reminders, &other.reminders)
    }
}

fn holders(one: &EventRecord, other: &EventRecord) -> Vec<String> {
    let holders = [&one.organizer, &other.organizer].into_iter().flatten();
    holders.map(|who| who.address.key()).collect()
}

/// The words without how they are set out. The first are those that are shown.
fn words(event: &Event) -> Vec<String> {
    let set = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = set(&event.description());
    let Some(html) = event.html() else {
        return vec![plain];
    };
    let text = sanitize(&html, &Policy::default()).text_that_is_seen(usize::MAX);
    let shown = set(&text.unwrap_or(html));
    // A program can have left the plain text empty: without the other one its words would be gone.
    let is_said_twice = !plain.is_empty() && plain != shown;
    std::iter::once(shown)
        .chain(is_said_twice.then_some(plain))
        .collect()
}

/// Mails are the server's: nobody sees them in a calendar.
fn are_same_reminders(one: &Reminders, other: &Reminders) -> bool {
    let on_screen = |reminders: &Reminders| -> Vec<Reminder> {
        let all = reminders.all(&[]).iter();
        all.filter(|one| !one.by_mail).copied().collect()
    };
    let (one, other) = (on_screen(one), on_screen(other));
    one.iter().all(|reminder| other.contains(reminder))
        && other.iter().all(|reminder| one.contains(reminder))
}

/// Whether both series look the same: as a whole, in what is different about single meetings, and in the days that are left out.
/// `None` when one of them cannot be read.
fn is_seen_same(wanted: &Series, there: &Series, own: &TimeZone) -> Option<bool> {
    let whole = |series: &Series| match series.master() {
        Some(master) => Shown::of(series, master, own).map(Some),
        None => Some(None),
    };
    let is_same_whole = match (whole(wanted)?, whole(there)?) {
        (Some(wanted), Some(there)) => wanted.looks_like(&there),
        (None, None) => true,
        _ => false,
    };
    let (apart, apart_there) = (apart(wanted, own)?, apart(there, own)?);
    let is_same_apart = apart.len() == apart_there.len()
        && apart.iter().all(|(key, wanted)| {
            let there = apart_there.get(key);
            there.is_some_and(|there| wanted.looks_like(there))
        });
    Some(is_same_whole && is_same_apart && left_out(wanted, own) == left_out(there, own))
}

fn apart(series: &Series, own: &TimeZone) -> Option<BTreeMap<OccurrenceKey, Shown>> {
    let shown = series.changed().iter().map(|event| {
        let shown = Shown::of(series, event, own)?;
        Some((shown.record.key()?, shown))
    });
    shown.collect()
}

fn left_out(series: &Series, own: &TimeZone) -> BTreeSet<OccurrenceKey> {
    let except = series.master().map(|master| master.repeats().except);
    let except = except.iter().flatten();
    except
        .filter_map(|time| series.id_of(time, own))
        .filter_map(times::key)
        .collect()
}

/// Whether the user's answer stands in every meeting it was for (`is_asked`, by its key), with the words to the organiser.
fn has_answered(
    news: &[EventNews],
    is_asked: impl Fn(Option<OccurrenceKey>) -> bool,
    reply: &Reply,
) -> bool {
    let mut asked = news
        .iter()
        .filter_map(|news| match news {
            EventNews::Event(stored) => Some(&stored.event),
            _ => None,
        })
        .filter(|event| event.answer.is_some() && is_asked(event.key()))
        .peekable();
    let note = reply.note.trim();
    let is_said = |event: &EventRecord| {
        let mut people = event.people.iter();
        event.answer == Some(reply.answer)
            && (note.is_empty() || people.any(|who| who.note.trim() == note))
    };
    asked.peek().is_some() && asked.all(is_said)
}

/// Whether what an invitation says is in the calendar. More can be there: other days of the series, and what is the user's own.
fn has_taken(
    came: &CameByMail,
    answer: Option<&Reply>,
    there: &Series,
    news: &[EventNews],
    own: &TimeZone,
) -> Option<bool> {
    let message = Message::read(came.text.as_bytes()).ok().flatten()?;
    if message.method != Method::Request {
        return None;
    }
    let came = message.calendar.series.first()?;
    let mut keys = Vec::new();
    for event in came.events() {
        let wanted = Shown::of(came, event, own)?;
        let key = wanted.record.key();
        let now = match key {
            Some(key) => there.about(Some(times::instance(key)?), own)?,
            None => there.master()?.clone(),
        };
        let now = Shown::of(there, &now, own)?;
        let holders = holders(&wanted.record, &now.record);
        let there = now.people(&holders);
        let mut people = wanted.people(&holders).into_iter();
        if !wanted.is_the_same_meeting(&now)
            || !people.all(|(who, kind)| there.get(&who) == Some(&kind))
        {
            return Some(false);
        }
        keys.push(key);
    }
    let is_asked = |key: Option<OccurrenceKey>| keys.contains(&None) || keys.contains(&key);
    Some(answer.is_none_or(|reply| has_answered(news, is_asked, reply)))
}

#[cfg(test)]
#[path = "visible_tests.rs"]
mod tests;
