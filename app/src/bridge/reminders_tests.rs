//! The reminders. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::Place;
use my_mail_core::calendar::{Key, Look, Shape};

use super::super::calendar_rows::tests::{all_day, day, timed};
use super::super::when::tests::{NOW, american, calendar};
use super::*;

const MINUTE: i64 = 60_000;

fn at(minutes: i64) -> Timestamp {
    Timestamp::from_unix_millis(NOW + minutes * MINUTE)
}

const LOOK: Look = Look {
    swatch: 1,
    shape: Shape::Hexagon,
};

/// The stand-up in 15 minutes, for a quarter of an hour.
pub(in crate::bridge) fn reminder() -> Reminder {
    let snooze = |by, minutes| Snooze {
        by,
        until: at(minutes),
    };
    Reminder {
        key: Key::Draft(3),
        look: LOOK,
        title: "Weekly stand-up".to_owned(),
        time: OccurrenceTime::Timed(at(15), at(30)),
        countdown: Some(Countdown::StartsIn(15)),
        place: Place::default(),
        is_online: true,
        joins: true,
        ring: 1,
        snoozes: vec![
            snooze(SnoozeBy::FiveMinutes, 5),
            snooze(SnoozeBy::TenMinutes, 10),
            snooze(SnoozeBy::UntilStart, 15),
        ],
    }
}

fn said(time: OccurrenceTime, countdown: Option<Countdown>) -> (String, String) {
    let reminder = Reminder {
        time,
        countdown,
        ..reminder()
    };
    let calendar = calendar(NOW);
    (headline(&reminder, &calendar), detail(&reminder, &calendar))
}

#[test]
fn how_far_it_is_and_when() {
    let same_day = OccurrenceTime::Timed(at(15), at(30));
    for (time, countdown, expected) in [
        (
            same_day,
            Some(Countdown::StartsIn(15)),
            ("Starts in 15 min", "10:15–10:30 · Online"),
        ),
        (
            OccurrenceTime::Timed(at(120), at(180)),
            Some(Countdown::StartsAt),
            ("Starts at 12:00", "12:00–13:00 · Online"),
        ),
        (
            OccurrenceTime::Timed(at(-5), at(9)),
            Some(Countdown::EndsIn(9)),
            ("Now · ends in 9 min", "09:55–10:09 · Online"),
        ),
        (
            OccurrenceTime::Timed(at(-5), at(120)),
            Some(Countdown::EndsAt),
            ("Now · until 12:00", "09:55–12:00 · Online"),
        ),
        (
            timed(18, 9, 1),
            Some(Countdown::StartsAt),
            ("Starts tomorrow at 09:00", "Tomorrow 09:00–10:00 · Online"),
        ),
        (
            timed(24, 9, 1),
            Some(Countdown::StartsAt),
            (
                "Starts on Thursday 24 December at 09:00",
                "Thursday 24 December 09:00–10:00 · Online",
            ),
        ),
        (
            timed(20, 9, 1),
            Some(Countdown::StartsAt),
            ("Starts on Sunday at 09:00", "Sunday 09:00–10:00 · Online"),
        ),
        (
            timed(18, 22, 4),
            Some(Countdown::StartsAt),
            (
                "Starts tomorrow at 22:00",
                "Tomorrow, 22:00 – Saturday 19 December, 02:00 · Online",
            ),
        ),
        (
            timed(16, 9, 48),
            Some(Countdown::EndsAt),
            (
                "Now · until 09:00",
                "Wednesday 16 December, 09:00 – Tomorrow, 09:00 · Online",
            ),
        ),
        (
            all_day(18, 19),
            None,
            ("Starts tomorrow", "Tomorrow, all day · Online"),
        ),
        (all_day(17, 18), None, ("Today", "Today, all day · Online")),
        (
            all_day(20, 21),
            None,
            ("Starts on Sunday", "Sunday 20 December, all day · Online"),
        ),
        (
            all_day(24, 26),
            None,
            (
                "Starts on Thursday 24 December",
                "Thursday 24 December – Friday 25 December · Online",
            ),
        ),
    ] {
        let (first, second) = said(time, countdown);
        assert_eq!((first.as_str(), second.as_str()), expected);
    }
}

