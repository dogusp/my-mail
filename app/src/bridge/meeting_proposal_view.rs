//! What `MeetingProposal` shows and sends (DESIGN §3.13, ARCHITECTURE §9.6): another time for a meeting
//! somebody invited to, chosen in the month and the time of `time_choices_view.rs`, with what the
//! user's own calendar has then. Plain Rust, tested without Qt.
//!
//! The calendar is asked once for each month the chosen day is in, not for each day the keyboard
//! passes.

use std::collections::HashMap;

use my_mail_core::{
    Availability, BusyTime, Day, InvitationAnswer, MessageId, ReadingCommand, ReadingEvent,
    TimeZone, Timestamp, times,
};

use super::reading_text;
use super::time_choices_view::{Face as TimesFace, TimesView};
use super::when::Calendar;

const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;

/// The meeting it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct About {
    pub(crate) message: MessageId,
    pub(crate) start: Timestamp,
    pub(crate) end: Timestamp,
}

/// What is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub(crate) message: MessageId,
    pub(crate) answer: InvitationAnswer,
    pub(crate) start: Timestamp,
    pub(crate) end: Timestamp,
    pub(crate) note: String,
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
}

/// A month: its year and its number.
type Month = (i32, u8);

/// The proposal that is made.
#[derive(Debug)]
pub(crate) struct ProposalView {
    about: Option<About>,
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
    ) -> Option<ReadingCommand> {
        // The calendar may have changed.
        self.busy.clear();
        self.asked = None;
        if self.about.as_ref() != Some(&about) {
            self.answer = InvitationAnswer::Tentative;
            self.note.clear();
            self.times = TimesView::new(now, zone);
            let today = times::today(now, zone);
            if let Some((day, hour, minute)) = times::local(about.start, zone) {
                let day = if about.start > now {
                    day
                } else {
                    today.plus(1)
                };
                self.times.start_at(day, (hour, minute));
            }
            self.about = Some(about);
        }
        self.ask(now, zone)
    }

    /// Another day or time.
    pub(crate) fn change(
        &mut self,
        change: impl FnOnce(&mut TimesView),
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<ReadingCommand> {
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
    fn ask(&mut self, now: Timestamp, zone: &TimeZone) -> Option<ReadingCommand> {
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
        let until = until.saturating_add(length(about));
        self.request += 1;
        self.asked = Some(month);
        Some(ReadingCommand::QueryCalendar {
            request: self.request,
            message: about.message,
            from,
            until: Timestamp::from_unix_millis(until),
        })
    }

    /// Whether it changed anything.
    pub(crate) fn apply(&mut self, event: ReadingEvent) -> bool {
        match event {
            ReadingEvent::Calendar { request, busy } if request == self.request => {
                let Some(month) = self.asked.take() else {
                    return false;
                };
                self.busy.insert(month, busy.ok());
                true
            }
            _ => false,
        }
    }

    /// From when until when the meeting would be: as long as it is, whatever the clocks do meanwhile.
    /// `None` for no time, one that is over, and its own.
    fn span(&self, now: Timestamp, zone: &TimeZone) -> Option<(Timestamp, Timestamp)> {
        let about = self.about.as_ref()?;
        let start = self.times.moment(now, zone)?;
        if self.is_its_own(start) {
            return None;
        }
        Some((start, end_of(about, start)))
    }

    /// The picker has no seconds.
    fn is_its_own(&self, start: Timestamp) -> bool {
        self.about.as_ref().is_some_and(|about| {
            about.start.unix_millis().div_euclid(MINUTE) == start.unix_millis().div_euclid(MINUTE)
        })
    }

    fn availability(&self, start: Timestamp, end: Timestamp) -> Availability {
        match self.busy.get(&month_of(self.times.date())) {
            Some(Some(busy)) => Availability::among(busy, start, end),
            _ => Availability::Unknown,
        }
    }

    /// What is to be sent; after that, the next proposal starts anew.
    pub(crate) fn take(&mut self, now: Timestamp, zone: &TimeZone) -> Option<Proposal> {
        let (start, end) = self.span(now, zone)?;
        let message = self.about.take()?.message;
        Some(Proposal {
            message,
            answer: self.answer,
            start,
            end,
            note: std::mem::take(&mut self.note).trim().to_owned(),
        })
    }

    pub(crate) fn face(&self, calendar: &Calendar, now: Timestamp, zone: &TimeZone) -> Face {
        let times = self.times.face(calendar, now, zone);
        let span = self.span(now, zone);
        let moment = self.times.moment(now, zone);
        let summary = match (&self.about, moment) {
            (Some(about), Some(start)) => {
                let (when, _) = calendar.meeting(start, end_of(about, start));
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
        Face {
            times,
            summary,
            ready: span.is_some(),
            availability,
            availability_text,
            answer: reading_text::answer_id(self.answer),
            note: self.note.clone(),
        }
    }
}

fn length(about: &About) -> i64 {
    let length = about
        .end
        .unix_millis()
        .saturating_sub(about.start.unix_millis());
    length.clamp(MINUTE, 366 * DAY)
}

fn end_of(about: &About, start: Timestamp) -> Timestamp {
    Timestamp::from_unix_millis(start.unix_millis().saturating_add(length(about)))
}

#[cfg(test)]
mod tests {
    use my_mail_core::{Problem, ProblemReason};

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
        }
    }

    fn view() -> ProposalView {
        ProposalView::new(at(0), &TimeZone::UTC)
    }

    /// Of the meeting on Thursday from 14:00 to 15:30.
    fn opened() -> (ProposalView, ReadingCommand) {
        let mut view = view();
        let about = about(4 * HOUR, 5 * HOUR + 30 * MINUTE);
        let asked = view.open(about, at(0), &TimeZone::UTC).expect("a question");
        (view, asked)
    }

    fn face(view: &ProposalView) -> Face {
        view.face(&calendar(NOW), at(0), &TimeZone::UTC)
    }

    fn move_days(view: &mut ProposalView, days: i32) -> Option<ReadingCommand> {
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
        };
        assert_eq!(taken, expected);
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
        let ReadingCommand::QueryCalendar {
            request,
            from,
            until,
            ..
        } = asked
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
        let told = |request, busy| ReadingEvent::Calendar { request, busy };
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
            Some(ReadingCommand::QueryCalendar { request: 2, .. })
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
        let taken = view.take(at(0), &zone).expect("a proposal");
        assert_eq!(taken.start.unix_millis(), 1_806_193_800_000, "00:30 UTC");
        assert_eq!(taken.end.unix_millis() - taken.start.unix_millis(), HOUR);
    }
}
