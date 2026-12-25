//! An event that goes to another calendar at a `CalDAV` server. Within an account its file is moved, with everything in it,
//! and nobody hears of that: it is the same meeting.

use my_mail_dav::{BadAnswer, DavError, Entry, Fetched, Href, Item, Outcome, name_for};
use my_mail_ical::{Address, Calendar, Component, Event, Property, Series};
use my_mail_model::{
    EventField, EventNews, Kept, MAX_PLACE_CHARS, MAX_SUBJECT_CHARS, MoveCall, MoveOutcome, Moved,
    NewItemKey, OccurrenceKey, RemoteId, Told,
};

use super::{CalDav, LOOKS, Reader, keep, lines, read_item, remote_id};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::moving::{Look, cut_texts};
use crate::calendar::times;

/// What is read of an event, or follows from it. Anything else in it has no word here.
const KNOWN: [&str; 27] = [
    "ATTACH",
    "ATTENDEE",
    "CATEGORIES",
    "CLASS",
    "CONFERENCE",
    "CREATED",
    "DESCRIPTION",
    "DTEND",
    "DTSTAMP",
    "DTSTART",
    "DURATION",
    "EXDATE",
    "LAST-MODIFIED",
    "LOCATION",
    "ORGANIZER",
    "RECURRENCE-ID",
    "RRULE",
    "SEQUENCE",
    "STATUS",
    "STYLED-DESCRIPTION",
    "SUMMARY",
    "TRANSP",
    "UID",
    "X-ALT-DESC",
    "X-GOOGLE-CONFERENCE",
    "X-MICROSOFT-CDO-BUSYSTATUS",
    "X-MICROSOFT-SKYPETEAMSMEETINGURL",
];

