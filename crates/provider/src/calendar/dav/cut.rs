//! "This one and all later ones" at a `CalDAV` server. A file says everything, so everything comes along but the answers:
//! what differs, what was called off, the link to join, files, and what my-mail does not know.

use my_mail_dav::{Item, Split};
use my_mail_ical::{Address, Calendar, CannotCut, Series};
use my_mail_model::{
    CutLosses, CutPlan, CutSince, CutStart, EventField, EventOutcome, EventSaved, EventSeen,
    EventWish, Kept, NewItemKey, OccurrenceKey, Told,
};

use super::{CalDav, Made, Reader, Writer, keep, read_item, remote_id, told};
use crate::calendar::cut::{self, Standing};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::times;

impl CalDav {
    /// What the cut of a series at an occurrence comes to.
    pub(in crate::calendar) async fn plan_cut(
        &self,
        kept: &Kept,
        key: OccurrenceKey,
        wish: Option<&EventWish>,
    ) -> Result<CutStart, CalendarError> {
        let homes = self.homes().await?;
        let me = self.addresses(&homes);
        let item = read_item(kept)?;
        let writer = Writer {
            me: &me,
            own: &self.own,
            at: my_mail_model::Timestamp::from_unix_millis(0),
            is_by_mail: false,
        };
        let series = writer.to_cut(&item)?;
        match cut::standing(series, key, &self.own)? {
            Standing::Later => {}
            Standing::NoSuch => return Ok(CutStart::Gone),
            Standing::First(day, first) => {
                let wish = wish.map(|wish| cut::whole(wish, day, first)).transpose()?;
                return Ok(CutStart::Whole(wish));
            }
        }
        let id = remote_id(item.href.as_str()).ok_or(Refusal::Kept)?;
        let seen = EventSeen {
            id: id.clone(),
            occurrence: Some(key),
        };
        if let Some(wish) = wish {
            // Whatever cannot be done is said now.
            let name = NewItemKey::random(writer.at);
            writer.split(&item, &seen, wish, &name)?;
        }
        let reader = Reader {
            id: &id,
            series,
            version: item.version(),
            is_whole: item.is_whole(),
            me: &me,
            own: &self.own,
        };
        let says = series.master().and_then(|master| reader.event(master));
        let losses = CutLosses {
            answers: cut::answers(&says.ok_or(Refusal::Kept)?),
            ..CutLosses::default()
        };
        Ok(CutStart::Cut(Box::new(CutPlan {
            losses: cut::asked_about(&losses, wish),
            called_off: writer.called_off(series, key),
            // They are in the file the event was read from.
            later: Vec::new(),
            kept: keep(&item).ok_or(Refusal::Kept)?,
        })))
    }

    pub(super) fn after_split(&self, split: Split, me: &[Address]) -> EventOutcome {
        let news = |item: &Item<Calendar>| self.news(item, me).unwrap_or_default();
        match split {
            Split::Done { before, after } => {
                let mut all = news(&before.item);
                all.extend(news(&after.item));
                EventOutcome::Cut {
                    saved: EventSaved {
                        news: all,
                        told: together(told(before.told), told(after.told)),
                        is_as_wished: before.is_as_wished && after.is_as_wished,
                    },
                    // The old file is written only over the version that was seen.
                    since: CutSince::Nothing,
                }
            }
            Split::ChangedElsewhere(now) => EventOutcome::ChangedElsewhere(news(&now)),
            Split::Gone => EventOutcome::Gone,
        }
    }
}

/// Who was told of two things that are one to the user.
fn together(first: Told, second: Told) -> Told {
    match (first, second) {
        (Told::Nobody, told) | (told, Told::Nobody) => told,
        (Told::ByServer { mut not_reached }, Told::ByServer { not_reached: more }) => {
            for who in more {
                if !not_reached.contains(&who) {
                    not_reached.push(who);
                }
            }
            Told::ByServer { not_reached }
        }
        (Told::ByMail, Told::ByMail) => Told::ByMail,
        // One by the server and one by mail, or something nobody knows.
        _ => Told::Unknown,
    }
}

impl Writer<'_> {
    /// The series of a file that can be cut.
    fn to_cut<'a>(&self, item: &'a Item<Calendar>) -> Result<&'a Series, Refusal> {
        if !item.is_whole() {
            return Err(Refusal::NotReadWhole);
        }
        let series = item.file.series.first().ok_or(Refusal::Kept)?;
        let master = series.master().ok_or(Refusal::Invalid("no series"))?;
        if !self.is_own(master) {
            return Err(Refusal::NotYours);
        }
        if !series.repeats() {
            return Err(Refusal::Invalid("no series"));
        }
        Ok(series)
    }

    /// The occurrences after `key` that were called off.
    fn called_off(&self, series: &Series, key: OccurrenceKey) -> Vec<OccurrenceKey> {
        let Some(master) = series.master() else {
            return Vec::new();
        };
        let times = master.repeats().except;
        let keys = times
            .iter()
            .filter_map(|time| series.id_of(time, self.own))
            .filter_map(times::key);
        let mut later: Vec<_> = keys.filter(|off| *off > key).collect();
        later.sort_unstable();
        later.dedup();
        later
    }

    /// Both files: the old series up to the occurrence, and the new one with what is wished.
    pub(super) fn split(
        &self,
        item: &Item<Calendar>,
        seen: &EventSeen,
        wish: &EventWish,
        name: &NewItemKey,
    ) -> Result<(Calendar, Calendar), Refusal> {
        let series = self.to_cut(item)?;
        let key = seen.occurrence.ok_or(Refusal::Kept)?;
        let id = times::instance(key).ok_or(Refusal::Kept)?;
        let (before, mut after) = series
            .try_split_at(id, &name.id(), self.moment(), self.own)
            .map_err(|_| Refusal::Unsupported(EventField::Repeats))?;
        self.change_times(&mut after, wish)?;
        self.say(after.master_mut().ok_or(Refusal::Kept)?, wish)?;
        Ok((before.to_calendar(), after.to_calendar()))
    }

    /// Ends the series before an occurrence.
    pub(super) fn end(&self, series: &mut Series, seen: &EventSeen) -> Result<Made, Refusal> {
        if !series.any().is_some_and(|event| self.is_own(event)) {
            return Err(Refusal::NotYours);
        }
        let key = seen.occurrence.ok_or(Refusal::Kept)?;
        let id = times::instance(key).ok_or(Refusal::Kept)?;
        match series.try_end_before(id, self.own) {
            Ok(()) => {}
            Err(CannotCut::NoSuchOccurrence) => {
                // It ends before it, or it is another one than the user saw.
                let last = series.bounds(self.own).and_then(|(_, last)| last);
                let is_over = last.is_some_and(|last| times::begins(key, self.own) >= Some(last));
                return Ok(if is_over { Made::Nothing } else { Made::NoSuch });
            }
            Err(CannotCut::IsTheFirst) => return Ok(Made::Emptied),
            Err(_) => return Err(Refusal::Unsupported(EventField::Repeats)),
        }
        if let Some(master) = series.master_mut() {
            self.stamp(master, true);
        }
        Ok(Made::Changed)
    }
}
