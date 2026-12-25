//! Appointments and meetings ([MS-OXOCAL]) as iCalendar.
//!
//! **Times.** One appointment is written with its moment in UTC, as that is what the file knows for certain, and the zone it was
//! made in stands beside it (`X-WR-TIMEZONE`). A series goes by the clock of its zone, which has the name IANA has for it, or
//! else the rules the file says. The end of a rule is the last day it holds on, as Outlook means it, and not a moment.
//!
//! **Single times that are different** stand in two places of an item: when they are and what they are called in the packed
//! repetition, their text, files and people in messages inside the item.

use std::collections::HashMap;
use std::io::{Read, Seek};

use jiff::ToSpan as _;
use jiff::civil::{Date, DateTime};
use my_mail_ical::{
    Address, Answer, Attendee, AttendeeKind, Calendar, CalendarTime, Class, Event, Length,
    Organizer, Role, ShowAs, Status, Trigger,
};

use super::repeat::{Changed, Repeat, Words, minutes};
use super::zone::{Definition, Rule, Zone, known};
use super::{Attached, CREATED, Exception, Id, MODIFIED, Reader, moment, with_lines};
use crate::compose::people::{FROM, Invited};
use crate::error::{Damage, Fault};
use crate::ltp::{Props, Value};
use crate::names::{APPOINTMENT, COMMON, MEETING};
use crate::{LossKind, compose};

/// `PidTagExceptionStartTime`.
pub(super) const EXCEPTION_START: u16 = 0x7ffb;
/// Who holds a meeting when nobody knows their address, as Exchange writes it too. No mail can go there, and nobody is that: a
/// meeting without an organiser would look like one of the user's own, and its guests would hear of every change.
const NOBODY: &str = "invalid:nomail";
/// The most text of one item, below what `crates/ical` reads.
const MOST_TEXT: usize = 60 * 1024 * 1024;
/// "Remind as usual" ([MS-OXORMDR] 2.2.1.3), which is a quarter of an hour.
const USUAL: i64 = 0x5ae9_80e1;
const A_YEAR: i64 = 366 * 1440;

const START: [Id; 3] = [
    Id::Named(&APPOINTMENT, 0x820d),
    Id::Named(&COMMON, 0x8516),
    Id::Tag(0x0060),
];
const END: [Id; 3] = [
    Id::Named(&APPOINTMENT, 0x820e),
    Id::Named(&COMMON, 0x8517),
    Id::Tag(0x0061),
];
const DURATION: Id = Id::Named(&APPOINTMENT, 0x8213);
const ALL_DAY: Id = Id::Named(&APPOINTMENT, 0x8215);
const LOCATION: Id = Id::Named(&APPOINTMENT, 0x8208);
const SHOWN_AS: Id = Id::Named(&APPOINTMENT, 0x8205);
const STATE: Id = Id::Named(&APPOINTMENT, 0x8217);
const RESPONSE: Id = Id::Named(&APPOINTMENT, 0x8218);
const SEQUENCE: Id = Id::Named(&APPOINTMENT, 0x8201);
const NO_PROPOSALS: Id = Id::Named(&APPOINTMENT, 0x825a);
const REPEATS: Id = Id::Named(&APPOINTMENT, 0x8223);
const REPETITION: Id = Id::Named(&APPOINTMENT, 0x8216);
const ZONE_RULE: Id = Id::Named(&APPOINTMENT, 0x8233);
const ZONE_WORDS: Id = Id::Named(&APPOINTMENT, 0x8234);
const ZONE_OF_SERIES: Id = Id::Named(&APPOINTMENT, 0x8260);
const ZONE_OF_START: Id = Id::Named(&APPOINTMENT, 0x825e);
const REMINDS: Id = Id::Named(&COMMON, 0x8503);
const REMINDER: Id = Id::Named(&COMMON, 0x8501);
const GLOBAL_ID: Id = Id::Named(&MEETING, 0x03);
const CLEAN_ID: Id = Id::Named(&MEETING, 0x23);
const SENSITIVITY: Id = Id::Tag(compose::id::SENSITIVITY);
const IMPORTANCE: Id = Id::Tag(compose::id::IMPORTANCE);
/// Whom a received meeting came to: their internet address, and the one they have in their store.
const CAME_TO: [Id; 2] = [Id::Tag(0x5d07), Id::Tag(0x0076)];

