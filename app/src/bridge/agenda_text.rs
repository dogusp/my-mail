//! The words of the agenda, a meeting's details and the next-meeting card (DESIGN §3.15, §6). Titles,
//! places and names are what others wrote; the core has cleaned them for one line.

use my_mail_core::{
    AsOf, CalendarAnswer, CalendarTime, Countdown, Day, MonthDay, Participant, Place,
    RepeatPattern, Repeats, Timestamp,
};

use super::message_text::letters;
use super::reading_view::Cell;
use super::when::Calendar;

/// The roles of the people of a meeting.
pub(crate) const PEOPLE: &[&str] = &["name", "initials", "answer", "answerText", "spokenName"];

/// The most people listed; the rest are counted.
const MAX_PEOPLE: usize = 100;

/// An event's title, or what stands for it.
pub(crate) fn title(title: &str, private: bool) -> String {
    match title {
        "" if private => "Private event".to_owned(),
        "" => "(No title)".to_owned(),
        title => title.to_owned(),
    }
}

/// "Room 4 and online".
pub(crate) fn place(place: &Place) -> String {
    room_or_online(&place.room, place.online.is_some())
}

/// The same where it is only known that it is online, not with which service.
pub(crate) fn room_or_online(room: &str, is_online: bool) -> String {
    match (room, is_online) {
        ("", false) => String::new(),
        ("", true) => "Online".to_owned(),
        (room, false) => room.to_owned(),
        (room, true) => format!("{room} and online"),
    }
}

/// The same with the service: "Online, Microsoft Teams".
pub(crate) fn place_in_full(at: &Place) -> String {
    match at.online {
        Some(service) => format!("{}, {}", place(at), service.name()),
        None => place(at),
    }
}

/// "Online · not answered yet".
pub(crate) fn place_and_answer(at: &Place, answer: CalendarAnswer) -> String {
    let place = place(at);
    match (answer, place.is_empty()) {
        (CalendarAnswer::None, true) => "Not answered yet".to_owned(),
        (CalendarAnswer::None, false) => format!("{place} · not answered yet"),
        _ => place,
    }
}

/// "Overlaps with Supplier call and 2 more", by the title of the first and the number of the others.
pub(crate) fn overlaps(first: Option<&str>, more: usize) -> String {
    let Some(first) = first else {
        return String::new();
    };
    let first = if first.is_empty() {
        "another meeting"
    } else {
        first
    };
    match more {
        0 => format!("Overlaps with {first}"),
        more => format!("Overlaps with {first} and {more} more"),
    }
}

/// "Today", "Tomorrow", or `other`.
pub(crate) fn near(ahead: i64) -> Option<&'static str> {
    match ahead {
        0 => Some("Today"),
        1 => Some("Tomorrow"),
        _ => None,
    }
}

/// How many days `day` is after today.
fn ahead(day: Day, today: Option<Day>) -> Option<i64> {
    Some(i64::from(day.epoch_days()) - i64::from(today?.epoch_days()))
}

/// The heading of a day: "Today", "Tomorrow", "Thursday". The one a week from today has the same
/// weekday as today, so it has its date.
pub(crate) fn heading(day: Day, ahead: u8, calendar: &Calendar) -> String {
    match near(i64::from(ahead)) {
        Some(near) => near.to_owned(),
        None if ahead < 7 => Calendar::weekday(day).to_owned(),
        None => calendar.date(day),
    }
}

/// "The next meeting is tomorrow at 09:30."
pub(crate) fn upcoming(start: Timestamp, ahead: u8, calendar: &Calendar) -> String {
    let time = calendar.time_of_day(start);
    let day = match (ahead, calendar.day_of(start)) {
        (0, _) | (_, None) => "today".to_owned(),
        (1, _) => "tomorrow".to_owned(),
        (_, Some(day)) => format!("on {}", heading(day, ahead, calendar)),
    };
    format!("The next meeting is {day} at {time}.")
}

/// The two times of a row on `day`. A meeting that began on an earlier day has "until" for its start;
/// one that ends later than the next day has the day it ends on.
pub(crate) fn times(
    (start, end): (Timestamp, Timestamp),
    day: Day,
    from_earlier: bool,
    calendar: &Calendar,
) -> (String, String) {
    let from = if from_earlier {
        "until".to_owned()
    } else {
        calendar.time_of_day(start)
    };
    let last = calendar.day_of(end).and_then(|last| ahead(last, Some(day)));
    let to = match (last, calendar.day_of(end)) {
        (Some(days), Some(last)) if days > 1 => Calendar::weekday(last).chars().take(3).collect(),
        _ => calendar.time_of_day(end),
    };
    (from, to)
}