#[test]
fn its_place_is_with_its_time() {
    let mut there = reminder();
    there.is_online = false;
    assert_eq!(detail(&there, &calendar(NOW)), "10:15–10:30");
    there.place.room = "Room 4".to_owned();
    assert_eq!(detail(&there, &calendar(NOW)), "10:15–10:30 · Room 4");
}

#[test]
fn the_day_an_event_is_shown_on() {
    let shown = |time| day_to_show(time, at(0), &calendar(NOW));
    assert_eq!(shown(timed(18, 9, 1)), Some(day(18)));
    assert_eq!(shown(timed(15, 9, 72)), Some(day(17)), "it goes on");
    assert_eq!(shown(all_day(14, 19)), Some(day(17)));
    assert_eq!(shown(all_day(21, 22)), Some(day(21)));
}

#[test]
fn it_is_put_off_in_the_ways_there_are() {
    let mut view = ReminderView::default();
    assert_eq!(
        view.snoozes(&calendar(NOW)),
        [] as [crate::bridge::reminders_view::Choice; 0]
    );
    assert_eq!((view.done(), view.snooze("5")), (None, None));
    view.told(Some(Box::new(reminder())));
    let lines = view.snoozes(&calendar(NOW));
    let lines: Vec<_> = lines
        .iter()
        .map(|line| (line.id, line.text, line.note.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("5", "5 minutes", "10:05"),
            ("10", "10 minutes", "10:10"),
            ("start", "When it starts", "10:15"),
        ]
    );
    assert_eq!(view.snoozes(&american(NOW))[0].note, "10:05 AM");
    let act = |act| {
        Some(CalendarCommand::Remind {
            key: Key::Draft(3),
            act,
        })
    };
    assert_eq!(view.done(), act(RemindAct::Done));
    for (id, by) in [
        ("5", SnoozeBy::FiveMinutes),
        ("10", SnoozeBy::TenMinutes),
        ("start", SnoozeBy::UntilStart),
    ] {
        assert_eq!(view.snooze(id), act(RemindAct::Snooze(by)));
    }
    assert_eq!(view.snooze("60"), None);
    // It has begun: it can't be put off until its start any more.
    let mut begun = reminder();
    begun.snoozes.pop();
    view.told(Some(Box::new(begun)));
    assert_eq!(view.snooze("start"), None);
    view.told(None);
    assert_eq!(view.done(), None);
}

fn missed(title: &str, time: OccurrenceTime, phase: EventPhase) -> MissedReminder {
    MissedReminder {
        key: Key::Draft(9),
        look: LOOK,
        title: title.to_owned(),
        time,
        phase,
        joins: false,
    }
}

fn list(missed: Vec<MissedReminder>) -> MissedView {
    let mut view = MissedView::default();
    view.told(missed);
    view
}

#[test]
fn what_came_while_it_was_closed() {
    use EventPhase::{Ahead, Now};
    let mut stand_up = missed(
        "Platform stand-up",
        OccurrenceTime::Timed(at(0), at(15)),
        Now,
    );
    stand_up.joins = true;
    let view = list(vec![
        missed("Release week 2.4", all_day(14, 20), Now),
        stand_up,
        missed("", timed(17, 17, 1), Ahead),
    ]);
    assert_eq!(view.title(), "3 reminders came while my-mail was closed");
    let rows = view.rows(&calendar(NOW));
    let said: Vec<_> = rows
        .iter()
        .map(|row| (row.title.as_str(), row.time.as_str(), row.joinable))
        .collect();
    assert_eq!(
        said,
        [
            ("Release week 2.4", "All day, until Saturday", false),
            ("Platform stand-up", "Now, until 10:15", true),
            ("(No title)", "Today, 17:00", false),
        ]
    );
    assert_eq!((rows[0].shape, rows[0].colour), ("hexagon", "orange"));
    let join = CalendarCommand::Join {
        key: Key::Draft(9),
        window: ParentWindow::none(),
    };
    assert_eq!(view.join(1, ParentWindow::none()), Some(join));
    for row in [0, 3, -1] {
        assert_eq!(view.join(row, ParentWindow::none()), None);
    }
    // The first goes on since Monday: its day is today.
    assert_eq!(view.day(at(0), &calendar(NOW)), Some(day(17)));
}

