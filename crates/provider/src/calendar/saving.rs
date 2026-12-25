//! A whole calendar as iCalendar, for a file of the user's own.
//!
//! What a `CalDAV` server has is a file already and is given as it is. Google's and Microsoft's events are written here, each with all that
//! is different about single times of it. **What iCalendar has no word for, or could only be said wrongly, is named** ([`SaveLoss`]): nothing
//! is left out in silence.
//!
//! Nothing is taken from what is stored: my-mail follows a calendar for some years only, and a copy has all of them.

use std::collections::BTreeSet;

use jiff::tz::TimeZone;
use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_ical::{
    Address, Attendee, Calendar, CalendarTime, Event, Organizer, Series, Status, Trigger,
    zone_named,
};
use my_mail_model::{
    Answer, Description, EmailAddress, EventRecord, OccurrenceKey, Online, Reminder, ReminderAt,
    RemoteId,
};
use my_mail_sanitize::{Policy, sanitize};

use super::copying::is_only_text;
use super::error::{CalendarError, Refusal};
use super::{Calendars, dav, google, graph, times, words};
use crate::copies::made_uid;

/// Something of an event that is not in its file.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum SaveLoss {
    /// A file that is attached to it, by its name.
    File(String),
    /// A reminder that comes by mail.
    MailReminder,
    /// So many people nobody can tell who they are.
    People(usize),
    /// What the user answered: their address is not among those invited.
    Answer,
    /// Its time zone, which has no name here: it stands in the user's own.
    Zone,
    /// How it repeats. Only its first time is in the file.
    Repeats,
    /// So many times that were called off and can't be said to be: they stand in the file as if they took place.
    CalledOff(usize),
    /// Something else, by the name the server has for it.
    Detail(String),
}

impl std::fmt::Debug for SaveLoss {
    /// Without the name of a file.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(_) => formatter.write_str("File"),
            Self::MailReminder => formatter.write_str("MailReminder"),
            Self::People(count) => write!(formatter, "People({count})"),
            Self::Answer => formatter.write_str("Answer"),
            Self::Zone => formatter.write_str("Zone"),
            Self::Repeats => formatter.write_str("Repeats"),
            Self::CalledOff(count) => write!(formatter, "CalledOff({count})"),
            Self::Detail(name) => write!(formatter, "Detail({name})"),
        }
    }
}

/// An event as it stands in a file, with all its times that differ.
#[derive(Debug, Clone)]
pub struct SavedEvent {
    /// The event.
    pub calendar: Calendar,
    /// What it is called, to name what was lost.
    pub title: String,
    /// What is not in it.
    pub losses: Vec<SaveLoss>,
}

/// Some events of a calendar.
#[derive(Debug, Default)]
pub struct SavedEvents {
    /// Those that can be read.
    pub events: Vec<SavedEvent>,
    /// So many more are there and cannot be.
    pub unreadable: usize,
}

/// A calendar that is being read from its beginning to its end.
#[derive(Debug)]
pub enum CalendarReading<M, G> {
    /// Microsoft's.
    Microsoft(graph::Reading<M>),
    /// Google's.
    Google(google::Reading<G>),
    /// A server's.
    Dav(dav::Reading),
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// Reads everything in a calendar, whenever it is. `whose` is the mailbox it belongs to, where that is known: Microsoft says the user's
    /// answer to an invitation apart from those invited, and it is written beside this address.
    ///
    /// # Errors
    ///
    /// [`Refusal::NotShared`] for a colleague's that shows only when they are busy, and for an id of another provider. Nothing is asked yet.
    pub fn read_whole(
        &self,
        calendar: &RemoteId,
        whose: Option<&EmailAddress>,
    ) -> Result<CalendarReading<M, G>, CalendarError> {
        Ok(match self {
            Self::Microsoft(client) => {
                CalendarReading::Microsoft(client.read_whole(calendar, whose)?)
            }
            Self::Google(client) => CalendarReading::Google(client.read_whole(calendar)?),
            Self::Dav(client) => CalendarReading::Dav(client.read_whole(calendar)?),
        })
    }
}