/// "10:00–10:15".
pub(crate) fn span(start: Timestamp, end: Timestamp, calendar: &Calendar) -> String {
    format!(
        "{}–{}",
        calendar.time_of_day(start),
        calendar.time_of_day(end)
    )
}

/// "in 12 min"; empty when the times say it all.
fn countdown(countdown: Countdown) -> String {
    match countdown {
        Countdown::StartsIn(minutes) => format!("in {minutes} min"),
        Countdown::StartsAt => String::new(),
        Countdown::EndsIn(minutes) => format!("ends in {minutes} min"),
        Countdown::EndsAt => "now".to_owned(),
        Countdown::Over => "over".to_owned(),
    }
}

/// "Today, 10:00–10:15 · in 12 min".
pub(crate) fn when(
    time: CalendarTime,
    left: Option<Countdown>,
    today: Option<Day>,
    calendar: &Calendar,
) -> String {
    let day = |day: Day| {
        ahead(day, today)
            .and_then(near)
            .map_or_else(|| calendar.date(day), str::to_owned)
    };
    let when = match time {
        CalendarTime::AllDay { first, until } => {
            let last = until.plus(-1).max(first);
            if last == first {
                format!("{}, all day", day(first))
            } else {
                format!("{} – {}", day(first), day(last))
            }
        }
        CalendarTime::Timed { start, end } => {
            match (calendar.day_of(start), calendar.day_of(end)) {
                (Some(first), Some(last)) if first != last => format!(
                    "{}, {} – {}, {}",
                    day(first),
                    calendar.time_of_day(start),
                    day(last),
                    calendar.time_of_day(end)
                ),
                (Some(first), _) => format!("{}, {}", day(first), span(start, end, calendar)),
                (None, _) => span(start, end, calendar),
            }
        }
    };
    match left.map(countdown).filter(|left| !left.is_empty()) {
        Some(left) => format!("{when} · {left}"),
        None => when,
    }
}

/// "Next · in 12 min", "Now · ends in 9 min".
pub(crate) fn headline(
    left: Countdown,
    (start, end): (Timestamp, Timestamp),
    calendar: &Calendar,
) -> String {
    match left {
        Countdown::StartsIn(_) => format!("Next · {}", countdown(left)),
        Countdown::StartsAt => format!("Next · {}", calendar.time_of_day(start)),
        Countdown::EndsIn(_) => format!("Now · {}", countdown(left)),
        Countdown::EndsAt => format!("Now · until {}", calendar.time_of_day(end)),
        Countdown::Over => "Over".to_owned(),
    }
}

/// "As of 08:30, you're offline".
pub(crate) fn age(as_of: AsOf, calendar: &Calendar) -> String {
    let today = calendar.today();
    let read = match (calendar.day_of(as_of.read_at), today) {
        (Some(day), Some(today)) if day < today => {
            let moment = calendar.moment(as_of.read_at);
            match moment.strip_prefix("Yesterday") {
                Some(time) => format!("yesterday{time}"),
                None => moment,
            }
        }
        _ => calendar.time_of_day(as_of.read_at),
    };
    let reason = if as_of.offline {
        ", you're offline"
    } else {
        ""
    };
    format!("As of {read}{reason}")
}

/// "Every weekday"; empty for what does not repeat.
pub(crate) fn repeats(repeats: &Repeats, calendar: &Calendar) -> String {
    let every = |every: u32, one: &str, many: &str| match every {
        0 | 1 => format!("Every {one}"),
        every => format!("Every {every} {many}"),
    };
    match repeats {
        Repeats::No => String::new(),
        Repeats::Yes => "Repeats".to_owned(),
        Repeats::Pattern(RepeatPattern::Daily { every: days }) => every(*days, "day", "days"),
        Repeats::Pattern(RepeatPattern::Weekly { every: weeks, days }) => {
            let days = weekdays(days);
            if days.is_empty() {
                every(*weeks, "week", "weeks")
            } else if *weeks <= 1 {
                format!("Every {days}")
            } else {
                format!("Every {weeks} weeks on {days}")
            }
        }
        Repeats::Pattern(RepeatPattern::Monthly { every: months, on }) => {
            let on = match on {
                MonthDay::Number(day) => format!("the {}", ordinal(*day)),
                MonthDay::Weekday { week, days } => the_weekday(*week, days),
            };
            format!("{} on {on}", every(*months, "month", "months"))
        }
        Repeats::Pattern(RepeatPattern::Yearly {
            every: years,
            month,
            on,
        }) => {
            let on = match on {
                MonthDay::Number(day) => calendar.day_of_the_year(*month, *day),
                MonthDay::Weekday { week, days } => {
                    format!(
                        "{} of {}",
                        the_weekday(*week, days),
                        Calendar::month(*month)
                    )
                }
            };
            format!("{} on {on}", every(*years, "year", "years"))
        }
    }
}

