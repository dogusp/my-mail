//! What `MeetingProposal` shows and sends (DESIGN §3.13, ARCHITECTURE §9.6): another time for a meeting
//! somebody invited to, chosen in the month and the time of `time_choices_view.rs`, with what the
//! user's own calendar has then. It is asked for at the invitation in a message, or at the meeting in the calendar, also by
//! dropping it at another time. Plain Rust, tested without Qt.
//!
//! The calendar is asked once for each month the chosen day is in, not for each day the keyboard
//! passes.

use std::collections::HashMap;

use my_mail_core::calendar::{Act, Answer, CalendarCommand, CalendarEvent, Key, Reply};
use my_mail_core::{
    Availability, BusyTime, Command, Day, Event, InvitationAnswer, MessageId, ReadingCommand,
    ReadingEvent, TimeZone, Timestamp, times,
};

use super::calendar_change;
use super::event_windows_view::name as name_of_window;
use super::reading_text;
use super::time_choices_view::{Face as TimesFace, TimesView};
use super::when::Calendar;

const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;

/// Whose panel it is when it was asked for in the calendar and not in an event's own window.
const CALENDAR: &str = "calendar";

/// The meeting it is for, of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct About {
    pub(crate) message: MessageId,
    pub(crate) start: Timestamp,
    pub(crate) end: Timestamp,
    /// The answer goes by mail.
    pub(crate) by_mail: bool,
}

/// The meeting it is for, of the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OfCalendar {
    pub(crate) key: Key,
    pub(crate) start: Timestamp,
    pub(crate) end: Timestamp,
    /// From when to when it was dropped; `None` when it was not.
    pub(crate) wanted: Option<(Timestamp, Timestamp)>,
    /// What the sentences about it need, and at which piece of the calendar it was asked for.
    pub(crate) change: calendar_change::About,
    /// The event's own window it was asked for in.
    pub(crate) window: Option<u64>,
}

/// The meeting, wherever it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Meeting {
    OfMessage(About),
    OfCalendar(Box<OfCalendar>),
}

impl Meeting {
    /// From when to when it is.
    const fn time(&self) -> (Timestamp, Timestamp) {
        match self {
            Self::OfMessage(about) => (about.start, about.end),
            Self::OfCalendar(about) => (about.start, about.end),
        }
    }

    /// Whether it is the same one, still at the same time.
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::OfMessage(one), Self::OfMessage(other)) => one == other,
            (Self::OfCalendar(one), Self::OfCalendar(other)) => {
                (&one.key, one.start, one.end) == (&other.key, other.start, other.end)
            }
            _ => false,
        }
    }
}

/// What is to be sent, and by whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Taken {
    /// By the reading pane the message is in.
    OfMessage(Proposal),
    /// As a change in the calendar, asked for in this window of the event.
    OfCalendar {
        act: Act,
        about: calendar_change::About,
        window: Option<u64>,
    },
}

/// What is sent for a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub(crate) message: MessageId,
    pub(crate) answer: InvitationAnswer,
    pub(crate) start: Timestamp,
    pub(crate) end: Timestamp,
    pub(crate) note: String,
    /// As [`About::by_mail`].
    pub(crate) by_mail: bool,
}

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    /// The month and the time.
    pub(crate) times: TimesFace,
    pub(crate) summary: String,
    pub(crate) ready: bool,
    /// `free`, `conflict`, or empty when it is not known.
    pub(crate) availability: &'static str,
    pub(crate) availability_text: String,
    pub(crate) answer: &'static str,
    pub(crate) note: String,
    /// Where it was asked for: `calendar`, the event's own window by its name, or empty for a message.
    pub(crate) owner: String,
    /// The piece of the calendar it was asked for at; -1 for none.
    pub(crate) row: i32,
}

/// A month: its year and its number.
type Month = (i32, u8);

/// The proposal that is made.
#[derive(Debug)]
pub(crate) struct ProposalView {
    about: Option<Meeting>,
    /// What was sent last for a meeting of the calendar, with its note: it is taken up again when nothing came of it.
    sent: Option<(Box<OfCalendar>, String)>,
    /// So long the meeting would be, in milliseconds.
    length: i64,
    times: TimesView,
    answer: InvitationAnswer,
    note: String,
    /// The number of the last question to the calendar.
    request: u64,
    /// The month it was about, until it is answered.
    asked: Option<Month>,
    /// What the calendar has in each month asked for; `None` where it could not be read.
    busy: HashMap<Month, Option<Vec<BusyTime>>>,
}