impl<M: GraphTokens, G: GoogleTokens> CalendarReading<M, G> {
    /// The next events, in no order; `None` when there are no more. Every event comes once.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]. Nothing is lost with it: the same ones come when it is asked again.
    /// [`ErrorKind::NotFound`](crate::ErrorKind::NotFound): the calendar is gone.
    pub async fn next(&mut self) -> Result<Option<SavedEvents>, CalendarError> {
        match self {
            Self::Microsoft(reading) => reading.next().await,
            Self::Google(reading) => reading.next().await,
            Self::Dav(reading) => reading.next().await,
        }
    }
}

/// An event, or one time of a series that differs, as a file needs it.
pub(super) struct Part {
    /// What all three say alike.
    pub(super) event: EventRecord,
    /// The title and the place in full: the event has only the beginning of a very long one.
    pub(super) title: String,
    pub(super) place: String,
    pub(super) start: CalendarTime,
    pub(super) end: CalendarTime,
    /// When it was to begin, for one time of a series.
    pub(super) original: Option<CalendarTime>,
    pub(super) created: Option<jiff::Timestamp>,
    pub(super) modified: Option<jiff::Timestamp>,
    /// 1 to 9 (RFC 5545 3.8.1.9).
    pub(super) priority: Option<u8>,
    /// Files that are only linked, each with where it is.
    pub(super) links: Vec<(String, String)>,
    /// What is lost and known already.
    pub(super) losses: Vec<SaveLoss>,
}

/// An event with everything that belongs to it.
pub(super) struct Whole {
    pub(super) main: Part,
    /// How it repeats: lines of a file.
    pub(super) lines: Vec<String>,
    pub(super) changed: Vec<Part>,
    /// The times that don't take place.
    pub(super) off: Vec<OccurrenceKey>,
    /// So many more don't, and nobody can say which they are.
    pub(super) unplaced: usize,
}

/// When an occurrence was to begin, on the clock its series begins on: some programs find it only there.
pub(super) fn original(
    key: OccurrenceKey,
    series: &CalendarTime,
    own: &TimeZone,
) -> Option<CalendarTime> {
    let at = times::begins(key, own)?;
    Some(match (key, series) {
        (OccurrenceKey::Utc(_), CalendarTime::Zoned(_, name)) => {
            series.at(zone_named(name)?.to_datetime(at))
        }
        (OccurrenceKey::Utc(_), _) => CalendarTime::from_moment(at),
        (OccurrenceKey::Floating(_), _) => CalendarTime::Floating(own.to_datetime(at)),
        (OccurrenceKey::Day(_), _) => CalendarTime::Day(own.to_datetime(at).date()),
    })
}

/// A time as a property of this name.
fn line(name: &str, time: &CalendarTime) -> String {
    match time {
        CalendarTime::Day(_) => format!("{name};VALUE=DATE:{}\r\n", time.value()),
        // A name with anything but a zone's letters in it would be another line.
        CalendarTime::Zoned(_, zone) => {
            let zone = zone.replace(|letter: char| letter.is_control() || letter == '"', "");
            format!("{name};TZID=\"{zone}\":{}\r\n", time.value())
        }
        CalendarTime::Floating(_) | CalendarTime::Utc(_) => format!("{name}:{}\r\n", time.value()),
    }
}

