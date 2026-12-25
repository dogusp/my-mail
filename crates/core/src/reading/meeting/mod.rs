//! Invitations: the one form the card is made of, whoever judged the mail.
//!
//! - **At Microsoft** ([`graph`]) Exchange judges. What it said is kept, so that the card shows without a connection.
//! - **Anywhere else** ([`by_mail`]) the mail is all there is. Its calendar text is kept, and judged anew each time it is shown.
//! - **The answer to such a mail** ([`reply`]) is a mail too, made of what the user pressed.

use jiff::civil;
use jiff::tz::TimeZone;
use my_mail_graph::TimeSpan;
use my_mail_model::{Clock, Day, EventDraft, EventTime, EventWish, LocalTime, Mailbox, Timestamp};
use my_mail_store::{InvitationAnswer, PendingAnswer};
use serde::{Deserialize, Serialize};

use super::view::{
    AnswerByMail, AnswerProgress, Availability, Invitation, InvitationNote, InvitationState,
    InvitationTime,
};

pub(super) mod by_mail;
mod graph;
pub(super) mod reply;

pub(super) use graph::{answer_of, availability, calendar};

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
    /// It was judged here, from the mail; then nothing but the mail is kept.
    #[serde(skip)]
    from_mail: Option<FromMail>,
}

/// What was found out about an invitation that came by mail.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct FromMail {
    /// Whoever holds the meeting, whom an answer goes to.
    organiser: Option<Mailbox>,
    /// What the card says besides.
    notes: Vec<InvitationNote>,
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
    /// Somebody's plain answer to it.
    Guest,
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

impl Meeting {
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

    /// `None` for one that was judged here: its mail is kept, and this would take its place.
    pub(super) fn write(&self) -> Option<String> {
        if self.from_mail.is_some() {
            return None;
        }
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

    pub(super) fn title(&self) -> &str {
        &self.title
    }

    /// Whoever holds the meeting, by a mail that says so.
    pub(super) fn organiser(&self) -> Option<Mailbox> {
        self.from_mail.as_ref()?.organiser.clone()
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.state == State::Cancelled
    }

    /// Whether another time can be proposed with an answer.
    pub(super) fn takes_proposals(&self) -> bool {
        self.can_answer() && self.takes_proposals
    }

    /// Whether it is over, so that another time is no use any more.
    pub(super) fn is_over(&self, now: Timestamp) -> bool {
        matches!(self.time, Some(Time::Timed { end, .. }) if moment(end) <= now)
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
        self.shown(progress, (answer, proposed), availability)
    }

    /// The card of an invitation that is answered by mail, with the answer that was `given`.
    pub(super) fn mailed_card(
        &self,
        progress: AnswerProgress,
        given: Option<(InvitationAnswer, Option<(Timestamp, Timestamp)>)>,
        availability: Availability,
        by_mail: AnswerByMail,
    ) -> Invitation {
        let is_asked =
            self.state == State::Open && self.asks_answer && progress != AnswerProgress::Sending;
        let (answer, proposed) = given.map_or((self.answer(), None), |(answer, proposed)| {
            (Some(answer), proposed)
        });
        Invitation {
            can_answer: is_asked,
            can_propose: is_asked && self.takes_proposals,
            by_mail: Some(by_mail),
            ..self.shown(progress, (answer, proposed), availability)
        }
    }

    fn shown(
        &self,
        progress: AnswerProgress,
        (answer, proposed): (Option<InvitationAnswer>, Option<(Timestamp, Timestamp)>),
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
                State::Proposal => InvitationState::Proposal,
                State::Guest => InvitationState::Guest,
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
            notes: self
                .from_mail
                .as_ref()
                .map(|mail| mail.notes.clone())
                .unwrap_or_default(),
            by_mail: None,
            calendar: None,
        }
    }

    /// From when until when it is, for whoever looks what else is then: nothing for a meeting that is over or does not take place.
    pub(super) fn times(&self, now: Timestamp) -> Option<(Timestamp, Timestamp)> {
        self.span(now).map(|span| (span.start(), span.end()))
    }

    /// How the calendar shows it until its server has it.
    pub(super) fn draft(&self) -> Option<EventDraft> {
        let time = match self.time? {
            Time::Timed { start, end } => {
                let at = |millis| Some((LocalTime::in_utc(moment(millis))?, Clock::Utc));
                EventTime::Timed {
                    start: at(start)?,
                    end: at(end)?,
                }
            }
            Time::Days { first, until } => EventTime::AllDay {
                first: Day::from_epoch_days(first)?,
                until: Day::from_epoch_days(until.max(first.saturating_add(1)))?,
            },
        };
        Some(EventDraft {
            time,
            says: EventWish {
                title: Some(self.title.clone()),
                place: Some(self.location.clone()).filter(|place| !place.is_empty()),
                ..EventWish::default()
            },
        })
    }
}

fn moment(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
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
            from_mail: None,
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
    fn a_meeting_is_over_when_it_ends() {
        let timed = meeting(State::Open, TIMED);
        assert!(!timed.is_over(moment(1999)));
        assert!(timed.is_over(moment(2000)));
    }

    #[test]
    fn answered_by_mail_it_asks_without_an_event_in_a_calendar() {
        let mut mail = meeting(State::Open, TIMED);
        mail.event = None;
        let by_mail = || AnswerByMail {
            to: None,
            from: None,
            draft: None,
        };
        let shown = |mail: &Meeting, progress, given| {
            mail.mailed_card(progress, given, Availability::Unknown, by_mail())
        };
        let open = shown(&mail, AnswerProgress::None, None);
        assert!(open.can_answer && open.can_propose && open.answer.is_none());
        let other = Some((moment(5000), moment(6000)));
        let given = Some((InvitationAnswer::Declined, other));
        let answered = shown(&mail, AnswerProgress::None, given);
        // A mail takes nothing out of a calendar, and the user may think again.
        assert_eq!(answered.state, InvitationState::Open);
        assert_eq!(answered.answer, Some(InvitationAnswer::Declined));
        assert_eq!(answered.proposed, other);
        assert!(answered.can_answer);
        let sending = shown(&mail, AnswerProgress::Sending, given);
        assert!(!sending.can_answer && !sending.can_propose);
        mail.takes_proposals = false;
        assert!(!shown(&mail, AnswerProgress::None, None).can_propose);
        mail.asks_answer = false;
        assert!(!shown(&mail, AnswerProgress::None, None).can_answer);
        for state in [
            State::Cancelled,
            State::OutOfDate,
            State::Own,
            State::Proposal,
        ] {
            let card = shown(&meeting(state, TIMED), AnswerProgress::None, None);
            assert!(!card.can_answer && !card.can_propose);
        }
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
