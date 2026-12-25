//! What "this one and all later ones" is at every provider: what is lost by it, in the same words everywhere, and what the
//! user wished when nothing is left before the cut. The cut itself is in each provider's own `cut.rs`.

use jiff::tz::TimeZone;
use my_mail_ical::{CalendarTime, CannotCut, Series};
use my_mail_model::{
    Answer, CutLosses, CutPart, Day, EventKind, EventRecord, EventWish, Invited, LinkLoss,
    LostAnswer, LostChange, OccurrenceKey, Online, Reminders, RepeatEnd, address_key,
};

use super::error::Refusal;
use super::times;

/// The name what is agreed to is stored under, and its form.
pub(super) const CUT: &str = "calendar cut";
const DAY: i64 = 86_400_000;

/// Everybody invited but whoever holds the meeting.
pub(super) fn guests(event: &EventRecord) -> impl Iterator<Item = &Invited> {
    let organizer = event.organizer.as_ref().map(|who| who.address.key());
    let people = event.people.iter();
    people.filter(move |person| Some(person.who.address.key()) != organizer)
}

/// Whoever answered the series.
pub(super) fn answers(series: &EventRecord) -> Vec<LostAnswer> {
    guests(series)
        .filter(|person| person.answer != Answer::None || !person.note.is_empty())
        .map(|person| LostAnswer {
            who: person.who.clone(),
            answer: person.answer,
            note: person.note.clone(),
            guests: 0,
        })
        .collect()
}

/// What an occurrence has of its own. A server that says it differs is believed also when it does not say in what.
pub(super) fn change(
    series: &EventRecord,
    one: &EventRecord,
    day: Day,
    key: OccurrenceKey,
) -> LostChange {
    let mut parts = Vec::new();
    let mut other = Vec::new();
    let mut part = |differs: bool, part: CutPart| {
        if differs {
            parts.push(part);
        }
    };
    let by = days_between(times::first_day(&series.time), day);
    part(series.title != one.title, CutPart::Title);
    let texts = series.description.as_ref().zip(one.description.as_ref());
    let says_other = texts.is_some_and(|(usual, own)| usual != own);
    part(says_other, CutPart::Description);
    part(series.place != one.place, CutPart::Place);
    let usual = times::moved(&series.time, by);
    part(usual.as_ref() != Some(&one.time), CutPart::Time);
    let of_series = |who: &Invited| {
        guests(series).find(|known| known.who.address.key() == who.who.address.key())
    };
    let invited: Vec<_> = guests(one)
        .filter(|who| of_series(who).is_none())
        .map(|who| who.who.clone())
        .collect();
    let has_others = !invited.is_empty()
        || guests(series).count() != guests(one).count()
        || guests(one).any(|who| of_series(who).is_some_and(|known| known.kind != who.kind));
    part(has_others, CutPart::People);
    let answers = guests(one)
        .filter(|who| who.answer != of_series(who).map_or(Answer::None, |known| known.answer))
        .count();
    part(answers > 0, CutPart::Answers);
    let link = |event: &EventRecord| match &event.online {
        Online::Link { url, .. } => Some(url.clone()),
        Online::No | Online::Pending => None,
    };
    part(link(series) != link(one), CutPart::Online);
    let minutes = |reminders: &Reminders| reminders.shown(&[]);
    for (differs, name) in [
        (series.show_as != one.show_as, "showAs"),
        (series.privacy != one.privacy, "sensitivity"),
        (series.categories != one.categories, "categories"),
        (
            minutes(&series.reminders) != minutes(&one.reminders),
            "reminderMinutesBeforeStart",
        ),
        (series.has_files != one.has_files, "attachments"),
    ] {
        if differs {
            other.push(name.to_owned());
        }
    }
    if !other.is_empty() || parts.is_empty() {
        parts.push(CutPart::Other);
    }
    LostChange {
        key,
        parts,
        invited,
        answers,
        other,
    }
}

/// Whether an occurrence is another one than its series says, in anything but what people answered.
pub(super) fn is_apart(series: &EventRecord, one: &EventRecord) -> bool {
    let EventKind::Occurrence { key, .. } = &one.kind else {
        return true;
    };
    let Some(day) = day_of(series, *key) else {
        return true;
    };
    let lost = change(series, one, day, *key);
    lost.parts.iter().any(|part| match part {
        CutPart::Answers => false,
        CutPart::Other => !lost.other.is_empty(),
        _ => true,
    })
}

/// The day an occurrence was to be on, on the clock of its series.
pub(super) fn day_of(series: &EventRecord, key: OccurrenceKey) -> Option<Day> {
    let first = times::first_day(&series.time);
    let by = match (key, series.moments) {
        (OccurrenceKey::Day(day), _) => days_between(first, day),
        (OccurrenceKey::Utc(at), Some((start, _))) => {
            // To the nearest day: the clocks can have been changed between the two.
            let apart = at.as_utc().unix_millis() - start.unix_millis();
            (apart + DAY / 2).div_euclid(DAY)
        }
        (OccurrenceKey::Utc(at) | OccurrenceKey::Floating(at), _) => days_between(first, at.day()),
    };
    Day::from_epoch_days(i64::from(first.epoch_days()) + by)
}

