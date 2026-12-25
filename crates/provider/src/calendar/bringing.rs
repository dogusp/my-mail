//! An event out of a file, made one of the user's own in a new calendar: what is made of it, and what of it does not come along.
//!
//! **Nobody hears of it.** Guests stay guests only where the server tells nobody when it is asked not to; everywhere else, and in meetings
//! that somebody else holds, their names stand in the description. The calls are made with
//! [`Telling::Nobody`](my_mail_model::Telling::Nobody) in any case.

use jiff::tz::TimeZone;
use my_mail_ical::{Address, Event, Series};
use my_mail_model::{
    CalendarAbilities, CalendarHabits, Changeable, Description, EventDraft, EventField, EventKind,
    EventRecord, EventWish, Invitations, Invitee, Kept, OccurrenceKey, Online, RemoteId, Repeats,
    ShortMonths, ShowAs,
};

use super::copying::{self, Target};
use super::dav::Reader;
use super::dav::moving::{lengths, other};
use super::error::Refusal;
use super::moving::{Look, cut_texts};
use super::{cut, remote_id, times};

/// What has no word here and means nothing to the user: how programs find an event again.
const TECHNICAL: [&str; 4] = ["PRIORITY", "RELATED-TO", "REQUEST-STATUS", "URL"];

/// The calendar it goes into, and who brings it.
#[derive(Debug, Clone, Copy)]
pub struct BroughtInto<'a> {
    /// What the account's calendars can do.
    pub can: &'a CalendarAbilities,
    /// What they do in their own way.
    pub habits: CalendarHabits,
    /// The addresses of the user in that account.
    pub addresses: &'a [Address],
    /// Where the user is.
    pub zone: &'a TimeZone,
}

/// What of an event does not come along, or not as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventLoss {
    /// Its time is that of a zone that is only guessed.
    Zone,
    /// A file in it, with its name when it has one.
    File(Option<String>),
    /// How the description looks.
    Look,
    /// It repeats in a way that has no word here: the first time comes in, and those that differ.
    Repeats,
    /// Something else that it says.
    Details,
}

/// An event as it is to be made. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct BroughtEvent {
    /// What is made.
    pub draft: Box<EventDraft>,
    /// The occurrences that do not take place.
    pub off: Vec<OccurrenceKey>,
    /// Those that differ, and in what.
    pub apart: Vec<(OccurrenceKey, EventWish)>,
}

impl std::fmt::Debug for BroughtEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BroughtEvent")
            .field("off", &self.off.len())
            .field("apart", &self.apart.len())
            .finish_non_exhaustive()
    }
}

/// Whether an event can have guests without anybody hearing of it. Where not, the guests of what is brought in are named in the description.
#[must_use]
pub const fn can_be_quiet(can: &CalendarAbilities) -> bool {
    match can.invitations {
        Invitations::ByMail => true,
        Invitations::ByServer => can.telling_is_a_choice,
        Invitations::Unknown | Invitations::Undecided => false,
    }
}

/// What the events of `series` are to be, normally one, and what of them is lost, each thing once. Nothing comes out of one that was called
/// off.
///
/// # Errors
///
/// [`Refusal`] when an event has no time that can be read.
pub fn bring_event(
    series: &Series,
    into: &BroughtInto<'_>,
) -> Result<(Vec<BroughtEvent>, Vec<EventLoss>), Refusal> {
    // Its name in the file is of no use in another calendar; the reader wants one.
    let id = remote_id("brought").ok_or(Refusal::Kept)?;
    let mut bringing = Bringing::new(series, into, &id);
    let looks = bringing.looks()?;
    let mut brought = Vec::new();
    for look in looks {
        brought.push(bringing.make(&look)?);
    }
    Ok((brought, bringing.losses))
}

struct Bringing<'a> {
    series: &'a Series,
    into: &'a BroughtInto<'a>,
    id: &'a RemoteId,
    target: Target,
    /// What the description ends with, a line for each.
    tail: Vec<String>,
    losses: Vec<EventLoss>,
}

impl<'a> Bringing<'a> {
    fn new(series: &'a Series, into: &'a BroughtInto<'a>, id: &'a RemoteId) -> Self {
        Self {
            series,
            into,
            id,
            target: Target {
                can: into.can.clone(),
                habits: into.habits,
                calendar: None,
            },
            tail: Vec::new(),
            losses: Vec::new(),
        }
    }

    fn lose(&mut self, loss: EventLoss) {
        if !self.losses.contains(&loss) {
            self.losses.push(loss);
        }
    }

    fn is_user(&self, address: &Address) -> bool {
        address.email().is_some() && self.into.addresses.iter().any(|own| own.is_same(address))
    }

    /// Whether the guests can stay guests without anybody hearing of it.
    fn keeps_guests(&self) -> bool {
        let is_quiet = can_be_quiet(self.into.can);
        let is_held = |event: &Event| {
            let holder = event.organizer();
            holder.is_some_and(|holder| self.is_user(&holder.address))
        };
        is_quiet && self.series.events().all(is_held)
    }