/// What an appointment can say and a calendar file cannot.
const FIELDS: [(Id, &str); 4] = [
    (Id::Named(&COMMON, 0x853a), "Contacts"),
    (Id::Named(&COMMON, 0x8539), "Companies"),
    (Id::Named(&COMMON, 0x8535), "Billing"),
    (Id::Named(&COMMON, 0x8534), "Mileage"),
];

/// When an event is.
struct Times {
    start: CalendarTime,
    end: CalendarTime,
}

/// A series: what it repeats by, and on which clock.
struct Series {
    repeat: Repeat,
    zone: Option<Zone>,
    /// What the zone is called in the file that is written.
    zone_name: String,
    is_all_day: bool,
}

/// Writes the appointment in `props`.
pub(super) fn write<R: Read + Seek>(
    reader: &mut Reader<'_, '_, R>,
    props: &Props,
) -> Result<String, Fault> {
    let start = reader.first_time(props, &START)?;
    let end = reader.first_time(props, &END)?;
    let is_all_day = reader.is(props, ALL_DAY)? == Some(true);
    let made_in = reader.definition(props, ZONE_OF_START)?;
    let zone = Zone::of(made_in.clone(), None);
    let series = reader.series(props, is_all_day, made_in)?;
    let rule = series.as_ref().and_then(|series| series.repeat.rule());

    let times = match &series {
        // Not even its first time has to be right when the rule is one nobody can follow: then what the item says counts.
        Some(series) if rule.is_some() || start.is_none() => series.times(),
        _ => {
            let start = start.ok_or(Damage::Heap)?;
            let end = match end {
                Some(end) => end,
                None => reader.end_of(props, start)?,
            };
            if is_all_day && zone.is_none() && (day_is_doubtful(start) || day_is_doubtful(end)) {
                reader.composer.lose(LossKind::Doubtful, None);
            }
            single(start, end, is_all_day, zone.as_ref())
        }
    };
    let uid = reader.uid(props, series.is_some())?;

    let modified = reader.time(props, Id::Tag(MODIFIED))?;
    let created = reader.time(props, Id::Tag(CREATED))?;
    let stamp = modified.or(created).or(start).and_then(moment);
    let mut event = Event::new(&uid, &times.start, &times.end, stamp.unwrap_or_default());
    let mut lines = Vec::new();
    if let Some(created) = created {
        lines.push(format!("CREATED:{}", CalendarTime::Utc(created).value()));
    }
    if let Some(sequence) = reader.number(props, SEQUENCE)?.filter(|number| *number > 0) {
        lines.push(format!("SEQUENCE:{sequence}"));
    }
    if reader.is(props, NO_PROPOSALS)? == Some(true) {
        lines.push("X-MICROSOFT-DISALLOW-COUNTER:TRUE".to_owned());
    }
    let html = reader.details(props, &mut event)?;
    reader.lose_fields(props, &FIELDS)?;
    let is_meeting = reader.people_of(props, &mut event)?;
    let (files, exceptions) = reader.attached(props)?;

    let mut text = head(
        series
            .as_ref()
            .map_or(zone.as_ref(), |series| series.zone.as_ref()),
    );
    let mut whole = event.clone();
    whole.set_rule(rule.as_ref());
    attach(&mut whole, &files);
    let mut own = lines.clone();
    own.extend(html.as_deref().map(as_html));
    match &series {
        Some(series) if rule.is_some() => {
            if let Some(Zone::Own(rule)) = &series.zone {
                text.push_str(&rule.describe(&series.zone_name));
            }
            for day in &series.repeat.left_out {
                own.extend(
                    series
                        .repeat
                        .start_on(*day)
                        .map(|at| series.line("EXDATE", at)),
                );
            }
            text.push_str(&with_lines(whole.component(), &own));
            // The files of the series go with each of its times, unless they would become many.
            let size = files.iter().map(|file| file.bytes.len()).sum::<usize>();
            let is_small = size.saturating_mul(series.repeat.changed.len()) <= super::MOST_FILES;
            let changes = Changes {
                event: &event,
                lines: &lines,
                html: html.as_deref(),
                files: if is_small { &files } else { &[] },
                is_meeting,
            };
            reader.changes(series, &changes, exceptions, &mut text)?;
            if series.repeat.is_cut {
                reader.composer.lose(LossKind::Repetition, None);
            }
        }
        _ => {
            if series.is_some() || reader.is(props, REPEATS)? == Some(true) {
                reader.composer.lose(LossKind::Repetition, None);
            }
            for _ in exceptions {
                reader.composer.lose_one(LossKind::Repetition, None);
            }
            text.push_str(&with_lines(whole.component(), &own));
        }
    }
    text.push_str("END:VCALENDAR\r\n");
    Ok(text)
}

