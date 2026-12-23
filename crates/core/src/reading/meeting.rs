//! Invitations: what is kept of one, so that its card shows without a connection, and what the
//! calendar has at its time.

use jiff::civil;
use jiff::tz::TimeZone;
use my_mail_graph::{
    CalendarDate, CalendarEvent, EventKind, GraphClient, MeetingMessage, MeetingMessageKind,
    MeetingState, MeetingTime, ResponseState, ShowAs, TimeSpan, conflicts,
};
use my_mail_model::{Day, Timestamp};
use my_mail_store::{InvitationAnswer, PendingAnswer};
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
    /// Another time can be proposed with the answer.
    takes_proposals: bool,
    /// The time the user proposed with the answer, from and to.
    #[serde(default)]
    proposed: Option<(i64, i64)>,
    /// The time the meeting has, for a proposal somebody sent: `time` is the one they propose.
    #[serde(default)]
    instead_of: Option<Time>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum State {
    Open,
    Cancelled,
    OutOfDate,
    NotInCalendar,
    Own,
    /// Somebody's answer to the user's own meeting, with another time.
    Proposal,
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

impl From<MeetingTime> for Time {
    fn from(time: MeetingTime) -> Self {
        match time {
            MeetingTime::Timed(span) => Self::Timed {
                start: span.start().unix_millis(),
                end: span.end().unix_millis(),
            },
            MeetingTime::AllDay { first, until } => Self::Days {
                first: days(first),
                until: days(until),
            },
        }
    }
}

impl Time {
    fn shown(self) -> Option<InvitationTime> {
        match self {
            Self::Timed { start, end } => Some(InvitationTime::Timed {
                start: moment(start),
                end: moment(end),
            }),
            Self::Days { first, until } => Some(InvitationTime::AllDay {
                first: Day::from_epoch_days(first)?,
                last: Day::from_epoch_days(until.saturating_sub(1).max(first))?,
            }),
        }
    }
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
    /// What there is to keep of `message`; `None` for one that is no invitation, cancels nothing and
    /// proposes no other time (somebody's plain answer).
    pub(super) fn of(message: &MeetingMessage, subject: &str) -> Option<Self> {
        let (state, event) = match message.state() {
            MeetingState::Open(event) => (State::Open, Some(event)),
            MeetingState::Cancelled(event) => (State::Cancelled, event),
            MeetingState::OutOfDate => (State::OutOfDate, None),
            MeetingState::NotInCalendar => (State::NotInCalendar, None),
            MeetingState::Own(event) => (State::Own, Some(event)),
            MeetingState::Notice => return Self::proposal(message, subject),
        };
        let title = event
            .map(|event| event.subject.as_str())
            .filter(|title| !title.is_empty())
            .unwrap_or(subject);
        Some(Self {
            state,
            title: title.to_owned(),
            time: message.time().map(Time::from),
            repeats: event.map_or(message.event_kind, |event| event.kind) == EventKind::Series,
            location: message.location().to_owned(),
            event: event.map(|event| event.id.as_str().to_owned()),
            answer: event
                .and_then(|event| answer_of(event.response))
                .map(Answer::from),
            asks_answer: event.is_some_and(|event| event.asks.response_requested),
            // Outlook has no proposals for a series or a meeting of one, and Microsoft Graph no way to
            // say whole days in one.
            takes_proposals: event.is_some_and(|event| {
                event.asks.allows_proposals
                    && event.kind == EventKind::Single
                    && matches!(event.time, MeetingTime::Timed(_))
            }),
            proposed: None,
            instead_of: None,
        })
    }

    /// Somebody's answer that proposes another time. The time is in no text of the mail, only here.
    fn proposal(message: &MeetingMessage, subject: &str) -> Option<Self> {
        let answer = match message.kind {
            MeetingMessageKind::Tentative => Answer::Tentative,
            MeetingMessageKind::Declined => Answer::Declined,
            _ => return None,
        };
        let proposed = message.proposed_time?;
        let event = message.event.as_ref();
        let title = event.map(|event| event.subject.as_str());
        let title = title.filter(|title| !title.is_empty()).unwrap_or(subject);
        Some(Self {
            state: State::Proposal,
            title: title.to_owned(),
            time: Some(proposed.into()),
            repeats: false,
            location: message.location().to_owned(),
            event: None,
            answer: Some(answer),
            asks_answer: false,
            takes_proposals: false,
            proposed: None,
            // What the answer was to: the calendar may have the new time by now.
            instead_of: message.said_time.or_else(|| message.time()).map(Time::from),
        })
    }

    /// What `old` knew of the user's answer and the server does not tell: the time that was proposed
    /// with it, and what was said to a meeting that left the calendar with it.
    pub(super) fn following(mut self, old: Option<&Self>) -> Self {
        let Some(old) = old else {
            return self;
        };
        if self.state == State::NotInCalendar && old.state == State::NotInCalendar {
            self.answer = self.answer.or(old.answer);
        }
        if self.answer == old.answer {
            self.proposed = old.proposed;
        }
        self
    }

    /// Other times are not for this account.
    pub(super) fn without_proposals(mut self) -> Self {
        self.takes_proposals = false;
        self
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
    pub(super) fn answered(
        &mut self,
        answer: InvitationAnswer,
        proposed: Option<(Timestamp, Timestamp)>,
    ) {
        self.answer = Some(answer.into());
        self.proposed = proposed.map(|(start, end)| (start.unix_millis(), end.unix_millis()));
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

    /// Whether another time can be proposed with an answer.
    pub(super) fn takes_proposals(&self) -> bool {
        self.can_answer() && self.takes_proposals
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
        pending: Option<&PendingAnswer>,
        availability: Availability,
    ) -> Invitation {
        let kept = || {
            let proposed = self.proposed;
            let proposed = proposed.map(|(start, end)| (moment(start), moment(end)));
            (self.answer(), proposed)
        };
        let (answer, proposed) =
            pending.map_or_else(kept, |pending| (Some(pending.answer), pending.propose));
        Invitation {
            state: match self.state {
                State::Open => InvitationState::Open,
                State::Cancelled => InvitationState::Cancelled {
                    in_calendar: self.event.is_some(),
                },
                State::OutOfDate => InvitationState::OutOfDate,
                State::NotInCalendar => InvitationState::NotInCalendar,
                State::Own => InvitationState::Own,
                State::Proposal => InvitationState::Proposal,
            },
            title: self.title.clone(),
            time: self.time.and_then(Time::shown),
            instead_of: self.instead_of.and_then(Time::shown),
            repeats: self.repeats,
            location: self.location.clone(),
            can_answer: self.can_answer() && progress != AnswerProgress::Sending,
            can_propose: self.takes_proposals() && progress != AnswerProgress::Sending,
            answer,
            proposed,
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
            proposed: None,
            instead_of: None,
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
        kept.answered(InvitationAnswer::Tentative, Some((moment(5), moment(9))));
        let written = kept.write().unwrap();
        assert!(Meeting::read(&written) == Some(kept));
        // What was kept before there were proposals.
        let written = meeting(State::Open, TIMED).write().unwrap();
        let before = written.replace(r#","proposed":null,"instead_of":null"#, "");
        assert_ne!(before, written);
        assert!(Meeting::read(&before) == Some(meeting(State::Open, TIMED)));
        for other in ["", "{}", "[1]", r#"{"state":"Else"}"#] {
            assert!(Meeting::read(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_declined_meeting_is_out_of_the_calendar() {
        let mut declined = meeting(State::Open, TIMED);
        declined.answered(InvitationAnswer::Declined, None);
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
            State::Proposal,
        ] {
            assert!(!card(&meeting(state, TIMED)).can_answer);
        }
        let mut open = meeting(State::Open, TIMED);
        assert!(card(&open).can_answer && card(&open).can_propose);
        let sending = open.card(AnswerProgress::Sending, None, Availability::Unknown);
        assert!(!sending.can_answer && !sending.can_propose);
        open.takes_proposals = false;
        assert!(card(&open).can_answer && !card(&open).can_propose);
        open.asks_answer = false;
        assert!(!card(&open).can_answer);
    }

    #[test]
    fn what_was_proposed_stays_with_the_answer_it_was_proposed_with() {
        let other = Some((moment(5000), moment(6000)));
        let mut maybe = meeting(State::Open, TIMED);
        maybe.answered(InvitationAnswer::Tentative, other);
        assert_eq!(card(&maybe).proposed, other);
        // The server says the same answer, and nothing of the time.
        let mut same = meeting(State::Open, TIMED);
        same.answered(InvitationAnswer::Tentative, None);
        assert_eq!(card(&same.clone().following(Some(&maybe))).proposed, other);
        assert_eq!(card(&same.following(None)).proposed, None);
        // The organiser moved the meeting: everybody is asked again.
        let asked = meeting(State::Open, TIMED).following(Some(&maybe));
        assert_eq!((card(&asked).answer, card(&asked).proposed), (None, None));
        // Declined, it is in no calendar that could tell what was said.
        let mut declined = meeting(State::Open, TIMED);
        declined.answered(InvitationAnswer::Declined, other);
        let gone = meeting(State::NotInCalendar, TIMED).following(Some(&declined));
        let gone = card(&gone);
        assert_eq!(gone.answer, Some(InvitationAnswer::Declined));
        assert_eq!(gone.proposed, other);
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
