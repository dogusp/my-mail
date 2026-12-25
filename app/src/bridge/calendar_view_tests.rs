//! What is asked of the core's calendar and what comes of its answers. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::{AccountKind, AccountTrouble, Timestamp};

use super::super::calendar_rows::tests::{all_day, day, row, shown, timed, wall, week};
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

struct Run {
    logic: CalendarLogic,
    calendar: Calendar,
    wall: Wall,
}

impl Run {
    /// The calendar is seen and has room.
    fn new() -> Self {
        let mut run = Self {
            logic: CalendarLogic::default(),
            calendar: calendar(NOW),
            wall: wall(),
        };
        run.logic.set_shown(true);
        assert_eq!(run.effects(), []);
        run.logic.set_room(7, 2, 5, false);
        assert_eq!(run.asked(), Some((1, View::WorkWeek, Goal::Here)));
        run
    }

    fn effects(&mut self) -> Vec<Effect> {
        self.logic.take_effects()
    }

    /// What is asked for, and nothing else.
    fn asked(&mut self) -> Option<(u64, View, Goal)> {
        match self.effects().as_slice() {
            [
                Effect::Send(CalendarCommand::Show {
                    request,
                    view,
                    goal,
                    ..
                }),
            ] => Some((*request, *view, *goal)),
            [] => None,
            other => panic!("{other:?}"),
        }
    }

    fn sent(&mut self) -> Vec<CalendarCommand> {
        let sent = self
            .effects()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Send(command) => Some(command),
                _ => None,
            });
        sent.collect()
    }

    fn hear(&mut self, event: CalendarEvent) -> bool {
        self.logic
            .apply(&Event::Calendar(event), &self.calendar, &self.wall)
    }

    fn show(&mut self, view: ShownView) -> bool {
        self.hear(CalendarEvent::Shown(Box::new(view)))
    }

    fn face(&self) -> Face {
        self.logic.face(&self.calendar, &self.wall)
    }
}

fn a_week() -> ShownView {
    let rows = vec![
        row(1, "Fair", all_day(15, 17)),
        row(2, "Lunch", timed(17, 12, 1)),
    ];
    shown(View::WorkWeek, &week(), rows, Room::Lines(5))
}

fn free(day: usize, from: u16, until: u16) -> Cursor {
    Cursor {
        day,
        minute: from,
        on: On::Free { from, until },
    }
}

#[test]
fn days_are_asked_for_once_there_is_room_and_somebody_looks() {
    let mut run = Run {
        logic: CalendarLogic::default(),
        calendar: calendar(NOW),
        wall: wall(),
    };
    run.logic.show_view("month");
    run.logic.set_room(5, 1, 3, false);
    assert_eq!(run.asked(), None);
    run.logic.set_shown(true);
    assert_eq!(run.asked(), Some((1, View::Month, Goal::Here)));
    // The same room, and being seen again, ask nothing.
    run.logic.set_room(5, 1, 3, false);
    run.logic.set_shown(true);
    assert_eq!(run.asked(), None);
    run.logic.set_shown(false);
    assert_eq!(run.effects(), [Effect::Send(CalendarCommand::Hide)]);
}

#[test]
fn every_step_is_a_request_of_its_own() {
    let mut run = Run::new();
    run.logic.go(-1, By::View);
    let earlier = Goal::Go {
        direction: Direction::Earlier,
        by: By::View,
    };
    assert_eq!(run.asked(), Some((2, View::WorkWeek, earlier)));
    run.logic.go(1, By::Month);
    let later = Goal::Go {
        direction: Direction::Later,
        by: By::Month,
    };
    assert_eq!(run.asked(), Some((3, View::WorkWeek, later)));
    run.logic.go_today();
    assert_eq!(run.asked(), Some((4, View::WorkWeek, Goal::Today)));
    run.logic.go_to(day(24));
    assert_eq!(run.asked(), Some((5, View::WorkWeek, Goal::Day(day(24)))));
    run.logic.show_view("nonsense");
    assert_eq!(run.asked(), None);
    // The agenda has the coming days and no others.
    run.logic.show_view("agenda");
    assert_eq!(run.asked(), Some((6, View::Agenda, Goal::Today)));
    run.logic.go(1, By::View);
    assert_eq!(run.asked(), None);
    run.logic.go_to(day(24));
    assert_eq!(run.asked(), Some((7, View::Day, Goal::Day(day(24)))));
}

