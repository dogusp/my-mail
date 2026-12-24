//! Invitations at Microsoft, where Exchange judges them, and what the calendar has at their time.

use my_mail_graph::{
    CalendarDate, CalendarEvent, EventKind, GraphClient, MeetingMessage, MeetingMessageKind,
    MeetingState, MeetingTime, ResponseState, ShowAs, TimeSpan, conflicts,
};
use my_mail_model::Timestamp;
use my_mail_store::InvitationAnswer;

use super::{Answer, DAY, Meeting, State, Time, midnight, moment};
use crate::mail::Mailbox;
use crate::reading::view::{Availability, BusyTime, Problem};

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

/// The answer a response of the calendar stands for.
pub(in crate::reading) fn answer_of(response: ResponseState) -> Option<InvitationAnswer> {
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
    pub(in crate::reading) fn of(message: &MeetingMessage, subject: &str) -> Option<Self> {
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
            from_mail: None,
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
            from_mail: None,
        })
    }
}

fn days(date: CalendarDate) -> i64 {
    date.utc_midnight().unix_millis().div_euclid(DAY)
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
pub(in crate::reading) async fn availability<M: Mailbox>(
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
pub(in crate::reading) async fn calendar<M: Mailbox>(
    client: &GraphClient<M>,
    span: TimeSpan,
    event: Option<&str>,
) -> Result<Vec<BusyTime>, Problem> {
    let mut found = taken(client, span, event).await?;
    found.sort_by_key(|busy| (busy.start, busy.end));
    Ok(found)
}
