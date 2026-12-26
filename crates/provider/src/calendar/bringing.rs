//! An event out of a file, made one of the user's own in a new calendar: what is made of it, and what of it does not come along.
//!
//! **Nobody hears of it.** Guests stay guests only where the server tells nobody when it is asked not to; everywhere else, and in meetings
//! that somebody else holds, their names stand in the description. The calls are made with
//! [`Telling::Nobody`](my_mail_model::Telling::Nobody) in any case.
//!
//! **An event of a file can say anything, and as much of it as a file may hold**: a million guests, or a million files. What the description
//! ends with has a size ([`Ending`]), so many files are named and the others counted, and nothing here is gone through once for each of
//! something else.

use std::collections::HashSet;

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

/// So many people of an event are named in the description, and then how many more there are; and so many links.
const MOST_PEOPLE: usize = 300;
const MOST_LINKS: usize = 100;

/// The most bytes of what a description ends with, before anything is written as HTML.
const MOST_ENDING: usize = 64 * 1024;

/// The same for all descriptions of an event together: each changed time can have one of its own.
const MOST_ENDINGS: usize = 4 * 1024 * 1024;

/// So much of what an event says is looked through to see whether it names somebody already, and so often.
const MOST_SAID: usize = 256 * 1024;
/// Of the places alone, which come first: a long description hides none of what stands there.
const MOST_SAID_OF_PLACES: usize = 64 * 1024;
const MOST_LOOKS: usize = 2000;

/// So many files that are missing are named. The others are counted.
const MOST_FILES: usize = 100;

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
    /// So many more files, when there are too many to name them all.
    MoreFiles(u64),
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
    if bringing.more_files > 0 {
        bringing.lose(EventLoss::MoreFiles(bringing.more_files));
    }
    Ok((brought, bringing.losses))
}

/// What the description of an event ends with, a line for each: links, and people who are no guests.
struct Ending {
    lines: Vec<String>,
    /// How long they are together.
    bytes: usize,
    /// Every line there was, also those that found no room.
    known: HashSet<String>,
    /// The beginning of what the event says itself.
    said: String,
    looks: usize,
    people: usize,
    links: usize,
    /// People who are not named any more.
    more: u64,
}

impl Ending {
    fn new(series: &Series) -> Self {
        let mut said = String::new();
        let mut say = |text: &str, most: usize| {
            let room = most.saturating_sub(said.len());
            if room > 0 {
                said.push_str(&text[..text.floor_char_boundary(room)]);
                said.push('\n');
            }
            room > 0
        };
        for event in series.events() {
            if !say(&event.location(), MOST_SAID_OF_PLACES) {
                break;
            }
        }
        for event in series.events() {
            if !say(&event.description(), MOST_SAID) {
                break;
            }
        }
        Self {
            lines: Vec::new(),
            bytes: 0,
            known: HashSet::new(),
            said,
            looks: 0,
            people: 0,
            links: 0,
            more: 0,
        }
    }

    /// Whether there is something to say, and nothing says it yet.
    fn is_new(&mut self, line: &str) -> bool {
        if line.is_empty() || self.known.contains(line) {
            return false;
        }
        self.known.insert(line.to_owned());
        self.looks += 1;
        self.looks > MOST_LOOKS || !self.said.contains(line)
    }

    fn push(&mut self, line: String) -> bool {
        let has_room = self.bytes + line.len() < MOST_ENDING;
        if has_room {
            self.bytes += line.len() + 1;
            self.lines.push(line);
        }
        has_room
    }

    /// A link on a line of its own. `false` when there is no room for it.
    fn link(&mut self, link: &str) -> bool {
        if !self.is_new(link) {
            return true;
        }
        self.links += 1;
        self.links <= MOST_LINKS && self.push(link.to_owned())
    }

    /// Somebody on a line of their own. `false` when there is no room for them: then they are counted.
    fn person(&mut self, line: String) -> bool {
        if !self.is_new(&line) {
            return true;
        }
        let is_named = self.people < MOST_PEOPLE && self.push(line);
        if is_named {
            self.people += 1;
        } else {
            self.more += 1;
        }
        is_named
    }

    /// All lines, with how many people are not named at the end.
    fn lines(&self) -> Vec<String> {
        let more = match self.more {
            0 => None,
            1 => Some("and 1 more person".to_owned()),
            more => Some(format!("and {} more people", grouped(more))),
        };
        self.lines.iter().cloned().chain(more).collect()
    }
}