#[test]
fn an_older_answer_is_dropped_and_the_same_number_comes_again() {
    let mut run = Run::new();
    assert_eq!(run.face().state, "loading");
    run.logic.go(1, By::View);
    let old = a_week();
    assert!(!run.show(old.clone()));
    assert_eq!(run.logic.pieces(), []);
    let new = ShownView { request: 2, ..old };
    assert!(run.show(new.clone()));
    assert_eq!(run.logic.pieces().len(), 2);
    let gone = ShownView {
        rows: Vec::new(),
        ..shown(View::WorkWeek, &week(), Vec::new(), Room::Lines(5))
    };
    assert!(run.show(ShownView { request: 2, ..gone }));
    assert_eq!(run.logic.pieces(), []);
    run.logic.set_shown(false);
    assert!(!run.show(new));
}

#[test]
fn a_week_is_written_down() {
    let mut run = Run::new();
    run.show(ShownView {
        chosen: Some(free(3, 600, 630)),
        ..a_week()
    });
    assert_eq!(run.effects(), [Effect::Reveal(600, true)]);
    let face = run.face();
    assert_eq!((face.state, face.view), ("ready", "work-week"));
    assert_eq!(
        (face.title.as_str(), face.week.as_str()),
        ("14–18 December 2026", "Week 51")
    );
    assert_eq!(
        (face.days.len(), face.weeks.len(), face.hours.len()),
        (5, 0, 24)
    );
    assert_eq!(
        (face.hours[8].as_str(), face.lanes, face.empty),
        ("08:00", 1, "")
    );
    assert_eq!(face.now, Some((3, 600, "10:00".to_owned())));
    assert_eq!(face.cursor, Some((3, 600, 630)));
    assert_eq!(face.cursor_spoken, "Thursday 17 December, 10:00. Free.");
    // It scrolls once, and not again when something changes.
    run.show(a_week());
    assert_eq!(run.effects(), []);
}

#[test]
fn a_week_without_today_begins_with_work() {
    let mut run = Run::new();
    run.show(ShownView {
        now: None,
        ..a_week()
    });
    assert_eq!(run.effects(), [Effect::Reveal(run.face().work.0, false)]);
    assert_eq!(run.face().now, None);
}

#[test]
fn nothing_is_said_only_when_it_is_known() {
    let mut run = Run::new();
    let empty = shown(View::WorkWeek, &week(), Vec::new(), Room::Lines(5));
    run.show(empty.clone());
    assert_eq!(run.face().empty, "Nothing this week.");
    let calendar = "1"
        .parse()
        .ok()
        .and_then(my_mail_core::CalendarId::from_raw);
    run.show(ShownView {
        not_here: calendar.into_iter().collect(),
        ..empty.clone()
    });
    assert_eq!(run.face().empty, "");
    run.show(ShownView {
        known: Known::Loading,
        ..empty
    });
    assert_eq!((run.face().state, run.face().empty), ("loading", ""));
}

#[test]
fn a_page_stands_there_when_nothing_is_here() {
    let mut run = Run::new();
    let of = |known, troubles| ShownView {
        known,
        troubles,
        ..shown(View::WorkWeek, &week(), Vec::new(), Room::Lines(5))
    };
    run.show(of(Known::Unavailable { offline: true }, Vec::new()));
    let face = run.face();
    assert_eq!(
        (face.state, face.page_note.as_str()),
        ("offline", "It loads when you're back online.")
    );
    assert!(run.effects().contains(&Effect::Announce(
        "Your calendar isn't on this computer yet. It loads when you're back online.".to_owned()
    )));
    run.logic.page_acted();
    assert_eq!(run.sent(), [CalendarCommand::Refresh]);

    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    run.logic.apply(
        &Event::Accounts(vec![work.clone()]),
        &run.calendar,
        &run.wall,
    );
    let trouble = |trouble| {
        vec![AccountTrouble {
            account: work.id,
            trouble,
        }]
    };
    let page = |run: &mut Run, what| {
        run.show(of(Known::Unavailable { offline: false }, trouble(what)));
        let face = run.face();
        (face.page_note, face.page_action)
    };
    assert_eq!(
        page(&mut run, Trouble::KeyringLocked),
        ("Your keyring is locked.".to_owned(), "Try again")
    );
    assert_eq!(
        page(&mut run, Trouble::SignInAgain),
        ("Work needs you to sign in again.".to_owned(), "")
    );
    assert_eq!(
        page(&mut run, Trouble::NoAnswer),
        (String::new(), "Try again")
    );

    run.show(of(Known::NoCalendar, Vec::new()));
    assert_eq!(
        (run.face().state, run.face().page_action),
        ("none", "Add a calendar account")
    );
    run.effects();
    run.logic.page_acted();
    assert_eq!(run.effects(), [Effect::AddAccount]);
}

