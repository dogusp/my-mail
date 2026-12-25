//! The words of the reminders (DESIGN §3.28, ARCHITECTURE §9.10): the one on the card, how it is put off, and the lists: of those that came
//! while my-mail was closed, and of those the desktop was only told the number of. Plain Rust, tested without Qt.

use my_mail_core::calendar::{
    CalendarCommand, MissedReminder, RemindAct, Reminder, Snooze, SnoozeBy,
};
use my_mail_core::{
    CalendarTime, Countdown, Day, EventPhase, OccurrenceTime, ParentWindow, Timestamp,
};

use super::agenda_text as words;
use super::calendar_text::shape;
use super::when::Calendar;

/// The time as the agenda's words take it.
fn time_of(time: OccurrenceTime) -> CalendarTime {
    match time {
        OccurrenceTime::Timed(start, end) => CalendarTime::Timed { start, end },
        OccurrenceTime::AllDay(first, until) => CalendarTime::AllDay { first, until },
    }
}

/// How many days `day` is after today.
fn ahead(day: Day, calendar: &Calendar) -> Option<i64> {
    let today = calendar.today()?;
    Some(i64::from(day.epoch_days()) - i64::from(today.epoch_days()))
}

/// The first line on the card: "Starts in 15 min", "Now · ends in 9 min"; further ahead "Starts at 15:00", "Starts tomorrow at 10:00", for whole
/// days "Starts tomorrow".
pub(crate) fn headline(reminder: &Reminder, calendar: &Calendar) -> String {
    match (reminder.time, reminder.countdown) {
        (OccurrenceTime::AllDay(first, _), _) => {
            starts(first, calendar).unwrap_or_else(|| "Today".to_owned())
        }
        (OccurrenceTime::Timed(..), Some(Countdown::StartsIn(minutes))) => {
            format!("Starts in {minutes} min")
        }
        (OccurrenceTime::Timed(start, _), None | Some(Countdown::StartsAt)) => {
            let day = calendar.day_of(start).and_then(|day| starts(day, calendar));
            let day = day.unwrap_or_else(|| "Starts".to_owned());
            format!("{day} at {}", calendar.time_of_day(start))
        }
        (OccurrenceTime::Timed(start, end), Some(left)) => {
            words::headline(left, (start, end), calendar)
        }
    }
}

/// "Starts tomorrow", "Starts on Thursday"; `None` for today.
fn starts(day: Day, calendar: &Calendar) -> Option<String> {
    match ahead(day, calendar)? {
        1 => Some("Starts tomorrow".to_owned()),
        days @ 2.. => Some(format!("Starts on {}", named(day, days, calendar))),
        _ => None,
    }
}

/// A day that comes in so many days: "Today", "Tomorrow", "Thursday"; a week on, its date.
fn named(day: Day, days: i64, calendar: &Calendar) -> String {
    words::heading(day, u8::try_from(days).unwrap_or(u8::MAX), calendar)
}

/// The line under the title: "10:00–10:15 · Online"; on another day "Tomorrow 10:00–10:15 · Online".
pub(crate) fn detail(reminder: &Reminder, calendar: &Calendar) -> String {
    let in_full = || words::when(time_of(reminder.time), None, calendar.today(), calendar);
    let time = match reminder.time {
        OccurrenceTime::AllDay(..) => in_full(),
        OccurrenceTime::Timed(start, end) => {
            let (first, last) = (calendar.day_of(start), calendar.day_of(end));
            let days = first.and_then(|day| ahead(day, calendar));
            match (first, days) {
                (Some(day), Some(days @ 1..)) if last == first => {
                    let day = named(day, days, calendar);
                    format!("{day} {}", words::span(start, end, calendar))
                }
                (_, Some(0) | None) => words::span(start, end, calendar),
                _ => in_full(),
            }
        }
    };
    let place = words::room_or_online(&reminder.place.room, reminder.is_online);
    if place.is_empty() {
        time
    } else {
        format!("{time} · {place}")
    }
}

/// The day an event is shown on: the one it begins on, and today while it goes on.
pub(crate) fn day_to_show(
    time: OccurrenceTime,
    now: Timestamp,
    calendar: &Calendar,
) -> Option<Day> {
    match time {
        OccurrenceTime::Timed(start, _) => calendar.day_of(start.max(now)),
        OccurrenceTime::AllDay(first, _) => {
            Some(calendar.today().map_or(first, |today| first.max(today)))
        }
    }
}

/// A line of the menu of "Snooze".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
    /// When it comes again: "09:55".
    pub(crate) note: String,
}

const fn snooze_id(by: SnoozeBy) -> &'static str {
    match by {
        SnoozeBy::FiveMinutes => "5",
        SnoozeBy::TenMinutes => "10",
        SnoozeBy::UntilStart => "start",
    }
}

fn choice(snooze: &Snooze, calendar: &Calendar) -> Choice {
    Choice {
        id: snooze_id(snooze.by),
        text: match snooze.by {
            SnoozeBy::FiveMinutes => "5 minutes",
            SnoozeBy::TenMinutes => "10 minutes",
            SnoozeBy::UntilStart => "When it starts",
        },
        note: calendar.time_of_day(snooze.until),
    }
}

/// What can be done with the reminder on the card.
#[derive(Debug, Default)]
pub(crate) struct ReminderView {
    reminder: Option<Box<Reminder>>,
}

impl ReminderView {
    pub(crate) fn told(&mut self, reminder: Option<Box<Reminder>>) {
        self.reminder = reminder;
    }

