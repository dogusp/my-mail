//! What an event is to be in another calendar, and what of it does not come along: from what is shown, as the two servers
//! have nothing else in common.

use jiff::tz::TimeZone;
use my_mail_model::{
    CalendarAbilities, CalendarHabits, CalendarRecord, Changeable, Clock, CutLosses, CutPart,
    Description, EventDraft, EventField, EventKind, EventRecord, EventTime, EventWish, Invitee,
    LinkLoss, LostChange, MoveLosses, OccurrenceKey, Online, Privacy, Reminder, Reminders,
    RepeatOn, Repeats, ShortMonths, ShowAs,
};
use my_mail_sanitize::{Policy, sanitize};
use serde::{Deserialize, Serialize};

use super::error::Refusal;
use super::moving::{Look, name_of};
use super::{cut, times};

/// What is made there.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Copy {
    /// The event without its people.
    pub(super) draft: Box<EventDraft>,
    /// Whoever is invited once the rest is there.
    pub(super) people: Vec<Invitee>,
    /// The occurrences that differ, and in what.
    pub(super) apart: Vec<(OccurrenceKey, EventWish)>,
    /// Those that do not take place.
    pub(super) off: Vec<OccurrenceKey>,
}

/// Where an event goes.
pub(super) struct Target {
    pub(super) can: CalendarAbilities,
    pub(super) habits: CalendarHabits,
    /// `None` for a colleague's, which is in no list.
    pub(super) calendar: Option<CalendarRecord>,
}

/// What is said there, one part at a time, and what cannot be.
struct Words<'a> {
    target: &'a Target,
    own: &'a TimeZone,
    lost: Vec<EventField>,
}

impl Words<'_> {
    fn lose(&mut self, field: EventField) {
        if !self.lost.contains(&field) {
            self.lost.push(field);
        }
    }

    fn description(&mut self, said: &Description) -> Description {
        match said {
            Description::Html(html) if !self.target.habits.rich_text => {
                if !is_only_text(html) {
                    self.lose(EventField::Description);
                }
                // Guests get it as words: what is hidden in it must not become readable.
                let words = sanitize(html, &Policy::default()).text_that_is_seen(usize::MAX);
                if words.is_none() {
                    self.lose(EventField::Description);
                }
                Description::Plain(words.unwrap_or_default())
            }
            said => said.clone(),
        }
    }

    /// A clock nobody named is the user's own there.
    fn time(&mut self, said: &EventTime) -> EventTime {
        let mut time = said.clone();
        if let EventTime::Timed { start, end } = &mut time {
            for (_, clock) in [start, end] {
                if *clock == Clock::Floating {
                    *clock =
                        name_of(self.own).map_or(Clock::Utc, |name| Clock::Zone(name.to_owned()));
                    self.lose(EventField::Time);
                }
            }
        }
        time
    }

    fn show_as(&mut self, said: ShowAs) -> Option<ShowAs> {
        let is_known = self.target.can.show_as.contains(&said);
        if !is_known {
            self.lose(EventField::ShowAs);
        }
        is_known.then_some(said)
    }

    fn privacy(&mut self, said: Privacy) -> Option<Privacy> {
        if said == Privacy::Normal {
            return None;
        }
        if !self.target.can.private {
            self.lose(EventField::Privacy);
        }
        self.target.can.private.then_some(said)
    }

    /// The reminder on the screen. Any other has no word that all three have.
    fn reminder(&mut self, said: &Reminders, usual: &[Reminder]) -> Option<u32> {
        let shown = said.shown(usual);
        if said.all(usual).len() > usize::from(shown.is_some()) {
            self.lose(EventField::Reminder);
        }
        shown
    }

    fn repeats(
        &mut self,
        said: &Repeats,
        short_months: ShortMonths,
    ) -> Result<my_mail_model::RepeatRule, Refusal> {
        let Repeats::By(rule) = said else {
            return Err(Refusal::Unsupported(EventField::Repeats));
        };
        let is_late = matches!(rule.on, RepeatOn::MonthDay(29..) | RepeatOn::YearDay(2, 29));
        if is_late && short_months != self.target.habits.short_months {
            self.lose(EventField::Repeats);
        }
        Ok(*rule)
    }
}