#[test]
fn an_account_that_has_to_sign_in_has_a_bar() {
    let mut run = Run::new();
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    run.logic.apply(
        &Event::Accounts(vec![work.clone()]),
        &run.calendar,
        &run.wall,
    );
    let view = ShownView {
        known: Known::AsOf {
            read_at: Timestamp::from_unix_millis(NOW - 5_400_000),
            offline: false,
        },
        troubles: vec![AccountTrouble {
            account: work.id,
            trouble: Trouble::SignInAgain,
        }],
        ..a_week()
    };
    run.show(view);
    let bars = run.face().bars;
    assert_eq!(
        bars[0].text,
        "Sign in again to keep the calendars of Work up to date. This is as of 08:30."
    );
    run.effects();
    run.logic.bar_acted("somebody");
    assert_eq!(run.effects(), []);
    run.logic.bar_acted(&bars[0].id);
    assert_eq!(run.effects(), [Effect::SignIn(work.id)]);
}

#[test]
fn an_organisation_that_says_no_is_told_once() {
    let mut run = Run::new();
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    run.logic.apply(
        &Event::Accounts(vec![work.clone()]),
        &run.calendar,
        &run.wall,
    );
    let forbidden = ShownView {
        troubles: vec![AccountTrouble {
            account: work.id,
            trouble: Trouble::Forbidden,
        }],
        ..a_week()
    };
    let told = |run: &mut Run| {
        run.effects().into_iter().find_map(|effect| match effect {
            Effect::Tell(notice) => Some(notice.text),
            _ => None,
        })
    };
    run.show(forbidden.clone());
    assert_eq!(
        told(&mut run).as_deref(),
        Some("Work doesn't let my-mail use its calendar: your organisation decides that.")
    );
    run.show(forbidden.clone());
    assert_eq!(told(&mut run), None);
    run.show(a_week());
    run.show(forbidden);
    assert!(told(&mut run).is_some());
}

#[test]
fn the_keys_say_which_day_they_come_to() {
    let mut run = Run::new();
    run.show(ShownView {
        chosen: Some(free(3, 600, 630)),
        ..a_week()
    });
    run.effects();
    run.logic.press("down", 480);
    run.logic.press("sideways", 480);
    run.logic.stretch(1);
    assert_eq!(
        run.sent(),
        [
            CalendarCommand::Press {
                press: Press::Down,
                screen: 480
            },
            CalendarCommand::Stretch { longer: true }
        ]
    );
    run.hear(CalendarEvent::Chosen(free(3, 630, 660)));
    assert_eq!(run.effects(), [Effect::KeyMoved]);
    run.hear(CalendarEvent::Chosen(Cursor {
        day: 1,
        minute: 0,
        on: On::Event(0),
    }));
    assert_eq!(
        run.effects(),
        [
            Effect::Announce("Tuesday 15 December, no events.".to_owned()),
            Effect::KeyMoved
        ]
    );
    assert_eq!((run.logic.current(), run.face().cursor), (Some(0), None));
}

#[test]
fn the_pointer_chooses_a_time_without_the_view_moving() {
    let mut run = Run::new();
    run.show(a_week());
    run.effects();
    run.logic.press_time(3, 870);
    run.logic.pull_time(2_000);
    let point = |until| {
        CalendarCommand::Point(Pointed::Free {
            day: day(17),
            from: 870,
            until,
        })
    };
    assert_eq!(run.sent(), [point(870), point(1_440)]);
    run.hear(CalendarEvent::Chosen(free(3, 870, 1_440)));
    assert_eq!(run.effects(), []);
    run.logic.release_time();
    run.logic.pull_time(900);
    run.logic.press_time(9, 0);
    run.logic.press_time(-1, 0);
    assert_eq!(run.effects(), []);
}