/// What the user has to agree to, given what they wish: whoever is not invited any more is not asked again, and a link that
/// is not wanted is not lost.
pub(super) fn asked_about(losses: &CutLosses, wish: Option<&EventWish>) -> CutLosses {
    let Some(wish) = wish else {
        // What is deleted is not lost.
        return CutLosses::default();
    };
    let mut losses = losses.clone();
    if let Some(people) = &wish.people {
        losses.answers.retain(|lost| {
            let is_them = |who: &my_mail_model::Invitee| {
                address_key(lost.who.address.as_str()) == address_key(who.address.as_str())
            };
            people.iter().any(is_them)
        });
    }
    if wish.online == Some(false)
        || (wish.online == Some(true) && matches!(losses.online, Some(LinkLoss::None(_))))
    {
        losses.online = None;
    }
    losses
}

/// The answers that came since those the user knew of.
pub(super) fn new_answers(now: Vec<LostAnswer>, known: &[LostAnswer]) -> Vec<LostAnswer> {
    now.into_iter()
        .filter(|answer| !known.contains(answer))
        .collect()
}

pub(super) fn days_between(from: Day, to: Day) -> i64 {
    i64::from(to.epoch_days()) - i64::from(from.epoch_days())
}

/// Where an occurrence stands in a series of a file or of Google's.
pub(super) enum Standing {
    /// Something is before it.
    Later,
    /// Nothing is: the occurrence is on the first day, and the series begins on the second.
    First(Day, Day),
    /// There is no such occurrence.
    NoSuch,
}

pub(super) fn standing(
    series: &Series,
    key: OccurrenceKey,
    own: &TimeZone,
) -> Result<Standing, Refusal> {
    let id = times::instance(key).ok_or(Refusal::Kept)?;
    match series.clone().try_end_before(id, own) {
        Ok(()) => Ok(Standing::Later),
        Err(CannotCut::NoSuchOccurrence) => Ok(Standing::NoSuch),
        Err(CannotCut::IsTheFirst) => {
            let start = series.master().and_then(my_mail_ical::Event::start);
            let start = start.ok_or(Refusal::Kept)?;
            // By where the series has it, and not to where it was moved.
            let day = match key {
                OccurrenceKey::Day(day) => day,
                OccurrenceKey::Floating(at) => at.day(),
                OccurrenceKey::Utc(at) => {
                    let at = times::from_model(at.as_utc()).ok_or(Refusal::Kept)?;
                    let zone = match &start {
                        CalendarTime::Utc(_) => TimeZone::UTC,
                        _ => series.zones().find(start.zone().unwrap_or_default(), own).0,
                    };
                    times::day(zone.to_datetime(at).date()).ok_or(Refusal::Kept)?
                }
            };
            let first = times::day(start.date()).ok_or(Refusal::Kept)?;
            Ok(Standing::First(day, first))
        }
        Err(_) => Err(Refusal::Unsupported(my_mail_model::EventField::Repeats)),
    }
}

/// A wish for an occurrence and all later ones when nothing is before it, as one for the whole series: what was meant for
/// the occurrence of `day` is said of the first one, of `first`.
pub(super) fn whole(wish: &EventWish, day: Day, first: Day) -> Result<Box<EventWish>, Refusal> {
    let mut wish = Box::new(wish.clone());
    let by = days_between(day, first);
    if by != 0 {
        let is_counted =
            matches!(&wish.repeats, Some(Some(rule)) if matches!(rule.ends, RepeatEnd::After(_)));
        if is_counted {
            // It counts from another occurrence.
            return Err(Refusal::Unsupported(my_mail_model::EventField::Repeats));
        }
        wish.time = match &wish.time {
            Some(time) => Some(times::moved(time, by).ok_or(times::NO_TIME)?),
            None => None,
        };
    }
    Ok(wish)
}

/// Puts what is wished in its place, when it is.
pub(super) fn set<T: Clone>(place: &mut T, wished: Option<&T>) {
    if let Some(wished) = wished {
        place.clone_from(wished);
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{AttendeeKind, ClaimedAddress, Invitee, Mailbox};

    use super::*;

    #[test]
    fn whoever_is_still_invited_is_asked_again_however_the_address_is_written() {
        let answer = |address: &str| LostAnswer {
            who: Mailbox {
                name: "Lena".into(),
                address: ClaimedAddress::new(address),
            },
            answer: Answer::Accepted,
            note: String::new(),
            guests: 0,
        };
        let losses = CutLosses {
            answers: vec![
                answer("lena@m\u{fc}nchen.example"),
                answer("\u{212a}im@example.com"),
            ],
            ..CutLosses::default()
        };
        let invited = |addresses: &[&str]| EventWish {
            people: Some(
                addresses
                    .iter()
                    .map(|address| Invitee {
                        address: address.parse().unwrap(),
                        name: String::new(),
                        kind: AttendeeKind::Required,
                    })
                    .collect(),
            ),
            ..EventWish::default()
        };
        let asked = |addresses: &[&str]| {
            let left = asked_about(&losses, Some(&invited(addresses)));
            left.answers.len()
        };
        assert_eq!(asked(&["Lena@xn--mnchen-3ya.example"]), 1);
        assert_eq!(asked(&["lena@munchen.example", "kim@example.com"]), 0);
        assert_eq!(
            asked(&["LENA@m\u{fc}nchen.example", "\u{212a}im@example.com"]),
            2
        );
    }
}