/// Whether HTML says nothing that its text does not: Outlook wraps every plain text in some.
pub(super) fn is_only_text(html: &str) -> bool {
    const PLAIN: [&str; 9] = [
        "html", "head", "meta", "body", "div", "p", "br", "span", "!doctype",
    ];
    html.match_indices('<').all(|(at, _)| {
        let rest = html[at + 1..].trim_start_matches('/');
        let is_end = |letter: char| !letter.is_ascii_alphanumeric() && letter != '!';
        let name = rest.split(is_end).next().unwrap_or_default();
        let tag = rest.split('>').next().unwrap_or_default();
        let is_plain = !tag.to_ascii_lowercase().contains("style=");
        name.is_empty() || is_plain && PLAIN.iter().any(|known| name.eq_ignore_ascii_case(known))
    })
}

/// What single occurrences of a series are to be in a calendar like the one it is in.
pub(super) fn apart(
    look: &Look,
    target: &Target,
    own: &TimeZone,
) -> Result<Vec<(OccurrenceKey, EventWish)>, Refusal> {
    let mut words = Words {
        target,
        own,
        lost: Vec::new(),
    };
    let mut apart = Vec::new();
    for one in &look.changed {
        let key = one.key().ok_or(Refusal::Kept)?;
        let (wish, _) = differs(&look.event, one, key, &[], &mut words)?;
        if !wish.is_empty() {
            apart.push((key, wish));
        }
    }
    Ok(apart)
}

/// The name an occurrence has there: one of a clock nobody named has a moment once the clock is the user's.
fn key_there(key: OccurrenceKey, own: &TimeZone) -> Result<OccurrenceKey, Refusal> {
    match key {
        OccurrenceKey::Floating(_) => times::begins(key, own)
            .and_then(|at| OccurrenceKey::at(times::to_model(at)))
            .ok_or(times::NO_TIME),
        key => Ok(key),
    }
}

/// Whether an event can be made elsewhere at all. Every field of it is named once, with what becomes of it: one that comes to
/// the model has to find its place here before this compiles, and in the table of the tests before they pass.
fn can_be_made(look: &Look) -> Result<(), Refusal> {
    let EventRecord {
        kind,
        is_own,
        unread_people,
        is_cancelled,
        changeable,
        // Said anew there, or named as lost, in `copy`.
        title: _,
        description: _,
        place: _,
        time: _,
        zone_is_guessed: _,
        people: _,
        show_as: _,
        privacy: _,
        categories: _,
        reminders: _,
        online: _,
        has_files: _,
        is_tentative: _,
        // They follow from the rest.
        moments: _,
        // The user, there as here.
        organizer: _,
        // Of this copy of it alone: the new one has its own.
        id: _,
        version: _,
        uid: _,
        // Of what somebody else holds, which is not moved.
        answer: _,
        wants_answer: _,
        takes_proposals: _,
    } = &look.event;
    if matches!(kind, EventKind::Occurrence { .. }) {
        return Err(Refusal::Invalid("one occurrence cannot be moved alone"));
    }
    if !is_own {
        return Err(Refusal::NotYours);
    }
    if *changeable != Changeable::All || !look.is_ordinary || *unread_people > 0 {
        return Err(Refusal::NotReadWhole);
    }
    if *is_cancelled {
        return Err(Refusal::Invalid("a meeting that was called off"));
    }
    Ok(())
}

/// What an event is to be there, and what is lost. `usual` are the reminders of the calendar it is in.
pub(super) fn copy(
    look: &Look,
    usual: &[Reminder],
    short_months: ShortMonths,
    target: &Target,
    own: &TimeZone,
) -> Result<(Copy, MoveLosses), Refusal> {
    let event = &look.event;
    can_be_made(look)?;
    let mut words = Words {
        target,
        own,
        lost: look.cut.clone(),
    };
    let time = words.time(&event.time);
    if event.zone_is_guessed {
        words.lose(EventField::Time);
    }
    let description = event.description.as_ref().ok_or(Refusal::NotReadWhole)?;
    let categories = if event.categories.is_empty() {
        None
    } else if target.can.categories {
        Some(event.categories.clone())
    } else {
        words.lose(EventField::Categories);
        None
    };
    let (online, link) = joined(event, target);
    let says = EventWish {
        title: Some(event.title.as_str().to_owned()),
        description: Some(words.description(description)),
        place: Some(event.place.as_str().to_owned()),
        repeats: match &event.kind {
            EventKind::Series(repeats) => Some(Some(words.repeats(repeats, short_months)?)),
            EventKind::Single | EventKind::Occurrence { .. } => None,
        },
        show_as: words.show_as(event.show_as),
        privacy: words.privacy(event.privacy),
        categories,
        reminder: Some(words.reminder(&event.reminders, usual)),
        online,
        ..EventWish::default()
    };
    times::check(&time, true, own)?;
    let people = invitees(event)?;
    let mut losses = CutLosses {
        answers: cut::answers(event),
        online: link,
        files: look.files.clone(),
        other: look.other.clone(),
        ..CutLosses::default()
    };
    if event.has_files && look.files.is_empty() {
        losses.other.push("attachments".to_owned());
    }
    if event.is_tentative || look.changed.iter().any(|one| one.is_tentative) {
        losses.other.push("status".to_owned());
    }
    let mut off = look.off.clone();
    let mut apart = Vec::new();
    for one in &look.changed {
        let key = one.key().ok_or(Refusal::Kept)?;
        if one.is_cancelled {
            off.push(key);
            continue;
        }
        let (wish, lost) = if people.is_empty() {
            differs(event, one, key, usual, &mut words)?
        } else {
            // People would hear of each of them.
            (EventWish::default(), Some(lost_change(event, one, key)))
        };
        if !wish.is_empty() {
            apart.push((key_there(key, own)?, wish));
        }
        losses.changed.extend(lost);
    }
    losses.changed.sort_by_key(|lost| lost.key);
    let off = off.into_iter().map(|key| key_there(key, own));
    let copy = Copy {
        draft: Box::new(EventDraft { time, says }),
        people,
        apart,
        off: off.collect::<Result<_, _>>()?,
    };
    let fields = words.lost;
    let event = losses;
    Ok((copy, MoveLosses { event, fields }))
}