#[test]
fn a_number_opens_the_list_of_its_day() {
    let mut run = Run::new();
    let rows = (0..5).map(|at| row(at, "Fair", all_day(15, 16))).collect();
    run.show(shown(View::WorkWeek, &week(), rows, Room::Lines(5)));
    run.effects();
    run.logic.open(0);
    assert!(matches!(
        run.sent().as_slice(),
        [CalendarCommand::Point(Pointed::Event { .. })]
    ));
    let more = run
        .logic
        .pieces()
        .iter()
        .position(|piece| piece.kind == "more-bars")
        .expect("a number");
    run.logic.open(more);
    let list = || Effect::Send(CalendarCommand::ListDay { day: Some(day(15)) });
    let point = Effect::Send(CalendarCommand::Point(Pointed::MoreBars(day(15))));
    assert_eq!(
        run.effects(),
        [point, list(), Effect::ListDay(day(15), true)]
    );
    run.hear(CalendarEvent::Chosen(Cursor {
        day: 1,
        minute: 0,
        on: On::MoreBars,
    }));
    run.effects();
    run.logic.open_chosen();
    assert_eq!(run.effects(), [list(), Effect::ListDay(day(15), true)]);
    run.logic.open(99);
    assert_eq!(run.effects(), []);
}

#[test]
fn a_narrow_month_opens_its_days() {
    let mut run = Run::new();
    run.logic.show_view("month");
    run.logic.set_room(1, 1, 5, true);
    run.effects();
    let days: Vec<Day> = (0..35).map(|ahead| day(1).plus(ahead - 1)).collect();
    run.show(ShownView {
        request: 3,
        ..shown(View::Month, &days, Vec::new(), Room::Marks)
    });
    run.effects();
    let face = run.face();
    assert!(face.marks);
    assert_eq!(
        (face.weeks.len(), face.week.as_str(), face.title.as_str()),
        (5, "", "30 Nov – 3 Jan")
    );
    run.logic.press_day(1);
    let point = Effect::Send(CalendarCommand::Point(Pointed::Day(day(1))));
    let list = Effect::Send(CalendarCommand::ListDay { day: Some(day(1)) });
    assert_eq!(
        run.effects(),
        [point.clone(), list, Effect::ListDay(day(1), false)]
    );
    run.logic.choose_day(1);
    assert_eq!(run.effects(), [point]);
    run.logic.open_day(1);
    assert_eq!(run.asked(), Some((4, View::Day, Goal::Day(day(1)))));
}

#[test]
fn the_hours_have_three_heights() {
    let mut run = Run::new();
    let height = |run: &Run| {
        (
            run.face().hour_height,
            run.face().can_grow,
            run.face().can_shrink,
        )
    };
    assert_eq!(height(&run), (48, true, false));
    assert!(run.logic.taller(1) && run.logic.taller(1) && !run.logic.taller(1));
    assert_eq!(height(&run), (96, false, true));
    assert!(run.logic.taller(-1));
    assert_eq!(height(&run).0, 72);
}

/// The titles of an account that was removed are not there for a moment when the calendar is opened again (ARCHITECTURE §9.14).
#[test]
fn nothing_stays_of_an_account_that_was_removed() {
    for is_seen in [true, false] {
        let mut run = Run::new();
        let (work, home) = (
            account(AccountKind::WorkOrSchool, "alex@example.com"),
            account(AccountKind::Personal, "alex@example.org"),
        );
        let hear = |run: &mut Run, accounts: Vec<_>| {
            run.logic
                .apply(&Event::Accounts(accounts), &run.calendar, &run.wall)
        };
        hear(&mut run, vec![work.clone(), home.clone()]);
        let mut view = a_week();
        for row in &mut view.rows {
            row.account = work.id;
        }
        view.rows[1].account = home.id;
        run.show(view);
        run.logic.set_shown(is_seen);
        // Another account's coming and going leaves it as it is.
        hear(&mut run, vec![work.clone(), home]);
        assert_eq!(run.logic.pieces().len(), 2);
        hear(&mut run, vec![work]);
        assert_eq!(run.logic.pieces(), []);
        run.logic.set_shown(true);
        assert_eq!(run.logic.pieces(), []);
        assert_eq!(run.face().state, "loading");
    }
}