/// What of a series has no word here, by the names in the file.
pub(in crate::calendar) fn other(series: &Series) -> Vec<String> {
    let mut names: Vec<String> = series
        .events()
        .map(Event::component)
        .flat_map(|event| {
            let properties = event.properties().iter().map(Property::name);
            // Reminders are read.
            let inside = event.components().iter().map(Component::name);
            properties.chain(inside.filter(|name| !name.eq_ignore_ascii_case("VALARM")))
        })
        .map(str::to_ascii_uppercase)
        .filter(|name| !KNOWN.contains(&name.as_str()))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

pub(in crate::calendar) fn lengths(event: &Event) -> [(EventField, usize, usize); 2] {
    let length = |text: String| text.chars().count();
    [
        (
            EventField::Title,
            length(event.summary()),
            MAX_SUBJECT_CHARS,
        ),
        (EventField::Place, length(event.location()), MAX_PLACE_CHARS),
    ]
}

impl CalDav {
    pub(super) fn href(calendar: &RemoteId) -> Result<Href, Refusal> {
        let href = calendar.as_str().parse();
        href.map_err(|_| Refusal::Invalid("no calendar of a server"))
    }

    /// A file as it is now; `None` when it is not there any more.
    async fn now(
        &self,
        calendar: &RemoteId,
        href: Href,
    ) -> Result<Option<Item<Calendar>>, CalendarError> {
        let at = self.collection(&Self::href(calendar)?, false).await?;
        let entry = Entry { href, listed: None };
        let now = jiff::Timestamp::now();
        let fetched: Fetched<Calendar> = self.client.fetch(&at, &[entry], &[], now).await?;
        if let Some(item) = fetched.items.into_iter().next() {
            return Ok(Some(item));
        }
        if !fetched.gone.is_empty() {
            return Ok(None);
        }
        Err(if fetched.unreadable.is_empty() {
            DavError::BadAnswer(BadAnswer::Incomplete).into()
        } else {
            Refusal::NotReadWhole.into()
        })
    }

    /// A file with everything in it.
    pub(in crate::calendar) async fn look_whole(
        &self,
        calendar: &RemoteId,
        kept: &Kept,
    ) -> Result<Option<Look>, CalendarError> {
        let seen = read_item(kept)?;
        let homes = self.homes().await?;
        let me = self.addresses(&homes);
        let Some(now) = self.now(calendar, seen.href.clone()).await? else {
            return Ok(None);
        };
        Ok(Some(self.whole(&seen, &now, &me)?))
    }

    fn whole(
        &self,
        seen: &Item<Calendar>,
        now: &Item<Calendar>,
        me: &[Address],
    ) -> Result<Look, Refusal> {
        let id = remote_id(now.href.as_str()).ok_or(Refusal::Kept)?;
        let series = now.file.series.first().ok_or(Refusal::NotReadWhole)?;
        let reader = Reader {
            id: &id,
            series,
            version: now.version(),
            is_whole: now.is_whole(),
            me,
            own: &self.own,
        };
        let main = series
            .master()
            .or_else(|| series.any())
            .ok_or(Refusal::NotReadWhole)?;
        let read = |event| reader.event(event).ok_or(Refusal::NotReadWhole);
        let off = series.master().map(|master| master.repeats().except);
        let off = off.iter().flatten();
        let off: Vec<OccurrenceKey> = off
            .filter_map(|time| series.id_of(time, &self.own))
            .filter_map(times::key)
            .collect();
        Ok(Look {
            event: read(main)?,
            kept: keep(now).ok_or(Refusal::Kept)?,
            changed: series
                .changed()
                .iter()
                .map(read)
                .collect::<Result<_, _>>()?,
            off,
            files: Vec::new(),
            other: other(series),
            cut: cut_texts(series.events().map(lengths)),
            news: self.news(now, me).unwrap_or_default(),
            is_as_seen: lines(&seen.file, me) == lines(&now.file, me),
            is_ordinary: series.master().is_some() && now.is_whole(),
        })
    }

    /// What a call made, when it did.
    pub(in crate::calendar) async fn find_made(
        &self,
        calendar: &RemoteId,
        key: &NewItemKey,
    ) -> Result<Option<Kept>, CalendarError> {
        let name = name_for::<Calendar>(&key.id());
        let href = format!("{}{name}", calendar.as_str());
        let href = href.parse().map_err(|_| Refusal::Kept)?;
        let made = self.now(calendar, href).await?;
        Ok(made.as_ref().and_then(keep))
    }

    pub(in crate::calendar) async fn move_within(
        &self,
        call: &MoveCall,
        seen: &Kept,
    ) -> Result<MoveOutcome, CalendarError> {
        let homes = self.homes().await?;
        let me = self.addresses(&homes);
        let to = self.collection(&Self::href(&call.to)?, false).await?;
        let mut item = read_item(seen)?;
        let old = remote_id(item.href.as_str()).ok_or(Refusal::Kept)?;
        if call.event.as_str().split('#').next() != Some(old.as_str()) {
            return Err(Refusal::Kept.into());
        }
        let name = name_for::<Calendar>(&call.key.id());
        for _ in 0..LOOKS {
            match self.client.move_to(&homes, &item, &to, &name).await? {
                Outcome::Saved(saved) => {
                    return Ok(MoveOutcome::Done(Box::new(Moved {
                        here: vec![EventNews::Removed(old)],
                        there: self.news(&saved.item, &me).unwrap_or_default(),
                        told_here: Told::Nobody,
                        told_there: Told::Nobody,
                        is_as_wished: saved.is_as_wished,
                    })));
                }
                // Somebody answered.
                Outcome::ChangedElsewhere(now)
                    if now.href == item.href && lines(&item.file, &me) == lines(&now.file, &me) =>
                {
                    item = *now;
                }
                Outcome::ChangedElsewhere(now) => {
                    let now = if now.href == item.href { *now } else { item };
                    let news = self.news(&now, &me).unwrap_or_default();
                    return Ok(MoveOutcome::ChangedElsewhere(news));
                }
                Outcome::Gone => return Ok(MoveOutcome::Gone),
            }
        }
        Err(CalendarError::Unsettled)
    }
}
