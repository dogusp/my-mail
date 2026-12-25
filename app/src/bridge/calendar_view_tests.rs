//! What is asked of the core's calendar and what comes of its answers. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::calendar::{
    CalendarRights, CalendarsStatus, EventId, ListedCalendar, Look, OccurrenceKey, Offers, Shape,
};
use my_mail_core::{AccountKind, AccountTrouble, OccurrenceTime, Timestamp};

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

/// The sentence offers what a click does, where there is a calendar for it.
#[test]
fn an_empty_view_says_how_to_begin() {
    let mut run = Run::new();
    let new = ListedCalendar {
        offers: Offers {
            is_for_new: true,
            ..Offers::default()
        },
        ..a_calendar(1, true)
    };
    assert!(run.hear(CalendarEvent::Calendars(vec![new])));
    for (view, words) in [
        (
            View::Week,
            "Nothing this week. Click a time to add something, or press Enter there.",
        ),
        (
            View::Month,
            "Nothing this month. Click a day to add something, or press Enter there.",
        ),
        (View::Day, ""),
    ] {
        run.show(shown(view, &week(), Vec::new(), Room::Lines(5)));
        assert_eq!(run.face().empty, words);
    }
    // In a narrow month a click opens the list of the day.
    run.logic.set_room(7, 1, 5, true);
    run.effects();
    let request = run.logic.request;
    run.show(ShownView {
        request,
        ..shown(View::Month, &week(), Vec::new(), Room::Marks)
    });
    assert_eq!(run.face().empty, "Nothing this month.");
}

fn a_calendar(number: i64, see_details: bool) -> ListedCalendar {
    ListedCalendar {
        id: CalendarId::from_raw(number).expect("a calendar"),
        account: AccountId::random(),
        name: "Mara".to_owned(),
        look: Look {
            swatch: 0,
            shape: Shape::Square,
        },
        is_hidden: false,
        is_main: false,
        is_opened: true,
        colleague: None,
        is_closed: false,
        waits: false,
        is_going: false,
        rights: CalendarRights {
            see_details,
            ..CalendarRights::default()
        },
        offers: Offers::default(),
    }
}

fn often(number: i64, title: &str, missing: MissingMeetings) -> SeriesInPart {
    SeriesInPart {
        event: EventId::from_raw(number).expect("an event"),
        title: my_mail_core::Subject::new(title),
        missing,
    }
}

/// The core says which series aren't in full before the view it is about. The bar is there only over days something is missing on.
#[test]
fn series_that_arent_shown_in_full_are_named() {
    let mut run = Run::new();
    let status = |in_part| {
        CalendarEvent::Status(CalendarsStatus {
            accounts: Vec::new(),
            in_part,
        })
    };
    let until = |date| MissingMeetings::After(timed(date, 9, 1));
    let window = |number| {
        Effect::Window(Key::Stored {
            event: EventId::from_raw(number).expect("an event"),
            occurrence: None,
        })
    };
    let backup = || often(7, "Backup check", until(15));
    assert!(run.hear(status(vec![backup(), often(8, "Later", until(18))])));
    run.show(a_week());
    run.effects();
    let bars = run.face().bars;
    let [bar] = bars.as_slice() else {
        panic!("{bars:?}");
    };
    assert_eq!(
        (bar.icon, bar.text.as_str(), bar.actions.as_slice()),
        (
            "info",
            "“Backup check” isn't shown after Tue 15 December, because it repeats very often.",
            &[BarAction::ShowEvent][..]
        )
    );
    assert_eq!(run.logic.bar_acted(&bar.id, "show", &run.wall), None);
    assert_eq!(run.effects(), [window(7)]);

    // Of these only some are missing, between two days.
    let key = |date| OccurrenceKey::Day(day(date));
    let among = |from, to| MissingMeetings::Among(key(from), key(to));
    run.hear(status(vec![
        often(9, " ", among(1, 14)),
        often(10, "Before", among(1, 13)),
        often(11, "After", among(19, 24)),
    ]));
    let bars = run.face().bars;
    assert_eq!(bars.len(), 1);
    assert_eq!(
        bars[0].text,
        "“(No title)” isn't shown in full, because it repeats very often."
    );

    let ping = || often(12, "Ping\u{202e}", until(14));
    run.hear(status(vec![backup(), often(9, "", until(16)), ping()]));
    let bars = run.face().bars;
    assert_eq!(
        (
            bars.len(),
            bars[0].text.as_str(),
            bars[0].actions.as_slice()
        ),
        (
            1,
            "3 series aren't shown in full, because they repeat very often.",
            &[BarAction::ShowWhich][..]
        )
    );
    let lines = run.logic.bar_acted(&bars[0].id, "which", &run.wall);
    let lines = lines.expect("a menu");
    let lines: Vec<(&str, &str)> = lines
        .iter()
        .map(|(id, title)| (id.as_str(), title.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("series-0", "Backup check"),
            ("series-1", "(No title)"),
            ("series-2", "Ping")
        ]
    );
    assert_eq!(run.effects(), []);
    // The menu is what it was opened as, though one is gone meanwhile.
    run.hear(status(vec![ping()]));
    run.logic.run_menu("series-1", &run.calendar, &run.wall);
    assert_eq!(run.effects(), [window(9)]);
    for nothing in ["series-3", "series-", "series-x"] {
        run.logic.run_menu(nothing, &run.calendar, &run.wall);
        assert_eq!(run.effects(), []);
    }
    run.hear(status(Vec::new()));
    assert_eq!(run.face().bars, []);
}