fn invitees(event: &EventRecord) -> Result<Vec<Invitee>, Refusal> {
    cut::guests(event)
        .map(|person| {
            Ok(Invitee {
                // Somebody would be missing.
                address: person
                    .who
                    .address
                    .as_str()
                    .parse()
                    .map_err(|_| Refusal::NotReadWhole)?,
                name: person.who.name.as_str().to_owned(),
                kind: person.kind,
            })
        })
        .collect()
}

/// Whether it is held online there, and what becomes of the link. One that is written in the event comes along with the words.
fn joined(event: &EventRecord, target: &Target) -> (Option<bool>, Option<LinkLoss>) {
    let service = match &event.online {
        Online::No => return (None, None),
        Online::Pending => None,
        Online::Link { url, service } => {
            let words = event.description.as_ref().map_or("", Description::as_str);
            if event.place.as_str().contains(url.as_str()) || words.contains(url.as_str()) {
                return (None, None);
            }
            *service
        }
    };
    let made = target
        .calendar
        .as_ref()
        .and_then(|calendar| calendar.makes_links);
    match made {
        Some(service) => (Some(true), Some(LinkLoss::Another(service))),
        None => (None, Some(LinkLoss::None(service))),
    }
}

fn lost_change(series: &EventRecord, one: &EventRecord, key: OccurrenceKey) -> LostChange {
    // Without a day of its own its time differs, which is said then.
    let day = cut::day_of(series, key).unwrap_or_else(|| times::first_day(&series.time));
    cut::change(series, one, day, key)
}

/// What one occurrence has of its own, as a wish; and what of that is lost.
fn differs(
    series: &EventRecord,
    one: &EventRecord,
    key: OccurrenceKey,
    usual: &[Reminder],
    words: &mut Words<'_>,
) -> Result<(EventWish, Option<LostChange>), Refusal> {
    let mut lost = lost_change(series, one, key);
    let has = |part: CutPart| lost.parts.contains(&part);
    let said = one.description.as_ref();
    let mut wish = EventWish {
        title: has(CutPart::Title).then(|| one.title.as_str().to_owned()),
        place: has(CutPart::Place).then(|| one.place.as_str().to_owned()),
        time: has(CutPart::Time).then(|| words.time(&one.time)),
        ..EventWish::default()
    };
    if has(CutPart::Description) {
        wish.description = Some(words.description(said.ok_or(Refusal::NotReadWhole)?));
    }
    let mut other = Vec::new();
    for name in std::mem::take(&mut lost.other) {
        match name.as_str() {
            "showAs" => wish.show_as = words.show_as(one.show_as),
            "categories" if words.target.can.categories => {
                wish.categories = Some(one.categories.clone());
            }
            "reminderMinutesBeforeStart" => {
                wish.reminder = Some(words.reminder(&one.reminders, usual));
            }
            _ => other.push(name),
        }
    }
    lost.other = other;
    lost.parts
        .retain(|part| matches!(part, CutPart::People | CutPart::Answers | CutPart::Online));
    if !lost.other.is_empty() {
        lost.parts.push(CutPart::Other);
    }
    let is_lost = !lost.parts.is_empty();
    Ok((wish, is_lost.then_some(lost)))
}

#[cfg(test)]
#[path = "copying_tests.rs"]
mod tests;