#[test]
fn when_each_of_them_is() {
    use EventPhase::{Ahead, Now};
    for (time, phase, expected) in [
        (timed(17, 8, 17), Now, "Now, until 01:00"),
        (timed(16, 9, 72), Now, "Now, until Saturday"),
        (timed(16, 9, 48), Now, "Now, until 09:00"),
        (timed(16, 9, 240), Now, "Now, until Saturday 26 December"),
        (timed(18, 9, 1), Ahead, "Tomorrow, 09:00"),
        (timed(20, 9, 1), Ahead, "Sunday 20 December, 09:00"),
        (all_day(17, 18), Now, "Today, all day"),
        (all_day(16, 19), Now, "All day, until tomorrow"),
        (all_day(16, 25), Now, "All day, until Thursday 24 December"),
        (all_day(18, 19), Ahead, "Tomorrow, all day"),
    ] {
        let view = list(vec![missed("Workshop", time, phase)]);
        assert_eq!(view.rows(&calendar(NOW))[0].time, expected);
    }
}

/// What the user asked for in the notification comes first, and "Got it" is about the list that is on the screen.
#[test]
fn those_without_a_notification_of_their_own() {
    let here = calendar(NOW);
    let mut view = list(vec![missed("Dentist", timed(17, 17, 1), EventPhase::Ahead)]);
    assert_eq!(
        (view.kind(), view.got_it()),
        ("missed", CalendarCommand::GotIt)
    );
    let mut call = missed("Call", timed(18, 9, 1), EventPhase::Ahead);
    (call.key, call.joins) = (Key::Draft(11), true);
    view.told_more(vec![
        call,
        missed("Review", timed(18, 11, 1), EventPhase::Ahead),
    ]);
    assert_eq!(view.title(), "2 more reminders");
    assert_eq!(
        (view.kind(), view.got_it()),
        ("more", CalendarCommand::GotMore)
    );
    let titles: Vec<_> = view.rows(&here).into_iter().map(|row| row.title).collect();
    assert_eq!(titles, ["Call", "Review"]);
    assert_eq!(view.day(at(0), &here), Some(day(18)));
    let join = CalendarCommand::Join {
        key: Key::Draft(11),
        window: ParentWindow::none(),
    };
    assert_eq!(view.join(0, ParentWindow::none()), Some(join));
    view.told_more(vec![missed("Review", timed(18, 11, 1), EventPhase::Ahead)]);
    assert_eq!(view.title(), "1 more reminder");
    // The other list is there again.
    view.told_more(Vec::new());
    assert_eq!(view.title(), "1 reminder came while my-mail was closed");
    assert_eq!(view.rows(&here)[0].title, "Dentist");
    assert_eq!(view.got_it(), CalendarCommand::GotIt);
}

#[test]
fn a_list_of_one_and_of_none() {
    let none = MissedView::default();
    assert_eq!(none.title(), "");
    assert_eq!(
        none.rows(&calendar(NOW)),
        [] as [crate::bridge::reminders_view::MissedRow; 0]
    );
    assert_eq!(none.day(at(0), &calendar(NOW)), None);
    let one = list(vec![missed("Dentist", timed(17, 17, 1), EventPhase::Ahead)]);
    assert_eq!(one.title(), "1 reminder came while my-mail was closed");
    assert_eq!(one.rows(&calendar(NOW)).len(), 1);
}