    /// A line for the end of the description, unless it says that already.
    fn add_line(&mut self, line: String) {
        let is_said = self.tail.contains(&line)
            || self.series.events().any(|event| {
                event.description().contains(&line) || event.location().contains(&line)
            });
        if !line.is_empty() && !is_said {
            self.tail.push(line);
        }
    }

    fn lines(&mut self, keeps_guests: bool) {
        let series = self.series;
        for event in series.events() {
            let links = event.meeting_links().into_iter();
            for link in links.filter(|link| link.url.scheme() == "https") {
                self.add_line(link.url.to_string());
            }
            for url in event.url().into_iter().filter(|url| is_page(url)) {
                self.add_line(url.trim().to_owned());
            }
            for file in event.attachments() {
                match file.link().filter(|link| is_page(link)) {
                    Some(link) => self.add_line(link.to_owned()),
                    None => self.lose(EventLoss::File(file.name())),
                }
            }
            let holder = event.organizer().map(|who| (who.name, who.address));
            let guests = event.attendees().into_iter();
            let guests = guests
                .map(|who| (who.name, who.address))
                .filter(|(_, address)| !keeps_guests || address.email().is_none());
            for (name, address) in holder.into_iter().chain(guests) {
                if !self.is_user(&address) {
                    self.add_line(person(&name, address.email().as_deref()));
                }
            }
        }
    }

    /// What is to be made: the series as a whole, or one by one what of it can be said.
    fn looks(&mut self) -> Result<Vec<Look>, Refusal> {
        let keeps_guests = self.keeps_guests();
        self.lines(keeps_guests);
        let reader = Reader {
            id: self.id,
            series: self.series,
            version: None,
            is_whole: true,
            me: self.into.addresses,
            own: self.into.zone,
        };
        let master = self.series.master();
        let read = |event| {
            let record = reader.event(event);
            record.ok_or(Refusal::Invalid("an event without a time"))
        };
        let main = master.map(read).transpose()?;
        let changed = self.series.changed().iter().map(read);
        let changed = changed.collect::<Result<Vec<_>, _>>()?;
        let off = master.map(|master| master.repeats().except);
        let off = off.iter().flatten();
        let off: Vec<OccurrenceKey> = off
            .filter_map(|time| self.series.id_of(time, self.into.zone))
            .filter_map(times::key)
            .collect();
        if main
            .iter()
            .chain(&changed)
            .any(|event| event.zone_is_guessed)
        {
            self.lose(EventLoss::Zone);
        }
        let names = other(self.series);
        let is_told = |name: &String| !name.starts_with("X-") && !TECHNICAL.contains(&&**name);
        if names.iter().any(is_told) {
            self.lose(EventLoss::Details);
        }
        for field in cut_texts(self.series.events().map(lengths)) {
            self.lose(loss_of(field));
        }
        let Some(main) = main else {
            return Ok(singles(changed));
        };
        if main.is_cancelled {
            return Ok(Vec::new());
        }
        if can_repeat(&main) {
            if keeps_guests && changed.iter().any(|one| has_others(&main, one)) {
                self.lose(EventLoss::Details);
            }
            return Ok(vec![look(main, changed, off)]);
        }
        self.lose(EventLoss::Repeats);
        let first = self.first(&main);
        let is_said_apart = off
            .iter()
            .copied()
            .chain(changed.iter().filter_map(EventRecord::key));
        let is_first_there = is_said_apart.into_iter().all(|key| Some(key) != first);
        let main = is_first_there.then_some(main);
        Ok(singles(main.into_iter().chain(changed)))
    }

    /// The name of the first time of a series.
    fn first(&self, main: &EventRecord) -> Option<OccurrenceKey> {
        let start = self.series.master().and_then(Event::start);
        let first = start.and_then(|start| self.series.id_of(&start, self.into.zone));
        first
            .and_then(times::key)
            .filter(|_| matches!(main.kind, EventKind::Series(_)))
    }

    fn make(&mut self, look: &Look) -> Result<BroughtEvent, Refusal> {
        let guests = if self.keeps_guests() {
            self.guests(look)
        } else {
            Vec::new()
        };
        let mut plain = Look {
            event: alone(&look.event),
            kept: look.kept.clone(),
            changed: look.changed.iter().map(alone).collect(),
            off: look.off.clone(),
            files: Vec::new(),
            other: Vec::new(),
            cut: Vec::new(),
            news: Vec::new(),
            is_as_seen: true,
            is_ordinary: true,
        };
        plain.changed.sort_by_key(EventRecord::key);
        // A file means what the standard says: a month without the day is passed over.
        let months = ShortMonths::None;
        let (copy, losses) = copying::copy(&plain, &[], months, &self.target, self.into.zone)?;
        for field in losses.fields {
            // A clock nobody named is that of whoever looks at it, as before.
            if field != EventField::Time {
                self.lose(loss_of(field));
            }
        }
        let is_more_lost = |lost: &my_mail_model::LostChange| !lost.parts.is_empty();
        if losses.event.changed.iter().any(is_more_lost) || !losses.event.other.is_empty() {
            self.lose(EventLoss::Details);
        }
        let (mut draft, mut apart) = (copy.draft, copy.apart);
        let tail = self.tail.as_slice();
        let said = draft.says.description.take();
        draft.says.description = Some(with_lines(
            said.unwrap_or_else(|| Description::Plain(String::new())),
            tail,
        ));
        for (_, wish) in &mut apart {
            if let Some(said) = wish.description.take() {
                wish.description = Some(with_lines(said, tail));
            }
        }
        if !guests.is_empty() {
            draft.says.people = Some(guests);
        }
        Ok(BroughtEvent {
            draft,
            off: copy.off,
            apart,
        })
    }