struct Bringing<'a> {
    series: &'a Series,
    into: &'a BroughtInto<'a>,
    id: &'a RemoteId,
    target: Target,
    keeps_guests: bool,
    ending: Ending,
    /// How long what all descriptions end with may still be.
    room: usize,
    /// Files that are missing, by their names, and how many are not among the losses by name.
    files: HashSet<String>,
    more_files: u64,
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
            keeps_guests: keeps_guests(series, into),
            ending: Ending::new(series),
            room: MOST_ENDINGS,
            files: HashSet::new(),
            more_files: 0,
            losses: Vec::new(),
        }
    }

    /// Notes a loss once. Files with a name go through [`lose_file`](Self::lose_file), so there are never many to look through.
    fn lose(&mut self, loss: EventLoss) {
        if !self.losses.contains(&loss) {
            self.losses.push(loss);
        }
    }

    fn lose_file(&mut self, name: Option<String>) {
        let Some(name) = name else {
            self.lose(EventLoss::File(None));
            return;
        };
        if self.files.contains(&name) {
            return;
        }
        if self.files.len() < MOST_FILES {
            self.losses.push(EventLoss::File(Some(name.clone())));
        } else {
            self.more_files += 1;
        }
        self.files.insert(name);
    }

    /// A line for the end of the description, unless it says that already.
    fn add_link(&mut self, link: &str) {
        if !self.ending.link(link) {
            self.lose(EventLoss::Details);
        }
    }

    /// The same for somebody.
    fn add_person(&mut self, name: &str, address: Option<&str>) {
        if !self.ending.person(person(name, address)) {
            self.lose(EventLoss::Details);
        }
    }

    fn lines(&mut self) {
        let series = self.series;
        for event in series.events() {
            let links = event.meeting_links().into_iter();
            for link in links.filter(|link| link.url.scheme() == "https") {
                self.add_link(link.url.as_str());
            }
            for url in event.url().into_iter().filter(|url| is_page(url)) {
                self.add_link(url.trim());
            }
            for file in event.attachments() {
                match file.link().filter(|link| is_page(link)) {
                    Some(link) => self.add_link(link),
                    None => self.lose_file(file.name()),
                }
            }
            let holder = event.organizer().map(|who| (who.name, who.address));
            let keeps_guests = self.keeps_guests;
            let guests = event.attendees().into_iter();
            let guests = guests
                .map(|who| (who.name, who.address))
                .filter(|(_, address)| !keeps_guests || address.email().is_none());
            for (name, address) in holder.into_iter().chain(guests) {
                if !is_user(self.into, &address) {
                    self.add_person(&name, address.email().as_deref());
                }
            }
        }
    }

    /// What is to be made: the series as a whole, or one by one what of it can be said.
    fn looks(&mut self) -> Result<Vec<Look>, Refusal> {
        self.lines();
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
            if self.keeps_guests && has_others(&main, &changed) {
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
        let guests = if self.keeps_guests {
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
        let lines = if self.room > 0 {
            self.ending.lines()
        } else {
            Vec::new()
        };
        let said = draft.says.description.take();
        let said = said.unwrap_or_else(|| Description::Plain(String::new()));
        draft.says.description = Some(self.ended(said, &lines));
        for (_, wish) in &mut apart {
            if let Some(said) = wish.description.take() {
                wish.description = Some(self.ended(said, &lines));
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

    /// A description with the lines behind it, as long as there is room for them in all of them together.
    fn ended(&mut self, said: Description, lines: &[String]) -> Description {
        let bytes = lines.iter().map(|line| line.len() + 1).sum();
        let Some(room) = self.room.checked_sub(bytes) else {
            // From here on none has them: there can be a hundred thousand more.
            self.room = 0;
            self.lose(EventLoss::Details);
            return said;
        };
        self.room = room;
        with_lines(said, lines)
    }

    fn guests(&mut self, look: &Look) -> Vec<Invitee> {
        let mut guests: Vec<Invitee> = Vec::new();
        for guest in cut::guests(&look.event) {
            let (name, address) = (guest.who.name.as_str(), guest.who.address.as_str());
            match address.parse() {
                Ok(address) => guests.push(Invitee {
                    address,
                    name: name.to_owned(),
                    kind: guest.kind,
                }),
                Err(_) => self.add_person(name, Some(address)),
            }
        }
        guests
    }
}

fn is_user(into: &BroughtInto<'_>, address: &Address) -> bool {
    address.email().is_some() && into.addresses.iter().any(|own| own.is_same(address))
}

/// Whether the guests can stay guests without anybody hearing of it.
fn keeps_guests(series: &Series, into: &BroughtInto<'_>) -> bool {
    let is_held = |event: &Event| {
        let holder = event.organizer();
        holder.is_some_and(|holder| is_user(into, &holder.address))
    };
    can_be_quiet(into.can) && series.events().all(is_held)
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

/// 1204 as "1,204".
fn grouped(number: u64) -> String {
    let (thousands, rest) = (number / 1000, number % 1000);
    if thousands == 0 {
        rest.to_string()
    } else {
        format!("{},{rest:03}", grouped(thousands))
    }
}

/// Whether somebody is at one time of a series who is not at the others.
fn has_others(main: &EventRecord, changed: &[EventRecord]) -> bool {
    let known: HashSet<_> = main
        .people
        .iter()
        .map(|who| who.who.address.key())
        .collect();
    let mut people = changed.iter().flat_map(|one| &one.people);
    people.any(|who| !known.contains(&who.who.address.key()))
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