    /// The menu of "Snooze".
    pub(crate) fn snoozes(&self, calendar: &Calendar) -> Vec<Choice> {
        let snoozes = self.reminder.iter().flat_map(|reminder| &reminder.snoozes);
        snoozes.map(|snooze| choice(snooze, calendar)).collect()
    }

    /// Puts it off, in one of the ways there are now.
    pub(crate) fn snooze(&self, id: &str) -> Option<CalendarCommand> {
        let snoozes = &self.reminder.as_ref()?.snoozes;
        let snooze = snoozes.iter().find(|snooze| snooze_id(snooze.by) == id)?;
        self.act(RemindAct::Snooze(snooze.by))
    }

    /// The user is done with it.
    pub(crate) fn done(&self) -> Option<CalendarCommand> {
        self.act(RemindAct::Done)
    }

    fn act(&self, act: RemindAct) -> Option<CalendarCommand> {
        let key = self.reminder.as_ref()?.key.clone();
        Some(CalendarCommand::Remind { key, act })
    }
}

/// A row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissedRow {
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    pub(crate) title: String,
    /// "Now, until 10:15", "All day, until Friday", "Today, 17:30".
    pub(crate) time: String,
    pub(crate) joinable: bool,
}

/// The list on the screen. There is one at a time: what the user has just asked for comes before what came while my-mail was closed, which
/// is there again once they are done.
#[derive(Debug, Default)]
pub(crate) struct MissedView {
    missed: Vec<MissedReminder>,
    more: Vec<MissedReminder>,
}

impl MissedView {
    pub(crate) fn told(&mut self, missed: Vec<MissedReminder>) {
        self.missed = missed;
    }

    /// Those the user asked for in a notification.
    pub(crate) fn told_more(&mut self, more: Vec<MissedReminder>) {
        self.more = more;
    }

    fn is_more(&self) -> bool {
        !self.more.is_empty()
    }

    fn shown(&self) -> &[MissedReminder] {
        if self.is_more() {
            &self.more
        } else {
            &self.missed
        }
    }

    /// Which list it is: `more`, or `missed`.
    pub(crate) fn kind(&self) -> &'static str {
        if self.is_more() { "more" } else { "missed" }
    }

    /// "3 reminders came while my-mail was closed", or "5 more reminders" as the notification says.
    pub(crate) fn title(&self) -> String {
        match (self.shown().len(), self.is_more()) {
            (0, _) => String::new(),
            (1, false) => "1 reminder came while my-mail was closed".to_owned(),
            (count, false) => format!("{count} reminders came while my-mail was closed"),
            (1, true) => "1 more reminder".to_owned(),
            (count, true) => format!("{count} more reminders"),
        }
    }

    /// "Got it", about the list that is shown.
    pub(crate) fn got_it(&self) -> CalendarCommand {
        if self.is_more() {
            CalendarCommand::GotMore
        } else {
            CalendarCommand::GotIt
        }
    }

    pub(crate) fn rows(&self, calendar: &Calendar) -> Vec<MissedRow> {
        let rows = self.shown().iter().map(|missed| MissedRow {
            shape: shape(missed.look.shape),
            colour: missed.look.colour(),
            title: words::title(&missed.title, false),
            time: missed_time(missed, calendar),
            joinable: missed.joins,
        });
        rows.collect()
    }

    /// Joins the meeting of this row, where it has "Join".
    pub(crate) fn join(&self, row: i32, window: ParentWindow) -> Option<CalendarCommand> {
        let missed = self.shown().get(usize::try_from(row).ok()?)?;
        missed.joins.then(|| CalendarCommand::Join {
            key: missed.key.clone(),
            window,
        })
    }

    /// "Show the day": that of the first.
    pub(crate) fn day(&self, now: Timestamp, calendar: &Calendar) -> Option<Day> {
        day_to_show(self.shown().first()?.time, now, calendar)
    }
}

/// The day something goes on until, within a sentence: "tomorrow", "Friday"; a week on, its date.
fn until(day: Day, calendar: &Calendar) -> String {
    match ahead(day, calendar) {
        Some(1) => "tomorrow".to_owned(),
        Some(days @ 2..) => named(day, days, calendar),
        _ => calendar.date(day),
    }
}

fn missed_time(missed: &MissedReminder, calendar: &Calendar) -> String {
    let goes_on = missed.phase == EventPhase::Now;
    match missed.time {
        OccurrenceTime::Timed(_, end) if goes_on => {
            match calendar.day_of(end) {
                // The time alone would be taken for today's.
                Some(day) if ahead(day, calendar).is_some_and(|days| days > 1) => {
                    format!("Now, until {}", until(day, calendar))
                }
                _ => format!("Now, until {}", calendar.time_of_day(end)),
            }
        }
        OccurrenceTime::Timed(start, _) => {
            let time = calendar.time_of_day(start);
            let Some(day) = calendar.day_of(start) else {
                return time;
            };
            let day = match ahead(day, calendar) {
                Some(0) => "Today".to_owned(),
                Some(1) => "Tomorrow".to_owned(),
                _ => calendar.date(day),
            };
            format!("{day}, {time}")
        }
        OccurrenceTime::AllDay(_, end) => {
            let last = end.plus(-1);
            if goes_on && ahead(last, calendar).is_some_and(|days| days > 0) {
                format!("All day, until {}", until(last, calendar))
            } else if goes_on {
                "Today, all day".to_owned()
            } else {
                words::when(time_of(missed.time), None, calendar.today(), calendar)
            }
        }
    }
}

#[cfg(test)]
#[path = "reminders_tests.rs"]
pub(in crate::bridge) mod tests;