    fn guests(&mut self, look: &Look) -> Vec<Invitee> {
        let mut guests: Vec<Invitee> = Vec::new();
        let mut lines = Vec::new();
        for guest in cut::guests(&look.event) {
            let (name, address) = (guest.who.name.as_str(), guest.who.address.as_str());
            match address.parse() {
                Ok(address) => guests.push(Invitee {
                    address,
                    name: name.to_owned(),
                    kind: guest.kind,
                }),
                Err(_) => lines.push(person(name, Some(address))),
            }
        }
        for line in lines {
            self.add_line(line);
        }
        guests
    }
}

const fn loss_of(field: EventField) -> EventLoss {
    match field {
        EventField::Description => EventLoss::Look,
        _ => EventLoss::Details,
    }
}

fn is_page(link: &str) -> bool {
    let link = link.trim();
    let scheme = link.split_once("://").map(|(scheme, _)| scheme);
    scheme.is_some_and(|scheme| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    }) && !link.contains(char::is_whitespace)
}

/// Somebody, as a line of the description.
fn person(name: &str, address: Option<&str>) -> String {
    // Several lines would look like several people.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match address {
        Some(address) if name.is_empty() || name.eq_ignore_ascii_case(address) => {
            address.to_owned()
        }
        Some(address) => format!("{name} <{address}>"),
        None => name,
    }
}

/// Whether somebody is at one time of a series who is not at the others.
fn has_others(main: &EventRecord, one: &EventRecord) -> bool {
    let is_there = |who: &my_mail_model::Invited| {
        let mut all = main.people.iter();
        all.any(|known| known.who.address.key() == who.who.address.key())
    };
    !one.people.iter().all(is_there)
}

fn look(event: EventRecord, changed: Vec<EventRecord>, off: Vec<OccurrenceKey>) -> Look {
    Look {
        event,
        kept: Kept::new(String::new()),
        changed,
        off,
        files: Vec::new(),
        other: Vec::new(),
        cut: Vec::new(),
        news: Vec::new(),
        is_as_seen: true,
        is_ordinary: true,
    }
}

/// Events that have nothing to do with one another any more.
fn singles(events: impl IntoIterator<Item = EventRecord>) -> Vec<Look> {
    let there = events.into_iter().filter(|event| !event.is_cancelled);
    there
        .map(|event| {
            let kind = EventKind::Single;
            look(EventRecord { kind, ..event }, Vec::new(), Vec::new())
        })
        .collect()
}

/// An event with nobody in it and without what is said elsewhere: its link and its files.
fn alone(event: &EventRecord) -> EventRecord {
    let show_as = match event.show_as {
        ShowAs::Busy if event.is_tentative => ShowAs::Tentative,
        said => said,
    };
    EventRecord {
        organizer: None,
        is_own: true,
        people: Vec::new(),
        unread_people: 0,
        answer: None,
        wants_answer: false,
        online: Online::No,
        has_files: false,
        is_tentative: false,
        changeable: Changeable::All,
        show_as,
        ..event.clone()
    }
}

/// A description with lines behind it.
fn with_lines(said: Description, lines: &[String]) -> Description {
    if lines.is_empty() {
        return said;
    }
    match said {
        Description::Plain(text) => {
            let text = text.trim_end();
            let lines = lines.join("\n");
            Description::Plain(if text.is_empty() {
                lines
            } else {
                format!("{text}\n\n{lines}")
            })
        }
        Description::Html(html) => {
            let lines: Vec<String> = lines.iter().map(|line| escaped(line)).collect();
            let lines = format!("<p>{}</p>", lines.join("<br>"));
            // What stands behind the end of a page is shown all the same, but not everybody's reader knows.
            let end = ["</body", "</html"]
                .iter()
                .filter_map(|end| html.to_ascii_lowercase().rfind(end))
                .min();
            let (before, after) = html.split_at(end.unwrap_or(html.len()));
            Description::Html(format!("{before}{lines}{after}"))
        }
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
#[path = "bringing_tests.rs"]
mod tests;

/// Whether an account can keep it going as the file says.
fn can_repeat(main: &EventRecord) -> bool {
    match &main.kind {
        EventKind::Series(Repeats::By(rule)) => rule.check(times::first_day(&main.time)).is_ok(),
        EventKind::Series(Repeats::OwnWay(_)) => false,
        EventKind::Single | EventKind::Occurrence { .. } => true,
    }
}