/// What the changed times of a series have from it.
struct Changes<'a> {
    event: &'a Event,
    lines: &'a [String],
    html: Option<&'a str>,
    files: &'a [Attached],
    is_meeting: bool,
}

/// The beginning of a calendar, and the zone it was made in.
fn head(zone: Option<&Zone>) -> String {
    let empty = Calendar::new().to_text();
    let mut text = empty
        .strip_suffix("END:VCALENDAR\r\n")
        .unwrap_or(&empty)
        .to_owned();
    if let Some(Zone::Known(name, _)) = zone {
        text.push_str("X-WR-TIMEZONE:");
        text.push_str(name);
        text.push_str("\r\n");
    }
    text
}

/// The line that has the description as HTML.
fn as_html(html: &str) -> String {
    let nothing = CalendarTime::from_moment(jiff::Timestamp::UNIX_EPOCH);
    let mut event = Event::new("", &nothing, &nothing, jiff::Timestamp::UNIX_EPOCH);
    event.set_description(html);
    let text = event.component().to_text();
    let start = text.find("DESCRIPTION:").unwrap_or(text.len());
    let line = text[start..]
        .strip_prefix("DESCRIPTION:")
        .unwrap_or_default();
    let line = line.strip_suffix("END:VEVENT\r\n").unwrap_or(line);
    format!(
        "X-ALT-DESC;FMTTYPE=text/html:{}",
        line.trim_end_matches("\r\n")
    )
}

fn attach(event: &mut Event, files: &[Attached]) {
    for file in files {
        event.attach_file(&file.bytes, &file.name, &file.media_type);
    }
}

/// The day whose midnight is nearest.
fn nearest_day(at: DateTime) -> Option<Date> {
    if at.hour() < 12 {
        Some(at.date())
    } else {
        at.date().tomorrow().ok()
    }
}

/// Whether [`day_of`] can be a day off: at ten it is midnight in Hawaii and on Kiritimati, at eleven on Niue and on Tonga, and an
/// hour earlier or later where it is summer.
pub(super) fn day_is_doubtful(at: DateTime) -> bool {
    matches!(at.hour(), 10 | 11)
}

/// The day that begins at a moment in UTC, where nobody knows the zone: that of somebody between Hawaii and New Zealand.
pub(super) fn day_of(at: DateTime) -> Option<Date> {
    if at.hour() < 11 {
        Some(at.date())
    } else {
        at.date().tomorrow().ok()
    }
}

/// When a single appointment is.
fn single(start: DateTime, end: DateTime, is_all_day: bool, zone: Option<&Zone>) -> Times {
    let end = end.max(start);
    let day = |at: DateTime| match zone.and_then(|zone| zone.clock(at)) {
        Some(there) => nearest_day(there),
        None => day_of(at),
    };
    if is_all_day && let (Some(first), Some(until)) = (day(start), day(end)) {
        return whole_days(first, until);
    }
    Times {
        start: CalendarTime::Utc(start),
        end: CalendarTime::Utc(end),
    }
}

/// From a day up to another, but at least one.
fn whole_days(first: Date, until: Date) -> Times {
    let until = until.max(first.tomorrow().unwrap_or(first));
    Times {
        start: CalendarTime::Day(first),
        end: CalendarTime::Day(until),
    }
}

impl Series {
    fn zoned(&self, at: DateTime) -> CalendarTime {
        match &self.zone {
            Some(Zone::Known(name, _)) if name == "UTC" => CalendarTime::Utc(at),
            Some(_) => CalendarTime::Zoned(at, self.zone_name.clone()),
            None => CalendarTime::Floating(at),
        }
    }

    /// From one time to another on the clock of the series.
    fn span(&self, start: DateTime, end: DateTime, is_all_day: bool) -> Times {
        let end = end.max(start);
        if is_all_day && let (Some(first), Some(until)) = (nearest_day(start), nearest_day(end)) {
            return whole_days(first, until);
        }
        Times {
            start: self.zoned(start),
            end: self.zoned(end),
        }
    }

