//! Invitations: what is kept of one, so that its card shows without a connection, and what the
//! calendar has at its time.

use jiff::civil;
use jiff::tz::TimeZone;
use my_mail_graph::{
    CalendarDate, CalendarEvent, EventKind, GraphClient, MeetingMessage, MeetingState, MeetingTime,
    ResponseState, ShowAs, TimeSpan, conflicts,
};
use my_mail_model::{Day, Timestamp};
use my_mail_store::InvitationAnswer;
use serde::{Deserialize, Serialize};

use super::view::{
    AnswerProgress, Availability, BusyTime, Invitation, InvitationState, InvitationTime, Problem,
};
use crate::mail::Mailbox;

/// A day in milliseconds, asked for on both sides of a span: Microsoft decides in UTC which meetings of
/// whole days touch it.
const DAY: i64 = 86_400_000;

/// What is kept of a meeting message, beside its body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Meeting {
    state: State,
    title: String,
    time: Option<Time>,
    repeats: bool,
    location: String,
    /// The event in the calendar, while there is one.
    pub(super) event: Option<String>,
    answer: Option<Answer>,
    /// The organiser wants an answer.
    asks_answer: bool,
    takes_proposals: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum State {
    Open,
    Cancelled,
    OutOfDate,
    NotInCalendar,
    Own,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Time {
    Timed { start: i64, end: i64 },
    Days { first: i64, until: i64 },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Answer {
    Accepted,
    Tentative,
    Declined,
}

impl From<InvitationAnswer> for Answer {
    fn from(answer: InvitationAnswer) -> Self {
        match answer {
            InvitationAnswer::Accepted => Self::Accepted,
            InvitationAnswer::Tentative => Self::Tentative,
            InvitationAnswer::Declined => Self::Declined,
        }
    }
}

impl From<Answer> for InvitationAnswer {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Accepted => Self::Accepted,
            Answer::Tentative => Self::Tentative,
            Answer::Declined => Self::Declined,
        }
    }
}

/// The answer a response of the calendar stands for.
pub(super) fn answer_of(response: ResponseState) -> Option<InvitationAnswer> {
    match response {
        ResponseState::Accepted => Some(InvitationAnswer::Accepted),
        ResponseState::Tentative => Some(InvitationAnswer::Tentative),
        ResponseState::Declined => Some(InvitationAnswer::Declined),
        ResponseState::None | ResponseState::Organizer => None,
    }
}

impl Meeting {
    /// What there is to keep of `message`; `None` for one that is no invitation and cancels nothing
    /// (somebody's answer).
    pub(super) fn of(message: &MeetingMessage, subject: &str) -> Option<Self> {
        let (state, event) = match message.state() {
            MeetingState::Open(event) => (State::Open, Some(event)),
            MeetingState::Cancelled(event) => (State::Cancelled, event),
            MeetingState::OutOfDate => (State::OutOfDate, None),
            MeetingState::NotInCalendar => (State::NotInCalendar, None),
            MeetingState::Own(event) => (State::Own, Some(event)),
            MeetingState::Notice => return None,
        };
        let title = event
            .map(|event| event.subject.as_str())
            .filter(|title| !title.is_empty())
            .unwrap_or(subject);
        Some(Self {
            state,
            title: title.to_owned(),
            time: message.time().map(|time| match time {
                MeetingTime::Timed(span) => Time::Timed {
                    start: span.start().unix_millis(),
                    end: span.end().unix_millis(),
                },
                MeetingTime::AllDay { first, until } => Time::Days {
                    first: days(first),
                    until: days(until),
                },
            }),
            repeats: event.map_or(message.event_kind, |event| event.kind) == EventKind::Series,
            location: message.location().to_owned(),
            event: event.map(|event| event.id.as_str().to_owned()),
            answer: event
                .and_then(|event| answer_of(event.response))
                .map(Answer::from),
            asks_answer: event.is_some_and(|event| event.asks.response_requested),
            takes_proposals: event.is_some_and(|event| event.asks.allows_proposals),
        })
    }

    /// What [`write`](Self::write) wrote; `None` for something else (another version's).
    pub(super) fn read(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }

    pub(super) fn write(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }

    /// The answer the calendar has.
    pub(super) fn answer(&self) -> Option<InvitationAnswer> {
        self.answer.map(InvitationAnswer::from)
    }