/// A series that was changed while it was cut has a bar until it is read or dismissed; what nobody can tell is a toast's.
#[test]
fn a_series_that_was_changed_while_it_was_cut_has_a_bar() {
    use super::super::calendar_since::tests::{after, change, on, these};
    use my_mail_core::calendar::{After, CutPart, CutSince, SinceCut};

    let mut run = Run::new();
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    let of_work = |after: After| After {
        account: work.id,
        ..after
    };
    run.logic.apply(
        &Event::Accounts(vec![work.clone()]),
        &run.calendar,
        &run.wall,
    );
    let later = these(SinceCut {
        called_off: vec![on(22)],
        ..SinceCut::default()
    });
    let earlier = these(SinceCut {
        put_back: vec![change(1, &[CutPart::Title])],
        ..SinceCut::default()
    });
    let all = vec![
        of_work(after(4, later.clone())),
        of_work(after(5, CutSince::CannotTell)),
        of_work(after(6, CutSince::Nothing)),
        of_work(after(7, earlier)),
        // Its account was removed.
        after(8, later),
    ];
    assert!(run.hear(CalendarEvent::After(all)));
    run.show(a_week());
    run.effects();
    let bars = run.face().bars;
    let said: Vec<_> = bars
        .iter()
        .map(|bar| (bar.id.as_str(), bar.icon, bar.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "split-4",
                "warning",
                "“Design review” was changed by somebody else while the series was split."
            ),
            (
                "split-7",
                "warning",
                "“Design review”: Microsoft changed earlier meetings when the series ended."
            ),
        ]
    );
    let buttons: Vec<_> = bars[0]
        .actions
        .iter()
        .map(|action| (action.id(), action.text(), action.kind()))
        .collect();
    assert_eq!(
        buttons,
        [
            ("what", "Show what", "secondary"),
            ("dismiss", "Dismiss", "link")
        ]
    );
    assert_eq!(run.logic.bar_acted("split-4", "what", &run.wall), None);
    assert_eq!(run.effects(), [Effect::ShowWhat(4)]);
    assert_eq!(run.face().bars.len(), 2, "it stays until it was read");
    for (bar, action) in [("split-5", "what"), ("split-9", "dismiss"), ("split-4", "")] {
        run.logic.bar_acted(bar, action, &run.wall);
        assert_eq!(run.effects(), []);
    }
    // It goes at once, before the core has written it down.
    run.logic.bar_acted("split-7", "dismiss", &run.wall);
    let seen = CalendarCommand::SeenCut { id: 7 };
    assert_eq!(run.effects(), [Effect::Send(seen)]);
    assert_eq!(run.face().bars.len(), 1);
    run.hear(CalendarEvent::After(Vec::new()));
    assert_eq!(run.face().bars, []);
}