/// The lines of a rule that are some, each in its own line.
fn rule_lines(lines: &[String]) -> impl Iterator<Item = &String> {
    lines.iter().filter(|line| {
        let name = line.split([':', ';']).next().unwrap_or_default().trim();
        ["RRULE", "RDATE", "EXRULE", "EXDATE"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
            && !line.contains(char::is_control)
    })
}

/// The losses of one event, each once.
#[derive(Default)]
struct Losses(BTreeSet<SaveLoss>);

impl Losses {
    fn add(&mut self, loss: SaveLoss) {
        self.0.insert(loss);
    }

    fn detail(&mut self, name: &str) {
        self.add(SaveLoss::Detail(name.to_owned()));
    }
}

fn describe(event: &mut Event, said: Option<&Description>, losses: &mut Losses) {
    match said {
        Some(Description::Plain(text)) => event.set_description(text),
        Some(Description::Html(html)) => {
            let text = sanitize(html, &Policy::default()).text_that_is_seen(usize::MAX);
            if text.is_none() {
                losses.detail("description");
            }
            event.set_description(&text.unwrap_or_default());
            if !is_only_text(html) {
                event.set_html(html);
            }
        }
        None => {}
    }
}

fn invite(event: &mut Event, said: &EventRecord, whose: Option<&Address>, losses: &mut Losses) {
    let holds = said.organizer.as_ref().and_then(|who| {
        let address = Address::parse(who.address.as_str())?;
        Some(Organizer::new(address, who.name.as_str()))
    });
    if said.organizer.is_some() && holds.is_none() {
        losses.add(SaveLoss::Detail("organizer".to_owned()));
    }
    event.set_organizer(holds.as_ref());
    let mut unread = said.unread_people;
    let mut people = Vec::with_capacity(said.people.len());
    for one in &said.people {
        let Some(address) = Address::parse(one.who.address.as_str()) else {
            unread += 1;
            continue;
        };
        let mut person = Attendee::new(address, one.who.name.as_str());
        words::set_kind(&mut person, one.kind);
        person.answer = words::to_answer(one.answer);
        person.asks = one.answer == Answer::None;
        person.comment.clone_from(&one.note);
        people.push(person);
        if one.proposes.is_some() {
            losses.detail("proposedNewTime");
        }
    }
    event.set_attendees(&people);
    if unread > 0 {
        losses.add(SaveLoss::People(unread));
    }
    if let Some(answer) = said.answer.filter(|answer| *answer != Answer::None) {
        let answer = words::to_answer(answer);
        let is_said = match whose {
            Some(whose) => event.set_answer(whose, answer),
            None => false,
        };
        if !is_said && !people.iter().any(|person| person.answer == answer) {
            losses.add(SaveLoss::Answer);
        }
    }
}

fn remind(event: &mut Event, reminders: &[Reminder], losses: &mut Losses) {
    let mut wanted = Vec::with_capacity(reminders.len());
    for reminder in reminders {
        if reminder.by_mail {
            losses.add(SaveLoss::MailReminder);
            continue;
        }
        let trigger = match reminder.at {
            ReminderAt::BeforeStart(minutes) => {
                Some(Trigger::Start(my_mail_ical::Length::minutes(-minutes)))
            }
            ReminderAt::BeforeEnd(minutes) => {
                Some(Trigger::End(my_mail_ical::Length::minutes(-minutes)))
            }
            ReminderAt::At(at) => times::from_model(at).map(Trigger::At),
        };
        match trigger {
            Some(trigger) if !wanted.contains(&trigger) => wanted.push(trigger),
            Some(_) => {}
            None => losses.detail("reminder"),
        }
    }
    event.set_reminders(&wanted);
}

impl Part {
    /// The event by itself, as the text of a `VEVENT`.
    fn write(
        &self,
        uid: &str,
        lines: &[String],
        context: &Context<'_>,
        losses: &mut Losses,
    ) -> Result<String, Refusal> {
        const END: &str = "END:VEVENT\r\n";
        let stamp = self.modified.or(self.created).unwrap_or_default();
        let bare = Event::new(uid, &self.start, &self.end, stamp);
        let mut text = bare.component().to_text();
        text.truncate(text.len().saturating_sub(END.len()));
        if let Some(original) = &self.original {
            text.push_str(&line("RECURRENCE-ID", original));
        }
        for rule in rule_lines(lines) {
            text.push_str(rule.trim());
            text.push_str("\r\n");
        }
        let text = format!("{BEGIN}{text}{END}{CLOSE}");
        let mut read = Calendar::read(text.as_bytes()).map_err(|_| Refusal::NotReadWhole)?;
        let mut all = read.series.iter_mut().flat_map(Series::events_mut);
        let event = all.next().ok_or(Refusal::NotReadWhole)?;
        self.say(event, context, losses);
        Ok(event.component().to_text())
    }

    fn say(&self, event: &mut Event, context: &Context<'_>, losses: &mut Losses) {
        let said = &self.event;
        for loss in &self.losses {
            losses.add(loss.clone());
        }
        if said.zone_is_guessed {
            losses.add(SaveLoss::Zone);
        }
        event.set_summary(&self.title);
        describe(event, said.description.as_ref(), losses);
        event.set_location(&self.place);
        event.set_status(if said.is_cancelled {
            Status::Cancelled
        } else if said.is_tentative {
            Status::Tentative
        } else {
            Status::Confirmed
        });
        event.set_show_as(words::to_show_as(said.show_as));
        event.set_class(words::to_class(said.privacy));
        let categories: Vec<&str> = said
            .categories
            .iter()
            .map(my_mail_model::CategoryName::as_str)
            .collect();
        event.set_categories(&categories);
        event.set_priority(self.priority);
        for (name, link) in &self.links {
            match link.parse() {
                Ok(link) => event.attach_link(&link, name),
                Err(_) => losses.add(SaveLoss::File(name.clone())),
            }
        }
        match &said.online {
            Online::No => {}
            Online::Pending => losses.detail("onlineMeeting"),
            Online::Link { url, service } => match url.parse() {
                Ok(link) => {
                    let label = service.map_or("", |service| service.name());
                    event.set_conference(Some(&link), label);
                }
                Err(_) => losses.detail("onlineMeeting"),
            },
        }
        invite(event, said, context.whose, losses);
        // After the title, which a reminder shows.
        remind(event, said.reminders.all(context.usual), losses);
    }
}

const BEGIN: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n";
const CLOSE: &str = "END:VCALENDAR\r\n";

/// What is the same for all events of a calendar.
pub(super) struct Context<'a> {
    pub(super) own: &'a TimeZone,
    /// The calendar's reminders, for events that say only that they have the usual ones: a file has no word for those.
    pub(super) usual: &'a [Reminder],
    pub(super) whose: Option<&'a Address>,
}