/// "weekday", "Monday, Wednesday and Friday".
fn weekdays(days: &[u8]) -> String {
    match days {
        [0, 1, 2, 3, 4] => return "weekday".to_owned(),
        [0, 1, 2, 3, 4, 5, 6] => return "day".to_owned(),
        _ => {}
    }
    let names: Vec<&str> = days
        .iter()
        .map(|day| Calendar::day_of_the_week(*day))
        .filter(|name| !name.is_empty())
        .collect();
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_owned(),
        Some((last, before)) => format!("{} and {last}", before.join(", ")),
    }
}

/// "the first Monday", "the last weekday".
fn the_weekday(week: u8, days: &[u8]) -> String {
    let which = match week {
        1 => "first",
        2 => "second",
        3 => "third",
        4 => "fourth",
        _ => "last",
    };
    let days = match days {
        [5, 6] => "weekend day".to_owned(),
        days => weekdays(days),
    };
    format!("the {which} {days}")
}

/// "1st", "12th", "23rd".
pub(crate) fn ordinal(day: u8) -> String {
    let ending = match (day / 10, day % 10) {
        (1, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{day}{ending}")
}

fn name(who: &Participant) -> String {
    match who.mailbox.label() {
        _ if who.you => "You".to_owned(),
        "" => "(Unknown)".to_owned(),
        label => label.to_owned(),
    }
}

/// "Mara Lindqvist invited 4 people"; empty when nobody else is in it.
pub(crate) fn invited(people: &[Participant]) -> String {
    let organiser = people
        .iter()
        .find(|person| person.answer == Some(CalendarAnswer::Organiser));
    let count = people.len() - usize::from(organiser.is_some());
    let guests = match count {
        0 => return String::new(),
        1 => "1 person".to_owned(),
        count => format!("{count} people"),
    };
    match organiser {
        Some(organiser) => format!("{} invited {guests}", name(organiser)),
        None if count == 1 => format!("{guests} is invited"),
        None => format!("{guests} are invited"),
    }
}

/// The rows of the people, with [`PEOPLE`]'s roles.
pub(crate) fn people(people: &[Participant]) -> Vec<Vec<Cell>> {
    let mut rows: Vec<Vec<Cell>> = people
        .iter()
        .take(MAX_PEOPLE)
        .map(|person| {
            let (answer, words) = match person.answer {
                None => ("", ""),
                Some(CalendarAnswer::Organiser) => ("organiser", "Organiser"),
                Some(CalendarAnswer::Accepted) => ("accepted", "Accepted"),
                Some(CalendarAnswer::Tentative) => ("tentative", "Maybe"),
                Some(CalendarAnswer::Declined) => ("declined", "Declined"),
                Some(CalendarAnswer::None) => ("none", "No answer yet"),
            };
            let name = name(person);
            let spoken = if words.is_empty() {
                name.clone()
            } else {
                format!("{name}, {words}")
            };
            vec![
                name.into(),
                letters(&person.mailbox).into(),
                answer.into(),
                words.into(),
                spoken.into(),
            ]
        })
        .collect();
    let more = people.len().saturating_sub(MAX_PEOPLE);
    if more > 0 {
        let more = format!("{more} more");
        rows.push(vec![
            more.clone().into(),
            "".into(),
            "".into(),
            "".into(),
            more.into(),
        ]);
    }
    rows
}

/// A line of parts for screen readers: without those that are empty, and with a pause for each dot.
pub(crate) fn spoken<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(", ").replace(" · ", ", ")
}

#[cfg(test)]
mod tests {
    use my_mail_core::MeetingService;

    use super::*;
    use crate::bridge::message_text::tests::who;
    use crate::bridge::when::tests::{NOW, american, calendar};

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    fn at(after: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + after)
    }

    fn today() -> Day {
        calendar(NOW).today().expect("today")
    }

    fn somewhere(room: &str, online: bool) -> Place {
        Place {
            room: room.to_owned(),
            online: online.then_some(MeetingService::Teams),
        }
    }

    #[test]
    fn a_title_that_says_nothing_has_words() {
        assert_eq!(title("Stand-up", true), "Stand-up");
        assert_eq!(title("", true), "Private event");
        assert_eq!(title("", false), "(No title)");
    }

    #[test]
    fn places() {
        for (room, online, short, full, open) in [
            ("", false, "", "", "Not answered yet"),
            (
                "",
                true,
                "Online",
                "Online, Microsoft Teams",
                "Online · not answered yet",
            ),
            (
                "Room 4",
                false,
                "Room 4",
                "Room 4",
                "Room 4 · not answered yet",
            ),
            (
                "Room 4",
                true,
                "Room 4 and online",
                "Room 4 and online, Microsoft Teams",
                "Room 4 and online · not answered yet",
            ),
        ] {
            let at = somewhere(room, online);
            assert_eq!(place(&at), short);
            assert_eq!(place_in_full(&at), full);
            assert_eq!(place_and_answer(&at, CalendarAnswer::None), open);
            assert_eq!(place_and_answer(&at, CalendarAnswer::Tentative), short);
        }
    }

    #[test]
    fn overlaps_name_the_first() {
        assert_eq!(overlaps(None, 0), "");
        assert_eq!(
            overlaps(Some("Supplier call"), 0),
            "Overlaps with Supplier call"
        );
        assert_eq!(overlaps(Some("A"), 2), "Overlaps with A and 2 more");
        assert_eq!(overlaps(Some(""), 0), "Overlaps with another meeting");
    }

    #[test]
    fn days_are_named_as_near_as_they_are() {
        let calendar = calendar(NOW);
        for (ahead, name) in [
            (0, "Today"),
            (1, "Tomorrow"),
            (2, "Saturday"),
            (6, "Wednesday"),
            // A Thursday, as today is.
            (7, "Thursday 24 December"),
        ] {
            let day = today().plus(i32::from(ahead));
            assert_eq!(heading(day, ahead, &calendar), name);
        }
        for (after, ahead, words) in [
            (2 * HOUR, 0, "The next meeting is today at 12:00."),
            (DAY - HOUR, 1, "The next meeting is tomorrow at 09:00."),
            (4 * DAY, 4, "The next meeting is on Monday at 10:00."),
            (
                7 * DAY,
                7,
                "The next meeting is on Thursday 24 December at 10:00.",
            ),
        ] {
            assert_eq!(upcoming(at(after), ahead, &calendar), words);
        }
    }

    #[test]
    fn the_times_of_a_row() {
        let calendar = calendar(NOW);
        let row = |start: i64, end: i64, on: i32, earlier| {
            let (from, to) = times((at(start), at(end)), today().plus(on), earlier, &calendar);
            format!("{from} {to}")
        };
        assert_eq!(row(0, HOUR, 0, false), "10:00 11:00");
        // Over midnight: the end alone is clear.
        assert_eq!(row(12 * HOUR, 16 * HOUR, 0, false), "22:00 02:00");
        assert_eq!(row(12 * HOUR, 16 * HOUR, 1, true), "until 02:00");
        // Over several days.
        assert_eq!(row(0, 3 * DAY, 0, false), "10:00 Sun");
        assert_eq!(row(0, 3 * DAY, 3, true), "until 10:00");
    }

    #[test]
    fn when_a_meeting_is() {
        let calendar = calendar(NOW);
        let timed = |start: i64, end: i64, left| {
            let time = CalendarTime::Timed {
                start: at(start),
                end: at(end),
            };
            when(time, left, Some(today()), &calendar)
        };
        let quarter = 15 * MINUTE;
        for (left, words) in [
            (
                Some(Countdown::StartsIn(12)),
                "Today, 10:00–10:15 · in 12 min",
            ),
            (Some(Countdown::StartsAt), "Today, 10:00–10:15"),
            (
                Some(Countdown::EndsIn(9)),
                "Today, 10:00–10:15 · ends in 9 min",
            ),
            (Some(Countdown::EndsAt), "Today, 10:00–10:15 · now"),
            (Some(Countdown::Over), "Today, 10:00–10:15 · over"),
            (None, "Today, 10:00–10:15"),
        ] {
            assert_eq!(timed(0, quarter, left), words);
        }
        assert_eq!(timed(DAY, DAY + quarter, None), "Tomorrow, 10:00–10:15");
        assert_eq!(
            timed(2 * DAY, 2 * DAY + quarter, None),
            "Saturday 19 December, 10:00–10:15"
        );
        assert_eq!(
            timed(12 * HOUR, 16 * HOUR, None),
            "Today, 22:00 – Tomorrow, 02:00"
        );
        let whole = |first: i32, until: i32, today| {
            let time = CalendarTime::AllDay {
                first: self::today().plus(first),
                until: self::today().plus(until),
            };
            when(time, None, today, &calendar)
        };
        assert_eq!(whole(0, 1, Some(today())), "Today, all day");
        assert_eq!(whole(0, 1, None), "Thursday 17 December, all day");
        assert_eq!(whole(0, 0, Some(today())), "Today, all day");
        assert_eq!(whole(-3, 2, Some(today())), "Monday 14 December – Tomorrow");
        assert_eq!(whole(-3, 1, Some(today())), "Monday 14 December – Today");
    }

    #[test]
    fn the_card_s_headline_and_age() {
        let (here, us) = (calendar(NOW), american(NOW));
        let span = (at(0), at(2 * HOUR));
        for (left, words) in [
            (Countdown::StartsIn(1), "Next · in 1 min"),
            (Countdown::StartsAt, "Next · 10:00"),
            (Countdown::EndsIn(9), "Now · ends in 9 min"),
            (Countdown::EndsAt, "Now · until 12:00"),
            (Countdown::Over, "Over"),
        ] {
            assert_eq!(headline(left, span, &here), words);
        }
        assert_eq!(headline(Countdown::StartsAt, span, &us), "Next · 10:00 AM");
        let old = |back: i64, offline| {
            let read_at = at(-back);
            age(AsOf { read_at, offline }, &here)
        };
        assert_eq!(old(90 * MINUTE, true), "As of 08:30, you're offline");
        assert_eq!(old(90 * MINUTE, false), "As of 08:30");
        assert_eq!(old(DAY, true), "As of yesterday 10:00, you're offline");
        assert_eq!(old(3 * DAY, true), "As of Monday 10:00, you're offline");
        // A clock that was set back.
        assert_eq!(old(-DAY, false), "As of 10:00");
    }

    #[test]
    fn how_a_series_repeats() {
        let (here, us) = (calendar(NOW), american(NOW));
        let weekly = |every, days: &[u8]| RepeatPattern::Weekly {
            every,
            days: days.to_vec(),
        };
        let number = |day| MonthDay::Number(day);
        let weekday = |week, days: &[u8]| MonthDay::Weekday {
            week,
            days: days.to_vec(),
        };
        for (pattern, words) in [
            (RepeatPattern::Daily { every: 1 }, "Every day"),
            (RepeatPattern::Daily { every: 3 }, "Every 3 days"),
            (weekly(1, &[0, 1, 2, 3, 4]), "Every weekday"),
            (weekly(1, &[0, 1, 2, 3, 4, 5, 6]), "Every day"),
            (weekly(1, &[1]), "Every Tuesday"),
            (weekly(1, &[0, 2, 4]), "Every Monday, Wednesday and Friday"),
            (weekly(2, &[1, 3]), "Every 2 weeks on Tuesday and Thursday"),
            (weekly(2, &[]), "Every 2 weeks"),
            (weekly(1, &[9]), "Every week"),
            (
                RepeatPattern::Monthly {
                    every: 1,
                    on: number(1),
                },
                "Every month on the 1st",
            ),
            (
                RepeatPattern::Monthly {
                    every: 3,
                    on: weekday(5, &[4]),
                },
                "Every 3 months on the last Friday",
            ),
            (
                RepeatPattern::Monthly {
                    every: 1,
                    on: weekday(1, &[5, 6]),
                },
                "Every month on the first weekend day",
            ),
            (
                RepeatPattern::Yearly {
                    every: 1,
                    month: 12,
                    on: number(5),
                },
                "Every year on 5 December",
            ),
            (
                RepeatPattern::Yearly {
                    every: 2,
                    month: 6,
                    on: weekday(2, &[0]),
                },
                "Every 2 years on the second Monday of June",
            ),
        ] {
            assert_eq!(repeats(&Repeats::Pattern(pattern), &here), words);
        }
        assert_eq!(repeats(&Repeats::No, &here), "");
        assert_eq!(repeats(&Repeats::Yes, &here), "Repeats");
        let birthday = Repeats::Pattern(RepeatPattern::Yearly {
            every: 1,
            month: 12,
            on: number(5),
        });
        assert_eq!(repeats(&birthday, &us), "Every year on December 5");
        for (day, words) in [
            (2, "2nd"),
            (3, "3rd"),
            (4, "4th"),
            (11, "11th"),
            (12, "12th"),
            (13, "13th"),
            (21, "21st"),
            (22, "22nd"),
            (23, "23rd"),
            (30, "30th"),
            (31, "31st"),
        ] {
            assert_eq!(ordinal(day), words);
        }
        assert_eq!(the_weekday(3, &[0]), "the third Monday");
        assert_eq!(the_weekday(4, &[0, 1, 2, 3, 4]), "the fourth weekday");
    }

    fn person(name: &str, you: bool, answer: Option<CalendarAnswer>) -> Participant {
        Participant {
            mailbox: who(name, "someone@example.com"),
            you,
            optional: false,
            answer,
        }
    }

    #[test]
    fn who_invited_whom() {
        let mara = person("Mara Lindqvist", false, Some(CalendarAnswer::Organiser));
        let you = person("Alex Morgan", true, Some(CalendarAnswer::Accepted));
        let tom = person("Tom Becker", false, None);
        assert_eq!(invited(&[]), "");
        assert_eq!(invited(std::slice::from_ref(&mara)), "");
        assert_eq!(
            invited(&[mara.clone(), you.clone()]),
            "Mara Lindqvist invited 1 person"
        );
        assert_eq!(
            invited(&[mara, you.clone(), tom.clone()]),
            "Mara Lindqvist invited 2 people"
        );
        let own = person("Alex Morgan", true, Some(CalendarAnswer::Organiser));
        assert_eq!(invited(&[own, tom.clone()]), "You invited 1 person");
        assert_eq!(invited(std::slice::from_ref(&tom)), "1 person is invited");
        assert_eq!(invited(&[you, tom]), "2 people are invited");
    }

    #[test]
    fn the_people_and_their_answers() {
        let rows = people(&[
            person("Mara Lindqvist", false, Some(CalendarAnswer::Organiser)),
            person("Alex Morgan", true, Some(CalendarAnswer::Accepted)),
            person("Lena Fischer", false, Some(CalendarAnswer::Tentative)),
            person("Tom Becker", false, Some(CalendarAnswer::Declined)),
            person("Sam Lee", false, Some(CalendarAnswer::None)),
            person("Priya Raman", false, None),
        ]);
        let row = |cells: [&str; 5]| cells.map(Cell::from).to_vec();
        assert_eq!(
            rows,
            [
                row([
                    "Mara Lindqvist",
                    "ML",
                    "organiser",
                    "Organiser",
                    "Mara Lindqvist, Organiser",
                ]),
                row(["You", "AM", "accepted", "Accepted", "You, Accepted"]),
                row([
                    "Lena Fischer",
                    "LF",
                    "tentative",
                    "Maybe",
                    "Lena Fischer, Maybe",
                ]),
                row([
                    "Tom Becker",
                    "TB",
                    "declined",
                    "Declined",
                    "Tom Becker, Declined",
                ]),
                row([
                    "Sam Lee",
                    "SL",
                    "none",
                    "No answer yet",
                    "Sam Lee, No answer yet"
                ]),
                row(["Priya Raman", "PR", "", "", "Priya Raman"]),
            ]
        );
        let many = vec![person("Tom Becker", false, None); 114];
        let rows = people(&many);
        assert_eq!(rows.len(), 101);
        assert_eq!(rows[100], row(["14 more", "", "", "", "14 more"]));
        assert_eq!(people(&many[..100]).len(), 100);
    }

    #[test]
    fn what_is_said_has_no_dots_and_no_gaps() {
        assert_eq!(
            spoken(["Next · in 12 min", "", "Stand-up"]),
            "Next, in 12 min, Stand-up"
        );
    }
}