fn month_of(day: Day) -> Month {
    let (year, month, _) = day.date();
    (year.into(), month)
}

impl ProposalView {
    pub(crate) fn new(now: Timestamp, zone: &TimeZone) -> Self {
        Self {
            about: None,
            sent: None,
            length: MINUTE,
            times: TimesView::new(now, zone),
            answer: InvitationAnswer::Tentative,
            note: String::new(),
            request: 0,
            asked: None,
            busy: HashMap::new(),
        }
    }

    /// Starts at the meeting's own time, or tomorrow at that time when it is over. Closed without
    /// sending and opened again for the same meeting, it is as it was left.
    pub(crate) fn open(
        &mut self,
        about: About,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<Command> {
        self.begin(Meeting::OfMessage(about), None, now, zone)
    }

    /// The same for a meeting of the calendar. One that was dropped at another time starts there and is as long as it was made, unless that
    /// time is over.
    pub(crate) fn open_event(
        &mut self,
        about: OfCalendar,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<Command> {
        let wanted = about.wanted.filter(|(start, _)| *start > now);
        self.begin(Meeting::OfCalendar(Box::new(about)), wanted, now, zone)
    }

    fn begin(
        &mut self,
        meeting: Meeting,
        wanted: Option<(Timestamp, Timestamp)>,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<Command> {
        // The calendar may have changed.
        self.busy.clear();
        self.asked = None;
        let is_same = self
            .about
            .as_ref()
            .is_some_and(|before| before.is_same(&meeting));
        if !is_same {
            self.answer = InvitationAnswer::Tentative;
            self.note.clear();
        }
        if !is_same || wanted.is_some() {
            let (start, end) = wanted.unwrap_or_else(|| meeting.time());
            self.length = length(start, end);
            self.times = TimesView::new(now, zone);
            let today = times::today(now, zone);
            if let Some((day, hour, minute)) = times::local(start, zone) {
                let day = if start > now { day } else { today.plus(1) };
                self.times.start_at(day, (hour, minute));
            }
        }
        self.about = Some(meeting);
        self.ask(now, zone)
    }

    /// Another day or time.
    pub(crate) fn change(
        &mut self,
        change: impl FnOnce(&mut TimesView),
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<Command> {
        change(&mut self.times);
        self.ask(now, zone)
    }

    pub(crate) fn set_answer(&mut self, answer: &str) {
        self.answer = match answer {
            "tentative" => InvitationAnswer::Tentative,
            "declined" => InvitationAnswer::Declined,
            _ => return,
        };
    }

    pub(crate) fn set_note(&mut self, note: &str) {
        note.clone_into(&mut self.note);
    }

    /// Asks what the calendar has in the month of the chosen day, unless that is known or on its way.
    fn ask(&mut self, now: Timestamp, zone: &TimeZone) -> Option<Command> {
        let about = self.about.as_ref()?;
        let day = self.times.date();
        let month = month_of(day);
        if self.asked == Some(month) || self.busy.contains_key(&month) {
            return None;
        }
        let weeks = times::month(day);
        let start_of = |day: Day| times::at(day, 0, 0, Timestamp::from_unix_millis(i64::MIN), zone);
        let from = start_of(*weeks.first()?)?.max(now);
        // A meeting that starts on the last day may end on another one.
        let until = start_of(weeks.last()?.plus(1))?.unix_millis();
        let until = Timestamp::from_unix_millis(until.saturating_add(self.length));
        self.request += 1;
        self.asked = Some(month);
        let request = self.request;
        Some(match about {
            Meeting::OfMessage(about) => Command::Reading(ReadingCommand::QueryCalendar {
                request,
                message: about.message,
                from,
                until,
            }),
            Meeting::OfCalendar(about) => Command::Calendar(CalendarCommand::QueryBusy {
                request,
                key: about.key.clone(),
                from,
                until,
            }),
        })
    }

    /// Whether an event can say something of this: only those are handed to [`Self::apply`].
    pub(crate) const fn wants(event: &Event) -> bool {
        matches!(
            event,
            Event::Reading(ReadingEvent::Calendar { .. })
                | Event::Calendar(CalendarEvent::Busy { .. })
        )
    }

    /// Whether it changed anything.
    pub(crate) fn apply(&mut self, event: Event) -> bool {
        // Each of the two answers its own questions: a number is never used for both.
        let (request, busy) = match event {
            Event::Reading(ReadingEvent::Calendar { request, busy }) => (request, busy.ok()),
            Event::Calendar(CalendarEvent::Busy { request, busy }) => (request, busy),
            _ => return false,
        };
        if request != self.request {
            return false;
        }
        let Some(month) = self.asked.take() else {
            return false;
        };
        self.busy.insert(month, busy);
        true
    }

    /// From when until when the meeting would be: as long as it is or was made, whatever the clocks do meanwhile.
    /// `None` for no time, one that is over, and its own.
    fn span(&self, now: Timestamp, zone: &TimeZone) -> Option<(Timestamp, Timestamp)> {
        self.about.as_ref()?;
        let start = self.times.moment(now, zone)?;
        if self.is_its_own(start) {
            return None;
        }
        Some((start, self.end_of(start)))
    }

    /// The picker has no seconds.
    fn is_its_own(&self, start: Timestamp) -> bool {
        self.about.as_ref().is_some_and(|about| {
            let (own, end) = about.time();
            own.unix_millis().div_euclid(MINUTE) == start.unix_millis().div_euclid(MINUTE)
                && length(own, end) == self.length
        })
    }

    fn end_of(&self, start: Timestamp) -> Timestamp {
        Timestamp::from_unix_millis(start.unix_millis().saturating_add(self.length))
    }

    fn availability(&self, start: Timestamp, end: Timestamp) -> Availability {
        match self.busy.get(&month_of(self.times.date())) {
            Some(Some(busy)) => Availability::among(busy, start, end),
            _ => Availability::Unknown,
        }
    }

    /// What is to be sent; after that, the next proposal starts anew.
    pub(crate) fn take(&mut self, now: Timestamp, zone: &TimeZone) -> Option<Taken> {
        let (start, end) = self.span(now, zone)?;
        let about = self.about.take()?;
        let written = std::mem::take(&mut self.note);
        let note = written.trim().to_owned();
        if let Meeting::OfCalendar(about) = &about {
            self.sent = Some((about.clone(), written));
        }
        Some(match about {
            Meeting::OfMessage(about) => Taken::OfMessage(Proposal {
                message: about.message,
                answer: self.answer,
                start,
                end,
                note,
                by_mail: about.by_mail,
            }),
            Meeting::OfCalendar(about) => Taken::OfCalendar {
                act: Act::Answer {
                    key: about.key,
                    reply: Reply {
                        note,
                        proposes: Some((start, end)),
                        ..Reply::new(match self.answer {
                            InvitationAnswer::Declined => Answer::Declined,
                            // An acceptance proposes nothing, and can't be chosen.
                            InvitationAnswer::Tentative | InvitationAnswer::Accepted => {
                                Answer::Tentative
                            }
                        })
                    },
                },
                about: about.change,
                window: about.window,
            },
        })
    }

    /// Nothing came of proposing another time for this meeting. What was chosen is still there, unless another one was begun meanwhile.
    pub(crate) fn stays(&mut self, key: &Key) {
        if self.about.is_none()
            && let Some((about, note)) = self.sent.take_if(|(about, _)| about.key == *key)
        {
            self.about = Some(Meeting::OfCalendar(about));
            self.note = note;
        }
    }

    pub(crate) fn face(&self, calendar: &Calendar, now: Timestamp, zone: &TimeZone) -> Face {
        let times = self.times.face(calendar, now, zone);
        let span = self.span(now, zone);
        let moment = self.times.moment(now, zone);
        let summary = match (&self.about, moment) {
            (Some(_), Some(start)) => {
                let (when, _) = calendar.meeting(start, self.end_of(start));
                if self.is_its_own(start) {
                    format!("It is {when} now")
                } else {
                    when
                }
            }
            _ => String::new(),
        };
        let (availability, availability_text) = span.map_or(("", String::new()), |(start, end)| {
            reading_text::availability(&self.availability(start, end))
        });
        let (owner, row) = match &self.about {
            Some(Meeting::OfCalendar(about)) => (
                about
                    .window
                    .map_or_else(|| CALENDAR.to_owned(), name_of_window),
                about.change.row,
            ),
            Some(Meeting::OfMessage(_)) | None => (String::new(), -1),
        };
        Face {
            times,
            summary,
            ready: span.is_some(),
            availability,
            availability_text,
            answer: reading_text::answer_id(self.answer),
            note: self.note.clone(),
            owner,
            row,
        }
    }
}

fn length(start: Timestamp, end: Timestamp) -> i64 {
    let length = end.unix_millis().saturating_sub(start.unix_millis());
    length.clamp(MINUTE, 366 * DAY)
}

#[cfg(test)]
mod tests {
    use my_mail_core::{Problem, ProblemReason};

    use super::super::calendar_change_text::Doing;
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    const HOUR: i64 = 3_600_000;

    /// So long after Thursday 17 December 2026, 10:00.
    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + millis)
    }

    fn about(start: i64, end: i64) -> About {
        About {
            message: MessageId::from_raw(1).unwrap(),
            start: at(start),
            end: at(end),
            by_mail: true,
        }
    }

    fn view() -> ProposalView {
        ProposalView::new(at(0), &TimeZone::UTC)
    }

    /// Of the meeting on Thursday from 14:00 to 15:30.
    fn opened() -> (ProposalView, Command) {
        let mut view = view();
        let about = about(4 * HOUR, 5 * HOUR + 30 * MINUTE);
        let asked = view.open(about, at(0), &TimeZone::UTC).expect("a question");
        (view, asked)
    }

    fn face(view: &ProposalView) -> Face {
        view.face(&calendar(NOW), at(0), &TimeZone::UTC)
    }

    fn move_days(view: &mut ProposalView, days: i32) -> Option<Command> {
        view.change(|times| times.move_date(days), at(0), &TimeZone::UTC)
    }

    fn set_time(view: &mut ProposalView, text: &str) {
        let asked = view.change(
            |times| times.set_time(text, &calendar(NOW)),
            at(0),
            &TimeZone::UTC,
        );
        assert_eq!(asked, None, "another time is of the same month");
    }

    fn busy(title: &str, start: i64, end: i64) -> BusyTime {
        BusyTime {
            title: title.to_owned(),
            start: at(start),
            end: at(end),
            all_day: false,
            tentative: false,
        }
    }

    #[test]
    fn it_starts_at_the_meeting_and_keeps_its_length() {
        let (mut view, _) = opened();
        let shown = face(&view);
        assert_eq!(
            (shown.times.date.as_str(), shown.times.time.as_str()),
            ("2026-12-17", "14:00")
        );
        assert_eq!(shown.summary, "It is Thursday 17 December, 14:00–15:30 now");
        assert!(!shown.ready, "its own time is no other one");
        assert_eq!(
            (shown.answer, shown.times.time_problem.as_str()),
            ("tentative", "")
        );
        assert_eq!(view.take(at(0), &TimeZone::UTC), None);

        move_days(&mut view, 1);
        let shown = face(&view);
        assert_eq!(shown.summary, "Friday 18 December, 14:00–15:30");
        assert!(shown.ready);
        set_time(&mut view, "9");
        assert_eq!(face(&view).summary, "Friday 18 December, 09:00–10:30");
        set_time(&mut view, "soon");
        let shown = face(&view);
        assert!(!shown.ready);
        assert_eq!(
            (shown.summary.as_str(), shown.times.time_problem.as_str()),
            ("", "Type a time like 08:00.")
        );
        set_time(&mut view, "8:00");
        move_days(&mut view, -1);
        let shown = face(&view);
        assert!(!shown.ready);
        assert_eq!(
            shown.times.time_problem,
            "Choose a time that is still to come."
        );
        assert_eq!(view.take(at(0), &TimeZone::UTC), None);
    }

    #[test]
    fn a_meeting_that_is_over_starts_tomorrow_at_its_time() {
        let mut view = view();
        view.open(about(-50 * HOUR, -49 * HOUR), at(0), &TimeZone::UTC);
        let shown = face(&view);
        assert_eq!(shown.summary, "Friday 18 December, 08:00–09:00");
        assert!(shown.ready);
    }

    #[test]
    fn a_proposal_is_taken_once_with_its_answer_and_note() {
        let (mut view, _) = opened();
        move_days(&mut view, 1);
        view.set_answer("declined");
        view.set_answer("accepted");
        assert_eq!(
            face(&view).answer,
            "declined",
            "an acceptance proposes nothing"
        );
        view.set_note("  Can we do Friday? ");
        let taken = view.take(at(0), &TimeZone::UTC).expect("a proposal");
        let expected = Proposal {
            message: MessageId::from_raw(1).unwrap(),
            answer: InvitationAnswer::Declined,
            start: at(28 * HOUR),
            end: at(29 * HOUR + 30 * MINUTE),
            note: "Can we do Friday?".to_owned(),
            by_mail: true,
        };
        assert_eq!(taken, Taken::OfMessage(expected));
        assert_eq!(view.take(at(0), &TimeZone::UTC), None, "once");
        // The next one starts anew, also for the same meeting.
        view.open(about(4 * HOUR, 5 * HOUR), at(0), &TimeZone::UTC);
        let shown = face(&view);
        assert_eq!((shown.answer, shown.note.as_str()), ("tentative", ""));
        assert_eq!(shown.times.date, "2026-12-17");
    }

    #[test]
    fn closed_without_sending_it_is_as_it_was_left() {
        let (mut view, _) = opened();
        move_days(&mut view, 1);
        view.set_note("Friday?");
        view.set_answer("declined");
        let left = face(&view);
        let same = about(4 * HOUR, 5 * HOUR + 30 * MINUTE);
        let asked = view.open(same, at(0), &TimeZone::UTC);
        assert!(asked.is_some(), "the calendar is asked again");
        assert_eq!(face(&view), left);
        view.open(about(6 * HOUR, 7 * HOUR), at(0), &TimeZone::UTC);
        assert_eq!(face(&view).note, "", "another meeting, another proposal");
    }

    #[test]
    fn the_calendar_is_asked_once_a_month_and_says_what_is_then() {
        let (mut view, asked) = opened();
        // From now to the end of the weeks that show December, and as long as the meeting lasts.
        let Command::Reading(ReadingCommand::QueryCalendar {
            request,
            from,
            until,
            ..
        }) = asked
        else {
            panic!("{asked:?}");
        };
        assert_eq!((request, from), (1, at(0)));
        assert_eq!(
            until,
            at(17 * DAY + 14 * HOUR + 90 * MINUTE),
            "Monday 4 January"
        );
        assert_eq!(move_days(&mut view, 1), None, "it is on its way");
        assert_eq!(
            (
                face(&view).availability,
                face(&view).availability_text.as_str()
            ),
            ("", "")
        );
        let told = |request, busy| Event::Reading(ReadingEvent::Calendar { request, busy });
        assert!(!view.apply(told(9, Ok(Vec::new()))), "somebody else's");
        let standup = busy("Stand-up", 29 * HOUR, 30 * HOUR);
        assert!(view.apply(told(1, Ok(vec![standup]))));
        assert!(!view.apply(told(1, Ok(Vec::new()))), "answered already");
        let shown = face(&view);
        assert_eq!(shown.availability, "conflict");
        assert_eq!(shown.availability_text, "Conflicts with Stand-up");
        set_time(&mut view, "16:00");
        assert_eq!(face(&view).availability_text, "You are free then");
        // Another month is another question; one that fails says nothing and is not repeated.
        let january = view.change(|times| times.move_month(1), at(0), &TimeZone::UTC);
        assert!(matches!(
            january,
            Some(Command::Reading(ReadingCommand::QueryCalendar {
                request: 2,
                ..
            }))
        ));
        let offline = Problem {
            reason: ProblemReason::Offline,
            details: String::new(),
        };
        assert!(view.apply(told(2, Err(offline))));
        assert_eq!(face(&view).availability, "");
        assert!(face(&view).ready, "it can be proposed all the same");
        assert_eq!(move_days(&mut view, 1), None);
        assert_eq!(move_days(&mut view, -31), None, "December is known");
        assert_eq!(face(&view).availability, "free");
    }

    #[test]
    fn the_clocks_change_and_the_meeting_stays_as_long() {
        let zone = TimeZone::get("Europe/Berlin").expect("a zone");
        let mut view = view();
        // On 28 March 2027 the clocks go from 2:00 to 3:00.
        view.open(about(4 * HOUR, 5 * HOUR), at(0), &zone);
        let change = |times: &mut TimesView| {
            times.choose_date("2027-03-28");
            times.set_time("1:30", &calendar(NOW));
        };
        view.change(change, at(0), &zone);
        let Some(Taken::OfMessage(taken)) = view.take(at(0), &zone) else {
            panic!("a proposal");
        };
        assert_eq!(taken.start.unix_millis(), 1_806_193_800_000, "00:30 UTC");
        assert_eq!(taken.end.unix_millis() - taken.start.unix_millis(), HOUR);
    }

    // ----- Of the calendar -----

    const KEY: Key = Key::Draft(7);

    /// The meeting on Thursday from 14:00 to 15:30, asked for in the calendar.
    fn of_calendar(wanted: Option<(i64, i64)>) -> OfCalendar {
        OfCalendar {
            key: KEY,
            start: at(4 * HOUR),
            end: at(5 * HOUR + 30 * MINUTE),
            wanted: wanted.map(|(start, end)| (at(start), at(end))),
            change: calendar_change::About {
                title: "Q1 planning".to_owned(),
                calendar: None,
                doing: Doing::Propose("Priya Raman".to_owned()),
                day: None,
                dropped: None,
                row: 3,
            },
            window: None,
        }
    }

    fn open_event(view: &mut ProposalView, about: OfCalendar) -> Option<Command> {
        view.open_event(about, at(0), &TimeZone::UTC)
    }

    #[test]
    fn a_meeting_of_the_calendar_starts_at_its_own_time() {
        let mut view = view();
        let asked = open_event(&mut view, of_calendar(None));
        let Some(Command::Calendar(CalendarCommand::QueryBusy {
            request: 1,
            key: KEY,
            from,
            until,
        })) = asked
        else {
            panic!("{asked:?}");
        };
        assert_eq!(from, at(0));
        assert_eq!(until, at(17 * DAY + 14 * HOUR + 90 * MINUTE));
        let shown = face(&view);
        assert_eq!(shown.summary, "It is Thursday 17 December, 14:00–15:30 now");
        assert!(!shown.ready);
        assert_eq!((shown.owner.as_str(), shown.row), ("calendar", 3));

        move_days(&mut view, 1);
        let told = |request, busy| Event::Calendar(CalendarEvent::Busy { request, busy });
        assert!(!view.apply(told(2, Some(Vec::new()))), "nobody asked that");
        assert!(view.apply(told(1, Some(vec![busy("Stand-up", 29 * HOUR, 30 * HOUR)]))));
        assert_eq!(face(&view).availability_text, "Conflicts with Stand-up");
        view.set_answer("declined");
        view.set_note(" Friday? ");
        let taken = view.take(at(0), &TimeZone::UTC);
        let act = Act::Answer {
            key: KEY,
            reply: Reply {
                note: "Friday?".to_owned(),
                proposes: Some((at(28 * HOUR), at(29 * HOUR + 30 * MINUTE))),
                ..Reply::new(Answer::Declined)
            },
        };
        let about = of_calendar(None).change;
        assert_eq!(
            taken,
            Some(Taken::OfCalendar {
                act,
                about,
                window: None,
            })
        );
        assert_eq!(view.take(at(0), &TimeZone::UTC), None, "once");
        assert_eq!((face(&view).owner.as_str(), face(&view).row), ("", -1));
    }

    #[test]
    fn a_calendar_that_cant_say_what_is_then_says_nothing() {
        let mut view = view();
        open_event(&mut view, of_calendar(None));
        move_days(&mut view, 1);
        let unknown = CalendarEvent::Busy {
            request: 1,
            busy: None,
        };
        assert!(view.apply(Event::Calendar(unknown)));
        let shown = face(&view);
        assert_eq!((shown.availability, shown.ready), ("", true));
    }

    #[test]
    fn a_dropped_meeting_starts_where_it_was_dropped() {
        let mut view = view();
        // On Friday at 16:15.
        let friday = (30 * HOUR + 15 * MINUTE, 31 * HOUR + 45 * MINUTE);
        open_event(&mut view, of_calendar(Some(friday)));
        let shown = face(&view);
        assert_eq!(shown.summary, "Friday 18 December, 16:15–17:45");
        assert!(shown.ready);
        // Dropped once more, what was written stays.
        view.set_note("Later?");
        view.set_answer("declined");
        let monday = (100 * HOUR, 101 * HOUR + 30 * MINUTE);
        open_event(&mut view, of_calendar(Some(monday)));
        let shown = face(&view);
        assert_eq!(shown.summary, "Monday 21 December, 14:00–15:30");
        assert_eq!((shown.note.as_str(), shown.answer), ("Later?", "declined"));
        // Opened by its button it is as it was left.
        open_event(&mut view, of_calendar(None));
        assert_eq!(face(&view), shown);
        // Another time of the meeting is another meeting.
        let moved = OfCalendar {
            start: at(6 * HOUR),
            end: at(7 * HOUR),
            ..of_calendar(None)
        };
        open_event(&mut view, moved);
        let shown = face(&view);
        assert_eq!((shown.note.as_str(), shown.answer), ("", "tentative"));
        assert_eq!(shown.summary, "It is Thursday 17 December, 16:00–17:00 now");
    }

    #[test]
    fn a_proposal_that_was_refused_is_as_it_was_when_it_is_opened_again() {
        let mut view = view();
        open_event(&mut view, of_calendar(None));
        move_days(&mut view, 1);
        view.set_answer("declined");
        view.set_note("Friday? ");
        let before = face(&view);
        assert!(view.take(at(0), &TimeZone::UTC).is_some());
        assert_eq!(face(&view).note, "");
        view.stays(&Key::Draft(8));
        assert_eq!(face(&view).note, "", "another meeting's");
        view.stays(&KEY);
        open_event(&mut view, of_calendar(None));
        assert_eq!(face(&view), before);
        // What was begun meanwhile is not written over.
        assert!(view.take(at(0), &TimeZone::UTC).is_some());
        view.open(about_message(), at(0), &TimeZone::UTC);
        view.stays(&KEY);
        assert_eq!((face(&view).owner.as_str(), &*face(&view).note), ("", ""));
        // Sent and not refused, the next one starts anew.
        open_event(&mut view, of_calendar(None));
        assert_eq!(face(&view).answer, "tentative");
    }

    #[test]
    fn a_dragged_end_proposes_another_length() {
        let mut view = view();
        open_event(&mut view, of_calendar(Some((4 * HOUR, 7 * HOUR))));
        let shown = face(&view);
        assert_eq!(shown.summary, "Thursday 17 December, 14:00–17:00");
        assert!(shown.ready, "it is longer than its own time");
        move_days(&mut view, 1);
        assert_eq!(face(&view).summary, "Friday 18 December, 14:00–17:00");
    }

    #[test]
    fn dropped_at_a_time_that_is_over_it_starts_at_its_own() {
        let mut view = view();
        open_event(&mut view, of_calendar(Some((-2 * HOUR, -30 * MINUTE))));
        let shown = face(&view);
        assert_eq!(shown.summary, "It is Thursday 17 December, 14:00–15:30 now");
        assert!(!shown.ready);
    }

    #[test]
    fn a_window_of_the_event_has_the_panel_itself() {
        let mut view = view();
        let mut about = of_calendar(None);
        about.window = Some(2);
        about.change.row = -1;
        open_event(&mut view, about);
        assert_eq!(
            (face(&view).owner.as_str(), face(&view).row),
            ("event-2", -1)
        );
        // A message's own meeting is another one, and goes the other way.
        let asked = view.open(about_message(), at(0), &TimeZone::UTC);
        assert!(matches!(
            asked,
            Some(Command::Reading(ReadingCommand::QueryCalendar {
                request: 2,
                ..
            }))
        ));
        assert_eq!(face(&view).owner, "");
        let late = CalendarEvent::Busy {
            request: 1,
            busy: Some(Vec::new()),
        };
        assert!(!view.apply(Event::Calendar(late)));
    }

    fn about_message() -> About {
        about(4 * HOUR, 5 * HOUR + 30 * MINUTE)
    }

    #[test]
    fn only_what_the_calendar_has_is_handed_to_it() {
        let busy = CalendarEvent::Busy {
            request: 1,
            busy: None,
        };
        assert!(ProposalView::wants(&Event::Calendar(busy)));
        let told = ReadingEvent::Calendar {
            request: 1,
            busy: Ok(Vec::new()),
        };
        assert!(ProposalView::wants(&Event::Reading(told)));
        let other = Event::Calendar(CalendarEvent::NothingToDo { request: 1 });
        assert!(!ProposalView::wants(&other));
        assert!(!view().apply(other));
    }
}
