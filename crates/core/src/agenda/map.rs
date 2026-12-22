//! From Microsoft Graph's events to what the store keeps, and how series repeat.

use my_mail_graph as graph;
use my_mail_graph::{AgendaItem, CalendarDate, EventKind, MeetingTime, ResponseState};
use my_mail_model::{ClaimedAddress, Day, DisplayName, Mailbox};
use my_mail_store::{CalendarAnswer, CalendarEntry, CalendarFacts, CalendarPerson, CalendarTime};

use super::join;
use super::view::{MonthDay, RepeatPattern};

/// An event as it is kept; `None` when its days are outside the years a calendar has.
pub(super) fn entry(item: &AgendaItem) -> Option<CalendarEntry> {
    let event = &item.event;
    let join_link = join::find(
        event.join_link.as_ref(),
        [event.location.as_str(), item.preview.as_str()],
    );
    Some(CalendarEntry {
        server_id: event.id.as_str().parse().ok()?,
        series: event
            .series_id
            .as_ref()
            .and_then(|id| id.as_str().parse().ok()),
        uid: event.ical_uid.clone(),
        title: event.subject.clone(),
        time: time(&event.time)?,
        location: event.location.clone(),
        join_link: join_link.map(String::from),
        web_link: event.web_link.as_ref().map(ToString::to_string),
        preview: item.preview.clone(),
        organiser: event.organizer.as_ref().map(mailbox),
        people: item
            .people
            .iter()
            .map(|person| CalendarPerson {
                mailbox: mailbox(&person.mailbox),
                answer: answer(person.response),
                optional: person.optional,
            })
            .collect(),
        answer: if event.is_organizer {
            CalendarAnswer::Organiser
        } else {
            answer(event.response)
        },
        facts: CalendarFacts {
            cancelled: event.is_cancelled,
            busy: event.takes_time(),
            private: item.is_private,
            repeats: event.series_id.is_some() || event.kind != EventKind::Single,
        },
    })
}

fn mailbox(mailbox: &graph::Mailbox) -> Mailbox {
    Mailbox {
        name: DisplayName::new(&mailbox.name),
        address: ClaimedAddress::new(&mailbox.address),
    }
}

fn answer(response: ResponseState) -> CalendarAnswer {
    match response {
        ResponseState::None => CalendarAnswer::None,
        ResponseState::Organizer => CalendarAnswer::Organiser,
        ResponseState::Accepted => CalendarAnswer::Accepted,
        ResponseState::Tentative => CalendarAnswer::Tentative,
        ResponseState::Declined => CalendarAnswer::Declined,
    }
}

fn time(time: &MeetingTime) -> Option<CalendarTime> {
    Some(match time {
        MeetingTime::Timed(span) => CalendarTime::Timed {
            start: span.start(),
            end: span.end(),
        },
        MeetingTime::AllDay { first, until } => CalendarTime::AllDay {
            first: day(*first)?,
            until: day(*until)?,
        },
    })
}

fn day(date: CalendarDate) -> Option<Day> {
    let (year, month, day) = date.year_month_day();
    Day::new(
        year.try_into().ok()?,
        month.try_into().ok()?,
        day.try_into().ok()?,
    )
}

/// How a series repeats that has `pattern` every `every` days, weeks, months or years.
pub(super) fn repeats(pattern: &graph::RecurrencePattern, every: u32) -> RepeatPattern {
    use graph::RecurrencePattern as Pattern;
    match pattern {
        Pattern::Daily => RepeatPattern::Daily { every },
        Pattern::Weekly { days } => RepeatPattern::Weekly {
            every,
            days: weekdays(days),
        },
        Pattern::MonthlyOnDay { day } => RepeatPattern::Monthly {
            every,
            on: MonthDay::Number(*day),
        },
        Pattern::MonthlyOnWeekday { week, days } => RepeatPattern::Monthly {
            every,
            on: weekday(*week, days),
        },
        Pattern::YearlyOnDay { month, day } => RepeatPattern::Yearly {
            every,
            month: *month,
            on: MonthDay::Number(*day),
        },
        Pattern::YearlyOnWeekday { month, week, days } => RepeatPattern::Yearly {
            every,
            month: *month,
            on: weekday(*week, days),
        },
    }
}

fn weekday(week: graph::WeekOfMonth, days: &[graph::Weekday]) -> MonthDay {
    MonthDay::Weekday {
        week: match week {
            graph::WeekOfMonth::First => 1,
            graph::WeekOfMonth::Second => 2,
            graph::WeekOfMonth::Third => 3,
            graph::WeekOfMonth::Fourth => 4,
            graph::WeekOfMonth::Last => 5,
        },
        days: weekdays(days),
    }
}

/// The days from Monday on, which is where my-mail's weeks are counted from ([`Day::weekday`]).
fn weekdays(days: &[graph::Weekday]) -> Vec<u8> {
    let mut days: Vec<u8> = days
        .iter()
        .map(|day| match day {
            graph::Weekday::Monday => 0,
            graph::Weekday::Tuesday => 1,
            graph::Weekday::Wednesday => 2,
            graph::Weekday::Thursday => 3,
            graph::Weekday::Friday => 4,
            graph::Weekday::Saturday => 5,
            graph::Weekday::Sunday => 6,
        })
        .collect();
    days.sort_unstable();
    days
}