/// Whatever the logic takes in is handed to it.
#[test]
fn every_event_it_takes_in_is_handed_to_it() {
    for event in [
        CalendarEvent::Shown(Box::new(a_week())),
        CalendarEvent::Chosen(free(3, 600, 630)),
        CalendarEvent::Calendars(Vec::new()),
        CalendarEvent::Status(CalendarsStatus::default()),
        CalendarEvent::After(Vec::new()),
    ] {
        assert!(CalendarLogic::wants(&Event::Calendar(event)));
    }
    assert!(CalendarLogic::wants(&Event::Accounts(Vec::new())));
    let other = CalendarEvent::Changes(Vec::new());
    assert!(!CalendarLogic::wants(&Event::Calendar(other.clone())));
    assert!(!Run::new().hear(other));
}

/// Of a colleague's time that is only known as taken there is nothing to fill a window with.
#[test]
fn time_that_is_only_taken_has_no_window() {
    let key = Key::Stored {
        event: EventId::from_raw(4).expect("an event"),
        occurrence: None,
    };
    for (sees, is_window) in [(true, true), (false, false)] {
        let mut run = Run::new();
        assert!(run.hear(CalendarEvent::Calendars(vec![a_calendar(1, sees)])));
        let mut busy = row(1, "Busy", timed(17, 12, 1));
        (busy.key, busy.calendar) = (key.clone(), CalendarId::from_raw(1));
        run.show(shown(View::WorkWeek, &week(), vec![busy], Room::Lines(5)));
        run.effects();
        run.logic.open_window(0);
        let effects = run.effects();
        let [Effect::Send(CalendarCommand::Point(_)), opened] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        let expected = if is_window {
            Effect::Window(key.clone())
        } else {
            Effect::Look(key.clone(), 0)
        };
        assert_eq!(*opened, expected);
    }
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
        (
            "The calendar server of Work doesn't answer.".to_owned(),
            "Try again"
        )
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
    assert_eq!(run.logic.bar_acted("somebody", "sign-in", &run.wall), None);
    assert_eq!(run.effects(), []);
    assert_eq!(
        (bars[0].icon, bars[0].actions.as_slice()),
        ("warning", &[BarAction::SignIn][..])
    );
    assert_eq!(run.logic.bar_acted(&bars[0].id, "sign-in", &run.wall), None);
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
    run.logic.stretch(1, &run.calendar, &run.wall);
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
    // Letting go begins an event there.
    run.logic.release_time(&run.calendar, &run.wall);
    let OccurrenceTime::Timed(start, _) = timed(17, 14, 1) else {
        panic!("it has a time")
    };
    let half_past = Timestamp::from_unix_millis(start.unix_millis() + 1_800_000);
    let time = OccurrenceTime::Timed(half_past, run.wall.start_of(day(18)));
    assert_eq!(run.effects(), [Effect::Quick(time, String::new())]);
    // A press that was taken away begins none.
    run.logic.press_time(3, 870);
    run.logic.let_go_time();
    run.logic.release_time(&run.calendar, &run.wall);
    assert_eq!(run.sent(), [point(870)]);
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
    run.logic.open_chosen(&run.calendar, &run.wall);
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
    assert!(face.week_numbers);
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
fn a_month_without_the_numbers_of_its_weeks() {
    let mut run = Run::new();
    run.logic.show_view("month");
    run.logic.set_room(1, 1, 5, true);
    run.effects();
    let days: Vec<Day> = (0..35).map(|ahead| day(1).plus(ahead - 1)).collect();
    run.show(ShownView {
        request: 3,
        week_numbers: false,
        ..shown(View::Month, &days, Vec::new(), Room::Marks)
    });
    let face = run.face();
    assert_eq!((face.days.len(), face.weeks.len()), (35, 0));
    assert!(!face.week_numbers);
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

#[test]
fn a_wide_month_begins_an_event_on_the_day() {
    let mut run = Run::new();
    run.logic.show_view("month");
    run.effects();
    let days: Vec<Day> = (0..35).map(|ahead| day(1).plus(ahead - 1)).collect();
    let view = shown(View::Month, &days, Vec::new(), Room::Lines(3));
    run.show(ShownView { request: 2, ..view });
    run.effects();
    run.logic.press_day(1);
    let point = Effect::Send(CalendarCommand::Point(Pointed::Day(day(1))));
    let time = OccurrenceTime::AllDay(day(1), day(2));
    assert_eq!(run.effects(), [point, Effect::Quick(time, String::new())]);
}

#[test]
fn an_event_opens_in_a_window_of_its_own() {
    let stored = Key::Stored {
        event: EventId::from_raw(4).expect("an event"),
        occurrence: None,
    };
    let mut rows = vec![
        row(1, "Fair", all_day(15, 17)),
        row(2, "Lunch", timed(17, 12, 1)),
    ];
    rows[1].key = stored.clone();
    let mut run = Run::new();
    run.show(shown(View::WorkWeek, &week(), rows, Room::Lines(5)));
    run.effects();
    let at = |run: &Run, wanted: &Key| {
        let pieces = run.logic.pieces();
        let found = pieces.iter().position(|piece| match &piece.key {
            PieceKey::Bar(key, _) | PieceKey::Timed(key, _) => key == wanted,
            _ => false,
        });
        found.expect("a piece")
    };
    let lunch = at(&run, &stored);
    run.logic.open_window(lunch);
    // The keys are on it then, as after a press.
    assert!(matches!(
        run.effects().as_slice(),
        [
            Effect::Send(CalendarCommand::Point(Pointed::Event { .. })),
            Effect::Window(key),
        ] if *key == stored
    ));
    // What is written and not sent has its form instead.
    let draft = Key::Draft(1);
    let fair = at(&run, &draft);
    run.logic.open_window(fair);
    assert!(matches!(
        run.effects().as_slice(),
        [Effect::Send(_), Effect::Look(key, _)] if *key == draft
    ));
    run.logic.open_window(99);
    assert_eq!(run.effects(), []);
}

#[test]
fn enter_looks_at_an_event_and_begins_one_in_free_time() {
    let mut run = Run::new();
    run.show(ShownView {
        chosen: Some(free(3, 600, 630)),
        ..a_week()
    });
    run.effects();
    run.logic.open_chosen(&run.calendar, &run.wall);
    assert!(matches!(run.effects().as_slice(), [Effect::Quick(..)]));
    run.hear(CalendarEvent::Chosen(Cursor {
        day: 3,
        minute: 720,
        on: On::Event(1),
    }));
    run.effects();
    run.logic.open_chosen(&run.calendar, &run.wall);
    let lunch = run.logic.current().and_then(|row| i32::try_from(row).ok());
    assert_eq!(
        run.effects(),
        [Effect::Look(Key::Draft(2), lunch.expect("a piece"))]
    );
}

/// The card and a reminder lead to their event, whether the calendar is on the screen or comes to it for this.
#[test]
fn an_event_from_outside_is_chosen_on_its_day() {
    let day = Day::new(2026, 12, 17).unwrap();
    let key = Key::Draft(1);
    let point = CalendarCommand::Point(Pointed::Event {
        key: key.clone(),
        day,
    });
    let mut run = Run {
        logic: CalendarLogic::default(),
        calendar: calendar(NOW),
        wall: wall(),
    };
    run.logic.show_chosen(key.clone(), day);
    assert_eq!(run.asked(), None, "nobody looks yet");
    run.logic.set_shown(true);
    assert_eq!(run.asked(), None, "and nothing has room");
    run.logic.set_room(5, 1, 3, false);
    assert_eq!(run.asked(), Some((1, View::Day, Goal::Day(day))));
    // Another room before the answer: the older answer chooses nothing.
    run.logic.set_room(4, 1, 3, false);
    assert_eq!(run.asked(), Some((2, View::Day, Goal::Day(day))));
    let mut view = a_week();
    view.request = 1;
    run.show(view.clone());
    assert!(!run.sent().contains(&point));
    view.request = 2;
    run.show(view.clone());
    assert!(run.sent().contains(&point));
    run.show(view.clone());
    assert!(!run.sent().contains(&point), "once");
    // The user goes elsewhere before it came.
    run.logic.show_chosen(key, day);
    run.logic.go_today();
    run.effects();
    view.request = 4;
    run.show(view);
    assert!(!run.sent().contains(&point));
}