    /// The answer was given. Exchange takes a declined meeting out of the calendar.
    pub(super) fn answered(&mut self, answer: InvitationAnswer) {
        self.answer = Some(answer.into());
        if answer == InvitationAnswer::Declined {
            self.state = State::NotInCalendar;
            self.event = None;
        }
    }

    /// It was taken out of the calendar.
    pub(super) fn removed(&mut self) {
        self.event = None;
    }

    /// Whether an answer can be given: also one the organiser did not ask for changes the calendar, but
    /// the card offers none then.
    pub(super) fn can_answer(&self) -> bool {
        self.state == State::Open && self.asks_answer && self.event.is_some()
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.state == State::Cancelled
    }

    pub(super) fn takes_proposals(&self) -> bool {
        self.takes_proposals
    }

    /// The span to look at in the calendar: none for a meeting that is over or does not take place.
    fn span(&self, now: Timestamp) -> Option<TimeSpan> {
        if self.state != State::Open {
            return None;
        }
        let span = match self.time? {
            Time::Timed { start, end } => TimeSpan::new(moment(start), moment(end)),
            Time::Days { first, until } => TimeSpan::new(midnight(first), midnight(until)),
        }?;
        (span.end() > now).then_some(span)
    }

    /// The card.
    pub(super) fn card(
        &self,
        progress: AnswerProgress,
        pending: Option<InvitationAnswer>,
        availability: Availability,
    ) -> Invitation {
        Invitation {
            state: match self.state {
                State::Open => InvitationState::Open,
                State::Cancelled => InvitationState::Cancelled {
                    in_calendar: self.event.is_some(),
                },
                State::OutOfDate => InvitationState::OutOfDate,
                State::NotInCalendar => InvitationState::NotInCalendar,
                State::Own => InvitationState::Own,
            },
            title: self.title.clone(),
            time: self.time.and_then(|time| match time {
                Time::Timed { start, end } => Some(InvitationTime::Timed {
                    start: moment(start),
                    end: moment(end),
                }),
                Time::Days { first, until } => Some(InvitationTime::AllDay {
                    first: Day::from_epoch_days(first)?,
                    last: Day::from_epoch_days(until.saturating_sub(1).max(first))?,
                }),
            }),
            repeats: self.repeats,
            location: self.location.clone(),
            can_answer: self.can_answer() && progress != AnswerProgress::Sending,
            can_propose: self.can_answer() && self.takes_proposals,
            answer: pending.or_else(|| self.answer()),
            progress,
            availability,
        }
    }
}