impl Whole {
    /// These times don't take place; `None` for one that has no name here.
    pub(super) fn call_off(&mut self, keys: impl IntoIterator<Item = Option<OccurrenceKey>>) {
        for key in keys {
            match key {
                Some(key) => self.off.push(key),
                None => self.unplaced += 1,
            }
        }
    }

    /// Writes it. What cannot be written at all is an event that is counted as unreadable.
    pub(super) fn write(&self, context: &Context<'_>) -> Result<SavedEvent, Refusal> {
        let mut losses = Losses::default();
        let said = &self.main.event;
        let uid = if said.uid.trim().is_empty() {
            made_uid(&said.id)
        } else {
            said.uid.clone()
        };
        let mut text = String::from(BEGIN);
        text.push_str(&self.main.write(&uid, &self.lines, context, &mut losses)?);
        for one in &self.changed {
            text.push_str(&one.write(&uid, &[], context, &mut losses)?);
        }
        text.push_str(CLOSE);
        let mut calendar = Calendar::read(text.as_bytes()).map_err(|_| Refusal::NotReadWhole)?;
        let [series] = calendar.series.as_mut_slice() else {
            return Err(Refusal::NotReadWhole);
        };
        let mut stay = self.unplaced;
        for key in &self.off {
            if !self.leave_out(series, *key, context.own)? {
                stay += 1;
            }
        }
        if series.events().count() != 1 + self.changed.len() {
            return Err(Refusal::NotReadWhole);
        }
        if stay > 0 {
            losses.add(SaveLoss::CalledOff(stay));
        }
        Ok(SavedEvent {
            calendar,
            title: said.title.as_str().to_owned(),
            losses: losses.0.into_iter().collect(),
        })
    }

    /// Leaves one time out of the file. `false` when that cannot be written.
    fn leave_out(
        &self,
        series: &mut Series,
        key: OccurrenceKey,
        own: &TimeZone,
    ) -> Result<bool, Refusal> {
        let id = times::instance(key).ok_or(Refusal::NotReadWhole)?;
        // Without a rule only the first time is in the file, and that one is always found.
        if series.leave_out(id, own) || rule_lines(&self.lines).next().is_none() {
            return Ok(true);
        }
        // The rule has no such time, or it is one my-mail can't read and another program can.
        let start = &self.main.start;
        let time = original(key, start, own);
        // A day in a series with hours, or the other way round, means something else to each program.
        let time = time.filter(|time| time.is_day() == start.is_day());
        Ok(time.is_some_and(|time| series.leave_out_time(&time)))
    }
}

/// Writes many of them.
pub(super) fn write_all(
    all: impl IntoIterator<Item = Whole>,
    unreadable: usize,
    context: &Context<'_>,
) -> SavedEvents {
    let mut saved = SavedEvents {
        events: Vec::new(),
        unreadable,
    };
    for one in all {
        match one.write(context) {
            Ok(event) => saved.events.push(event),
            Err(error) => {
                tracing::debug!(%error, "an event could not be written as a file");
                saved.unreadable += 1;
            }
        }
    }
    saved
}