    /// When the first one is.
    fn times(&self) -> Times {
        self.span(self.repeat.first.0, self.repeat.first.1, self.is_all_day)
    }

    /// A line that names one of its times.
    fn line(&self, name: &str, at: DateTime) -> String {
        let at = if self.is_all_day {
            CalendarTime::Day(at.date())
        } else {
            self.zoned(at)
        };
        let value = at.value();
        match at {
            CalendarTime::Day(_) => format!("{name};VALUE=DATE:{value}"),
            CalendarTime::Zoned(_, zone) => format!("{name};TZID=\"{zone}\":{value}"),
            CalendarTime::Utc(_) | CalendarTime::Floating(_) => format!("{name}:{value}"),
        }
    }
}

impl<R: Read + Seek> Reader<'_, '_, R> {
    fn first_time(&mut self, props: &Props, ids: &[Id]) -> Result<Option<DateTime>, Fault> {
        for id in ids {
            if let Some(at) = self.time(props, *id)? {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    /// The end of an appointment that says only how long it is.
    fn end_of(&mut self, props: &Props, start: DateTime) -> Result<DateTime, Fault> {
        let length = self.number(props, DURATION)?.unwrap_or_default();
        let length = length.clamp(0, 100 * A_YEAR);
        Ok(start.checked_add(length.minutes()).unwrap_or(start))
    }

    fn definition(&mut self, props: &Props, id: Id) -> Result<Option<Definition>, Fault> {
        let bytes = self.bytes(props, id)?;
        Ok(bytes.and_then(|bytes| Definition::read(&bytes)))
    }

    /// How the appointment repeats, if it does.
    fn series(
        &mut self,
        props: &Props,
        is_all_day: bool,
        made_in: Option<Definition>,
    ) -> Result<Option<Series>, Fault> {
        if self.is(props, REPEATS)? == Some(false) {
            return Ok(None);
        }
        let Some(packed) = self.bytes(props, REPETITION)? else {
            return Ok(None);
        };
        let Some(repeat) = Repeat::read(&packed) else {
            self.composer.lose(LossKind::Repetition, None);
            return Ok(None);
        };
        let rule = self.bytes(props, ZONE_RULE)?;
        let rule = rule.and_then(|bytes| Rule::read(&bytes));
        let definition = self.definition(props, ZONE_OF_SERIES)?;
        // Older files have the name only for what is shown.
        let definition = definition.or(made_in.filter(|zone| known(&zone.name).is_some()));
        let zone = Zone::of(definition, rule);
        if zone.is_none() && !is_all_day {
            // On which clock it goes is not said.
            self.composer.lose(LossKind::Doubtful, None);
        }
        let zone_name = if let Some(Zone::Known(name, _)) = &zone {
            name.clone()
        } else {
            let words = self.words(props, ZONE_WORDS)?.unwrap_or_default();
            let is_plain = |letter: &char| !letter.is_control() && !"\"^\\".contains(*letter);
            let words = words.chars().filter(is_plain).take(120).collect::<String>();
            let words = words.trim();
            // One that everybody knows would be taken for that, whatever its rules say.
            if words.is_empty() || words.contains('/') || known(words).is_some() {
                "Outlook".to_owned()
            } else {
                words.to_owned()
            }
        };
        Ok(Some(Series {
            repeat,
            zone,
            zone_name,
            is_all_day,
        }))
    }

    /// The name the appointment has everywhere ([MS-OXCICAL] 2.1.3.1.1.20.26). One time of a series that somebody was
    /// invited to alone has a name of its own: there is no series here that it could belong to.
    fn uid(&mut self, props: &Props, is_series: bool) -> Result<String, Fault> {
        let id = match self.bytes(props, GLOBAL_ID)? {
            None => self.bytes(props, CLEAN_ID)?,
            id => id,
        };
        let uid = id.as_deref().and_then(|id| global_uid(id, is_series));
        Ok(uid.unwrap_or_else(|| self.known.uid(self.nid)))
    }

    /// What it is about, and how it is shown. Gives its description as HTML.
    fn details(&mut self, props: &Props, event: &mut Event) -> Result<Option<String>, Fault> {
        event.set_summary(&self.subject(props)?.unwrap_or_default());
        event.set_location(&self.words(props, LOCATION)?.unwrap_or_default());
        let shown_as = self.number(props, SHOWN_AS)?;
        event.set_show_as(show_as(shown_as.and_then(|word| u32::try_from(word).ok())));
        match self.number(props, SENSITIVITY)? {
            // "Personal" is what Outlook calls something others see and should not mind.
            Some(1 | 2) => event.set_class(Class::Private),
            Some(3) => event.set_class(Class::Confidential),
            _ => {}
        }
        // [MS-OXCICAL] 2.1.3.1.1.20.16
        match self.number(props, IMPORTANCE)? {
            Some(0) => event.set_priority(Some(9)),
            Some(2) => event.set_priority(Some(1)),
            _ => {}
        }
        let state = self.number(props, STATE)?.unwrap_or_default();
        if state & 4 != 0 {
            event.set_status(Status::Cancelled);
        }
        let categories = self.categories(props)?;
        set_categories(event, &categories);
        if self.is(props, REMINDS)? == Some(true) {
            let before = self.number(props, REMINDER)?.unwrap_or(USUAL);
            event.set_reminders(&[reminder(before)]);
        }
        let (plain, html) = self.description(props)?;
        event.set_description(&plain);
        Ok(html)
    }

    /// Who holds it and who is invited. `false` when it is an appointment of one's own.
    fn people_of(&mut self, props: &Props, event: &mut Event) -> Result<bool, Fault> {
        // A meeting, or one that somebody else sent.
        let is_meeting = self.number(props, STATE)?.unwrap_or_default() & 3 != 0;
        let all = self.composer.everybody_invited(props, self.pages.text)?;
        if !is_meeting {
            let names = all.iter().map(|one| one.person.name.trim());
            let names = names.filter(|name| !name.is_empty()).collect::<Vec<_>>();
            if !names.is_empty() {
                self.lose_field("Guests", &names.join(", "));
            }
            return Ok(false);
        }
        let is_holder = |one: &Invited| one.flags & 2 != 0;
        let holder = match all.iter().find(|one| is_holder(one)) {
            Some(one) => Some(one.person.clone()),
            None => self.composer.person(props, FROM, self.pages.text)?,
        };
        let holder = if let Some(person) = holder {
            if let Some(address) = &person.address {
                Organizer::new(Address::mailbox(address.as_str()), &person.name)
            } else {
                self.composer
                    .lose_one(LossKind::Address, Some(person.name.clone()));
                nobody(&person.name)
            }
        } else {
            self.composer.lose(LossKind::Details, None);
            nobody("")
        };
        event.set_organizer(Some(&holder));
        let mut attendees = self.attendees(all);

        // What the user answered stands in the item, not beside their name.
        let own = answer(self.number(props, RESPONSE)?.unwrap_or_default());
        if own != Answer::NeedsAction {
            for id in CAME_TO {
                let Some(address) = self.words(props, id)? else {
                    continue;
                };
                let address = Address::mailbox(&address);
                for one in &mut attendees {
                    if one.address.is_same(&address) && one.answer == Answer::NeedsAction {
                        one.answer = own;
                        one.asks = false;
                    }
                }
            }
        }
        event.set_attendees(&attendees);
        Ok(true)
    }

    /// Those who are invited, without whoever holds the meeting and those who are not invited any more.
    fn attendees(&mut self, all: Vec<Invited>) -> Vec<Attendee> {
        let mut attendees = Vec::new();
        for one in all {
            if one.flags & 0x22 != 0 {
                continue;
            }
            let Some(address) = &one.person.address else {
                self.composer
                    .lose_one(LossKind::Address, Some(one.person.name));
                continue;
            };
            let mut attendee = Attendee::new(Address::mailbox(address.as_str()), &one.person.name);
            match one.kind {
                2 => attendee.role = Role::Optional,
                3 => attendee.kind = AttendeeKind::Resource,
                _ => {}
            }
            attendee.answer = answer(one.answer);
            attendee.asks = attendee.answer == Answer::NeedsAction;
            attendees.push(attendee);
        }
        attendees
    }

    /// Writes the times of a series that are different.
    fn changes(
        &mut self,
        series: &Series,
        from: &Changes<'_>,
        exceptions: Vec<Exception>,
        text: &mut String,
    ) -> Result<(), Fault> {
        // By when they are, on the clock of the series.
        let mut inside = HashMap::new();
        let mut strays = 0;
        for exception in exceptions {
            let start = self.first_time(&exception.props, &START[..1])?;
            let there = start.and_then(|start| series.zone.as_ref()?.clock(start));
            match there.or(exception.start).and_then(minutes) {
                Some(at) if !inside.contains_key(&at) => {
                    inside.insert(at, exception.props);
                }
                _ => strays += 1,
            }
        }
        for (index, changed) in series.repeat.changed.iter().enumerate() {
            let exception = inside.remove(&changed.start);
            let one = self.change(series, from, changed, exception.as_ref())?;
            let Some(one) = one else {
                self.composer.lose_one(LossKind::Repetition, None);
                continue;
            };
            self.composer.ndb.charge(one.len())?;
            if text.len() + one.len() > MOST_TEXT {
                for _ in index..series.repeat.changed.len() {
                    self.composer.lose_one(LossKind::Repetition, None);
                }
                return Ok(());
            }
            text.push_str(&one);
        }
        // They say what is different about a time that the series has not.
        for _ in 0..strays + inside.len() {
            self.composer.lose_one(LossKind::Repetition, None);
        }
        Ok(())
    }

    fn change(
        &mut self,
        series: &Series,
        from: &Changes<'_>,
        changed: &Changed,
        inside: Option<&Props>,
    ) -> Result<Option<String>, Fault> {
        use super::repeat::clock;
        let times = [changed.original, changed.start, changed.end].map(clock);
        let [Some(original), Some(start), Some(end)] = times else {
            return Ok(None);
        };
        let mut event = from.event.clone();
        let is_all_day = changed.all_day.unwrap_or(series.is_all_day);
        let times = series.span(start, end, is_all_day);
        event.set_time(&times.start, &times.end);
        let words = |words: &Words| {
            let value = match words.clone() {
                Words::Narrow(bytes) => Value::Text8(bytes),
                Words::Wide(bytes) => Value::Text16(bytes),
            };
            value
                .text(self.pages.text)
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        if let Some(subject) = &changed.subject {
            event.set_summary(&words(subject));
        }
        if let Some(location) = &changed.location {
            event.set_location(&words(location));
        }
        if changed.shown_as.is_some() {
            event.set_show_as(show_as(changed.shown_as));
        }
        let reminds = changed.reminder.unwrap_or(!event.alarms().is_empty());
        if !reminds {
            event.set_reminders(&[]);
        } else if changed.reminder.is_some() || changed.reminder_delta.is_some() {
            let own = event.alarms().first().map(|alarm| alarm.trigger);
            let delta = changed
                .reminder_delta
                .map(|delta| reminder(i64::from(delta)));
            let trigger = delta.or(own).unwrap_or_else(|| reminder(USUAL));
            // Made anew, as a reminder has the name of its event.
            event.set_reminders(&[]);
            event.set_reminders(&[trigger]);
        }
        let mut html = from.html.map(str::to_owned);
        let mut files = Vec::new();
        if let Some(props) = inside {
            if changed.has_body {
                let (plain, own) = self.description(props)?;
                event.set_description(&plain);
                html = own;
            }
            let categories = self.categories(props)?;
            if !categories.is_empty() {
                set_categories(&mut event, &categories);
            }
            let all = self.composer.everybody_invited(props, self.pages.text)?;
            if !all.is_empty() {
                let own = self.attendees(all);
                // Somebody can be invited to this one time alone.
                if !from.is_meeting && !own.is_empty() {
                    self.composer.lose(LossKind::Details, None);
                    event.set_organizer(Some(&nobody("")));
                }
                event.set_attendees(&own);
            }
            if changed.has_files {
                files = self.attached(props)?.0;
            }
        } else if changed.has_body || changed.has_files {
            self.composer.lose(LossKind::Repetition, None);
        }
        if files.is_empty() {
            attach(&mut event, from.files);
        } else {
            attach(&mut event, &files);
        }
        let mut lines = vec![series.line("RECURRENCE-ID", original)];
        lines.extend_from_slice(from.lines);
        lines.extend(html.as_deref().map(as_html));
        Ok(Some(with_lines(event.component(), &lines)))
    }
}

fn nobody(name: &str) -> Organizer {
    let address = Address::parse(NOBODY).unwrap_or_else(|| Address::mailbox(""));
    Organizer::new(address, name)
}

fn set_categories(event: &mut Event, names: &[String]) {
    if !names.is_empty() {
        let names = names.iter().map(String::as_str).collect::<Vec<_>>();
        event.set_categories(&names);
    }
}

fn show_as(word: Option<u32>) -> ShowAs {
    match word {
        Some(0) => ShowAs::Free,
        Some(1) => ShowAs::Tentative,
        Some(3) => ShowAs::Away,
        Some(4) => ShowAs::Elsewhere,
        _ => ShowAs::Busy,
    }
}

fn answer(word: i64) -> Answer {
    match word {
        2 => Answer::Tentative,
        3 => Answer::Accepted,
        4 => Answer::Declined,
        _ => Answer::NeedsAction,
    }
}

fn reminder(before: i64) -> Trigger {
    let before = if before == USUAL { 15 } else { before };
    let before = i32::try_from(before.clamp(-A_YEAR, A_YEAR)).unwrap_or(15);
    Trigger::Start(Length::minutes(-before))
}

/// The name in a global id ([MS-OXOCAL] 2.2.1.27). Another program's own name stands inside Outlook's.
fn global_uid(id: &[u8], is_series: bool) -> Option<String> {
    const FOREIGN: &[u8] = b"vCal-Uid\x01\0\0\0";
    let day = id.get(16..20)?;
    let data = id.get(40..)?;
    let suffix = if !is_series && day != [0; 4] {
        let year = u16::from_be_bytes([day[0], day[1]]);
        format!("-{year:04}{:02}{:02}", day[2], day[3])
    } else {
        String::new()
    };
    let foreign = data.strip_prefix(FOREIGN).and_then(|name| {
        let name = name.split(|byte| *byte == 0).next()?;
        let name = std::str::from_utf8(name).ok()?.trim();
        (!name.is_empty() && !name.contains(char::is_control)).then(|| name.to_owned())
    });
    let uid = foreign.unwrap_or_else(|| {
        use std::fmt::Write as _;
        let mut uid = String::with_capacity(id.len() * 2);
        for (at, byte) in id.iter().enumerate() {
            let byte = if (16..20).contains(&at) { 0 } else { *byte };
            let _ = write!(uid, "{byte:02X}");
        }
        uid
    });
    // A longer one is none, and servers make file names of them.
    (uid.len() <= 500).then(|| uid + &suffix)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn global(day: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut id = vec![
            4, 0, 0, 0, 0x82, 0, 0xe0, 0, 0x74, 0xc5, 0xb7, 0x10, 0x1a, 0x82, 0xe0, 8,
        ];
        id.extend(day);
        id.extend([0; 16]);
        id.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
        id.extend(data);
        id
    }

    #[test]
    fn names_of_meetings() {
        let day = [0x07, 0xde, 3, 9];
        let own =
            "040000008200E00074C5B7101A82E008000000000000000000000000000000000000000002000000ABCD";
        let foreign = b"vCal-Uid\x01\0\0\0a-1@example.com\0";
        for (day, data, is_series, uid) in [
            ([0; 4], &[0xab, 0xcd][..], true, own.to_owned()),
            ([0; 4], &[0xab, 0xcd], false, own.to_owned()),
            (day, &[0xab, 0xcd], true, own.to_owned()),
            (day, &[0xab, 0xcd], false, format!("{own}-20140309")),
            ([0; 4], foreign, false, "a-1@example.com".to_owned()),
            (day, foreign, false, "a-1@example.com-20140309".to_owned()),
        ] {
            let found = global_uid(&global(day, data), is_series);
            assert_eq!(found, Some(uid));
        }
        assert_eq!(global_uid(&[4; 39], false), None);
        assert_eq!(global_uid(&global([0; 4], &[1; 500]), false), None);
    }

    #[test]
    fn whole_days_without_a_zone() {
        // Midnight in Honolulu, Berlin, Tokyo and Auckland, in summer there.
        for (hour, day) in [(10, 3), (22, 4), (15, 4), (11, 4), (0, 3)] {
            let at = date(2014, 3, 3).at(hour, 0, 0, 0);
            assert_eq!(day_of(at), Some(date(2014, 3, day)));
            assert_eq!(day_is_doubtful(at), matches!(hour, 10 | 11));
        }
    }

    #[test]
    fn reminders_have_their_limits() {
        assert_eq!(reminder(USUAL), Trigger::minutes_before(15));
        assert_eq!(reminder(0), Trigger::minutes_before(0));
        assert_eq!(reminder(-5), Trigger::Start(Length::minutes(5)));
        let year = Trigger::Start(Length::minutes(-366 * 1440));
        assert_eq!(reminder(i64::MAX), year);
    }
}