fn moment(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn days(date: CalendarDate) -> i64 {
    date.utc_midnight().unix_millis().div_euclid(DAY)
}

/// The moment the day `days` after 1970-01-01 starts where the user is. A day the calendar does not
/// know starts at midnight in UTC.
fn midnight(days: i64) -> Timestamp {
    let local = || {
        let (year, month, day) = Day::from_epoch_days(days)?.date();
        let date = civil::Date::new(
            i16::try_from(year).ok()?,
            i8::try_from(month).ok()?,
            i8::try_from(day).ok()?,
        );
        let start = date.ok()?.to_zoned_datetime(TimeZone::system()).ok()?;
        Some(moment(start.timestamp().as_millisecond()))
    };
    local().unwrap_or_else(|| moment(days.saturating_mul(DAY)))
}

fn busy(event: &CalendarEvent) -> BusyTime {
    let span = event.time.span(|date| midnight(days(date)));
    BusyTime {
        title: event.subject.clone(),
        start: span.start(),
        end: span.end(),
        all_day: matches!(event.time, MeetingTime::AllDay { .. }),
        tentative: event.show_as == ShowAs::Tentative,
    }
}

/// What takes the user's time during `span`, without the meeting `event` itself.
async fn taken<M: Mailbox>(
    client: &GraphClient<M>,
    span: TimeSpan,
    event: Option<&str>,
) -> Result<Vec<BusyTime>, Problem> {
    let wider = TimeSpan::new(
        moment(span.start().unix_millis().saturating_sub(DAY)),
        moment(span.end().unix_millis().saturating_add(DAY)),
    )
    .unwrap_or(span);
    let events = client
        .calendar_view(wider)
        .await
        .map_err(|error| Problem::from_graph(&error))?;
    // The meeting asked for stands in the calendar itself: it, or a meeting of its series.
    let own = |one: &&CalendarEvent| {
        Some(one.id.as_str()) == event
            || one.series_id.as_ref().map(my_mail_graph::EventId::as_str) == event
                && event.is_some()
    };
    let meeting = events.iter().find(own);
    let found = conflicts(&events, span, meeting, |date| midnight(days(date)));
    Ok(found.into_iter().map(busy).collect())
}

/// Whether the user is free at the time of `meeting`; unknown when the calendar cannot be read.
pub(super) async fn availability<M: Mailbox>(
    client: &GraphClient<M>,
    meeting: &Meeting,
) -> Availability {
    let Some(span) = meeting.span(Timestamp::now()) else {
        return Availability::Unknown;
    };
    match taken(client, span, meeting.event.as_deref()).await {
        Ok(with) if with.is_empty() => Availability::Free,
        Ok(with) => Availability::Conflicts(with),
        Err(problem) => {
            tracing::debug!(reason = ?problem.reason, "the calendar could not be read");
            Availability::Unknown
        }
    }
}

/// What the calendar has between two moments, the earliest first.
pub(super) async fn calendar<M: Mailbox>(
    client: &GraphClient<M>,
    span: TimeSpan,
    event: Option<&str>,
) -> Result<Vec<BusyTime>, Problem> {
    let mut found = taken(client, span, event).await?;
    found.sort_by_key(|busy| (busy.start, busy.end));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meeting(state: State, time: Time) -> Meeting {
        Meeting {
            state,
            title: "Planning".into(),
            time: Some(time),
            repeats: false,
            location: String::new(),
            event: Some("e".into()),
            answer: None,
            asks_answer: true,
            takes_proposals: true,
        }
    }

    const TIMED: Time = Time::Timed {
        start: 1000,
        end: 2000,
    };

    fn card(meeting: &Meeting) -> Invitation {
        meeting.card(AnswerProgress::None, None, Availability::Unknown)
    }

    #[test]
    fn what_is_kept_reads_back_and_nothing_else_does() {
        let mut kept = meeting(State::Open, TIMED);
        kept.answered(InvitationAnswer::Tentative);
        let written = kept.write().unwrap();
        assert!(Meeting::read(&written) == Some(kept));
        for other in ["", "{}", "[1]", r#"{"state":"Else"}"#] {
            assert!(Meeting::read(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_declined_meeting_is_out_of_the_calendar() {
        let mut declined = meeting(State::Open, TIMED);
        declined.answered(InvitationAnswer::Declined);
        let card = card(&declined);
        assert_eq!(card.state, InvitationState::NotInCalendar);
        assert_eq!(card.answer, Some(InvitationAnswer::Declined));
        assert!(!card.can_answer && !card.can_propose);
    }

    #[test]
    fn answers_are_offered_only_where_they_mean_something() {
        for state in [
            State::Cancelled,
            State::OutOfDate,
            State::NotInCalendar,
            State::Own,
        ] {
            assert!(!card(&meeting(state, TIMED)).can_answer);
        }
        let mut open = meeting(State::Open, TIMED);
        assert!(card(&open).can_answer && card(&open).can_propose);
        let sending = open.card(AnswerProgress::Sending, None, Availability::Unknown);
        assert!(!sending.can_answer);
        open.takes_proposals = false;
        assert!(card(&open).can_answer && !card(&open).can_propose);
        open.asks_answer = false;
        assert!(!card(&open).can_answer);
    }

    #[test]
    fn whole_days_end_on_their_last_day() {
        let days = |first, until| card(&meeting(State::Open, Time::Days { first, until })).time;
        let day = |n| Day::from_epoch_days(n).unwrap();
        for (until, last) in [(12, 11), (11, 10), (10, 10)] {
            let expected = InvitationTime::AllDay {
                first: day(10),
                last: day(last),
            };
            assert_eq!(days(10, until), Some(expected));
        }
        assert_eq!(days(i64::MAX, i64::MAX), None, "a day no calendar has");
    }

    #[test]
    fn only_a_meeting_to_come_is_looked_up() {
        let now = moment(1500);
        assert!(meeting(State::Open, TIMED).span(now).is_some());
        assert!(meeting(State::Open, TIMED).span(moment(2000)).is_none());
        assert!(meeting(State::Cancelled, TIMED).span(now).is_none());
        let backwards = Time::Timed { start: 9, end: 3 };
        assert!(meeting(State::Open, backwards).span(moment(0)).is_none());
        // Midnight where the user is, wherever that is.
        let local = midnight(20_000).unix_millis() - 20_000 * DAY;
        assert!(local.abs() <= DAY, "{local}");
        assert_eq!(midnight(i64::MAX).unix_millis(), i64::MAX);
    }
}
