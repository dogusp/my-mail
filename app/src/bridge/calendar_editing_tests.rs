//! What the user does with the events of a view. Now is Thursday 17 December 2026, 10:00, and the week from Monday is shown.

use my_mail_core::Event;
use my_mail_core::calendar::{
    CalendarEvent, CalendarRights, Cursor, EventId, Room, Shape, ShownView, View,
};

use super::super::super::calendar_rows::tests::{all_day, day, row, shown, timed, wall, week};
use super::super::super::mail_data::tests::account;
use super::super::super::when::tests::{NOW, calendar};
use super::*;

const TEAM: i64 = 2;
const READ_ONLY: i64 = 1;

fn id(raw: i64) -> CalendarId {
    CalendarId::from_raw(raw).expect("a calendar")
}

fn key(raw: i64) -> Key {
    Key::Stored {
        event: EventId::from_raw(raw).expect("an event"),
        occurrence: None,
    }
}

fn free(day: usize, from: u16, until: u16) -> Cursor {
    Cursor {
        day,
        minute: from,
        on: On::Free { from, until },
    }
}

/// Lunch on Thursday from 12 to 13, a fair on Tuesday and Wednesday, and a holiday nobody can change on Friday.
fn a_week() -> ShownView {
    let of = |raw, title, time, calendar| Row {
        key: key(raw),
        calendar: Some(id(calendar)),
        ..row(raw, title, time)
    };
    let rows = vec![
        of(1, "Fair", all_day(15, 17), TEAM),
        of(2, "Lunch", timed(17, 12, 1), TEAM),
        of(3, "Holiday", timed(18, 12, 1), READ_ONLY),
        of(4, "Review", timed(17, 15, 1), TEAM),
    ];
    shown(View::WorkWeek, &week(), rows, Room::Lines(5))
}

struct Run {
    logic: CalendarLogic,
    calendar: Calendar,
    wall: Wall,
}

impl Run {
    fn new() -> Self {
        let mut run = Self {
            logic: CalendarLogic::default(),
            calendar: calendar(NOW),
            wall: wall(),
        };
        run.logic.set_shown(true);
        run.logic.set_room(7, 2, 5, false);
        let work = account(my_mail_core::AccountKind::WorkOrSchool, "alex@example.com");
        let listed = |raw, name: &str, change| ListedCalendar {
            id: id(raw),
            account: work.id,
            name: name.to_owned(),
            look: Look {
                swatch: 0,
                shape: Shape::Square,
            },
            is_hidden: false,
            is_main: raw == TEAM,
            is_opened: false,
            colleague: None,
            is_closed: false,
            waits: false,
            is_going: false,
            offers: my_mail_core::calendar::Offers::default(),
            rights: CalendarRights {
                add: change,
                change,
                delete: change,
                ..CalendarRights::default()
            },
        };
        let calendars = vec![
            listed(READ_ONLY, "Holidays", false),
            listed(TEAM, "Team", true),
        ];
        run.hear(&Event::Accounts(vec![work]));
        run.hear(&Event::Calendar(CalendarEvent::Calendars(calendars)));
        run.show(a_week());
        run
    }

    fn hear(&mut self, event: &Event) {
        self.logic.apply(event, &self.calendar, &self.wall);
    }

    fn show(&mut self, view: ShownView) {
        self.hear(&Event::Calendar(CalendarEvent::Shown(Box::new(view))));
        self.draw();
        self.logic.take_effects();
    }

    /// As the bridge does after every step.
    fn draw(&mut self) {
        self.logic.lay_out(&self.calendar, &self.wall);
    }

    fn choose(&mut self, row: usize, day: usize) {
        let on = On::Event(row);
        let cursor = Cursor { day, minute: 0, on };
        self.hear(&Event::Calendar(CalendarEvent::Chosen(cursor)));
        self.logic.take_effects();
    }

    fn piece(&self, title: &str) -> i32 {
        let is_it = |piece: &rows::Piece| piece.title == title && piece.held != "new";
        let place = self.logic.pieces().iter().position(is_it);
        i32::try_from(place.expect("the piece")).expect("a number")
    }

    fn held(&self) -> Vec<(&str, &str)> {
        let pieces = self.logic.pieces().iter();
        pieces
            .filter(|piece| !piece.held.is_empty())
            .map(|piece| (piece.title.as_str(), piece.held))
            .collect()
    }

    fn face(&self) -> EditFace {
        self.logic.edit_face(&self.calendar, &self.wall)
    }

    fn acts(&mut self) -> Vec<(Act, About)> {
        let effects = self.logic.take_effects();
        effects
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Act(act, about) => Some((act, about)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn only_what_the_calendar_lets_change_can_be_moved() {
    let run = Run::new();
    let movable =
        |title| run.logic.pieces()[usize::try_from(run.piece(title)).unwrap_or(0)].movable;
    assert_eq!(
        (movable("Lunch"), movable("Fair"), movable("Holiday")),
        ("move", "move", "")
    );
    let mut run = Run::new();
    run.logic.grab(run.piece("Holiday"), 4, 720, false);
    run.logic.drag_to(3, 720, false);
    assert!(!run.logic.is_held());
}

#[test]
fn the_pointer_moves_an_event_by_quarters_and_by_five_minutes() {
    let mut run = Run::new();
    run.logic.grab(run.piece("Lunch"), 3, 730, false);
    run.logic.drag_to(4, 792, false);
    run.draw();
    let face = run.face();
    assert!(face.dragging);
    assert_eq!(
        (face.day.as_str(), face.time.as_str()),
        ("Fri 18 December", "13:00–14:00")
    );
    assert_eq!(run.held(), [("Lunch", "lifted"), ("Lunch", "new")]);
    run.logic.drag_to(3, 736, true);
    assert_eq!(run.face().time, "12:05–13:05");
    run.logic.drop_held(&run.calendar, &run.wall);
    let acts = run.acts();
    let [
        (
            Act::Shift {
                key: moved,
                by: Shift::Pulled(pull),
            },
            about,
        ),
    ] = acts.as_slice()
    else {
        panic!("{acts:?}")
    };
    assert_eq!(
        (moved, pull.step, pull.is_end),
        (&key(2), Step::Five, false)
    );
    // On the same day the time alone is said.
    assert_eq!(about.dropped.as_deref(), Some("12:05"));
    assert_eq!(
        about.doing,
        Doing::Time("Thu 17 December, 12:05".to_owned())
    );
}

#[test]
fn the_lower_edge_makes_it_longer() {
    let mut run = Run::new();
    run.logic.grab(run.piece("Lunch"), 3, 780, true);
    run.logic.drag_to(3, 840, false);
    assert_eq!(run.face().time, "12:00–14:00");
    run.logic.put_back();
    run.draw();
    assert!(run.held().is_empty() && !run.face().dragging);
    assert_eq!(run.acts(), []);
}

#[test]
fn what_is_dropped_where_it_was_asks_nothing() {
    let mut run = Run::new();
    run.logic.grab(run.piece("Lunch"), 3, 730, false);
    run.logic.drop_held(&run.calendar, &run.wall);
    assert_eq!(run.acts(), []);
    assert!(!run.logic.is_held());
}

#[test]
fn a_dropped_event_stays_there_until_the_core_answered() {
    let mut run = Run::new();
    run.logic.grab(run.piece("Lunch"), 3, 720, false);
    run.logic.drag_to(4, 720, false);
    run.logic.drop_held(&run.calendar, &run.wall);
    assert_eq!(
        run.acts()[0].1.dropped.as_deref(),
        Some("Fri 18 December, 12:00")
    );
    run.draw();
    // Another view comes while the question is open, and nothing else can be taken meanwhile.
    run.show(a_week());
    assert_eq!(run.held().len(), 2);
    assert!(!run.face().dragging);
    run.logic.grab(run.piece("Review"), 3, 900, false);
    run.logic.drag_to(4, 900, false);
    assert_eq!(run.held(), [("Lunch", "lifted"), ("Lunch", "new")]);
    run.logic.landed();
    let mut moved = a_week();
    moved.rows[1].time = timed(18, 12, 1);
    run.show(moved);
    assert_eq!(run.held(), []);
}

#[test]
fn an_event_that_goes_while_it_is_held_is_let_go() {
    let mut run = Run::new();
    run.logic.grab(run.piece("Lunch"), 3, 720, false);
    run.logic.drag_to(4, 720, false);
    let mut view = a_week();
    view.rows.remove(1);
    run.show(shown(View::WorkWeek, &week(), view.rows, Room::Lines(5)));
    assert!(!run.logic.is_held());
    run.logic.drop_held(&run.calendar, &run.wall);
    assert_eq!(run.acts(), []);
}

#[test]
fn the_keys_move_an_event_and_say_where_it_is() {
    let mut run = Run::new();
    run.choose(1, 3);
    let press = |run: &mut Run, what| {
        run.logic.nudge(what, &run.calendar, &run.wall);
        match run.logic.take_effects().as_slice() {
            [Effect::Announce(words)] => words.clone(),
            [] => String::new(),
            other => panic!("{other:?}"),
        }
    };
    let words = press(&mut run, "later");
    assert!(
        words.ends_with(". Overlaps nothing. Enter to move it there, Escape to put it back."),
        "{words}"
    );
    for _ in 0..11 {
        press(&mut run, "later");
    }
    // Three hours later it is where the review is.
    let words = press(&mut run, "longer");
    assert!(words.contains("Overlaps with Review."), "{words}");
    press(&mut run, "day-after");
    press(&mut run, "nonsense");
    assert_eq!(run.face().day, "Fri 18 December");
    run.logic.drop_held(&run.calendar, &run.wall);
    let acts = run.acts();
    let [
        (
            Act::Shift {
                by: Shift::Nudged(nudges),
                ..
            },
            _,
        ),
    ] = acts.as_slice()
    else {
        panic!("{acts:?}")
    };
    assert_eq!((nudges.len(), nudges.last()), (14, Some(&Nudge::DayAfter)));
}

/// The week from Monday the 21st, with what the core has there.
fn next_week(rows: Vec<Row>) -> ShownView {
    let days: Vec<Day> = (21..=27).map(day).collect();
    shown(View::Week, &days, rows, Room::Lines(5))
}

/// The whole week of today, with its weekend.
fn whole_week() -> ShownView {
    let days: Vec<Day> = (14..=20).map(day).collect();
    shown(View::Week, &days, a_week().rows, Room::Lines(5))
}

impl Run {
    fn press(&mut self, what: &str) -> Vec<Effect> {
        self.logic.nudge(what, &self.calendar, &self.wall);
        self.draw();
        self.logic.take_effects()
    }

    /// The answer to a request.
    fn comes(&mut self, request: u64, view: ShownView) -> Vec<Effect> {
        let view = Box::new(ShownView { request, ..view });
        self.hear(&Event::Calendar(CalendarEvent::Shown(view)));
        self.logic.take_effects()
    }

    /// Lunch, taken by the keys on Thursday, is on Monday, and the view went there with it.
    fn lunch_on_monday(&mut self) {
        self.choose(1, 3);
        self.press("day-after");
        let request = asked_for(&self.press("day-after"), View::WorkWeek, day(19));
        let request = asked_for(&self.comes(request, a_week()), View::Week, day(19));
        self.comes(request, whole_week());
        self.press("day-after");
        let request = asked_for(&self.press("day-after"), View::Week, day(21));
        self.comes(request, next_week(Vec::new()));
    }
}

/// The request that asks for this day, which is all that happened.
fn asked_for(effects: &[Effect], to: View, on: Day) -> u64 {
    match effects {
        [
            Effect::Send(CalendarCommand::Show {
                request,
                view,
                goal: Goal::Day(day),
                ..
            }),
        ] if (*view, *day) == (to, on) => *request,
        other => panic!("{other:?}"),
    }
}

fn announced(effects: &[Effect]) -> &str {
    match effects {
        [Effect::Announce(words)] => words,
        other => panic!("{other:?}"),
    }
}

/// Nothing is put down where nobody sees it: past the days that are shown the view goes along, and says where the event is only then.
#[test]
fn the_view_goes_along_with_an_event_that_the_keys_move_past_its_days() {
    let mut run = Run::new();
    run.choose(1, 3);
    announced(&run.press("day-after"));
    let first = asked_for(&run.press("day-after"), View::WorkWeek, day(19));
    // Saturday is no day of work, so the whole week has to come.
    let second = asked_for(&run.comes(first, a_week()), View::Week, day(19));
    assert!(second > first);
    // The older answer comes once more.
    assert_eq!(run.comes(first, a_week()), []);
    assert!(run.logic.is_held());
    let effects = run.comes(second, whole_week());
    let words = announced(&effects);
    assert!(
        words.contains("19 December") && words.contains("Overlaps nothing."),
        "{words}"
    );
    assert_eq!(run.held(), [("Lunch", "lifted"), ("Lunch", "new")]);
    assert_eq!(run.face().day, "Sat 19 December");

    announced(&run.press("day-after"));
    let third = asked_for(&run.press("day-after"), View::Week, day(21));
    let dentist = Row {
        key: key(9),
        calendar: Some(id(TEAM)),
        ..row(9, "Dentist", timed(21, 12, 1))
    };
    let effects = run.comes(third, next_week(vec![dentist]));
    let words = announced(&effects);
    // Its own days are not shown any more, and what it overlaps is that of the new ones.
    assert!(words.contains("Overlaps with Dentist."), "{words}");
    assert_eq!(run.held(), [("Lunch", "new")]);
    assert_eq!(
        (run.face().day.as_str(), run.face().time.as_str()),
        ("Mon 21 December", "12:00–13:00")
    );
    // Among the days that are shown it is moved as before.
    announced(&run.press("earlier"));
}

#[test]
fn keys_that_come_faster_than_the_view_are_all_kept() {
    let mut run = Run::new();
    run.choose(1, 3);
    run.press("day-after");
    asked_for(&run.press("day-after"), View::WorkWeek, day(19));
    asked_for(&run.press("day-after"), View::WorkWeek, day(20));
    let last = asked_for(&run.press("day-after"), View::WorkWeek, day(21));
    let days: Vec<Day> = (21..=25).map(day).collect();
    let view = shown(View::WorkWeek, &days, Vec::new(), Room::Lines(5));
    announced(&run.comes(last, view));
    run.logic.drop_held(&run.calendar, &run.wall);
    let acts = run.acts();
    let [
        (
            Act::Shift {
                key: moved,
                by: Shift::Nudged(nudges),
            },
            about,
        ),
    ] = acts.as_slice()
    else {
        panic!("{acts:?}")
    };
    assert_eq!(
        (moved, nudges.as_slice()),
        (&key(2), &[Nudge::DayAfter; 4][..])
    );
    assert_eq!((about.title.as_str(), about.day), ("Lunch", Some(day(17))));
    assert_eq!(about.dropped.as_deref(), Some("Mon 21 December, 12:00"));
}

#[test]
fn what_was_put_down_on_another_day_is_chosen_there() {
    let mut run = Run::new();
    run.lunch_on_monday();
    run.logic.drop_held(&run.calendar, &run.wall);
    assert_eq!(run.acts().len(), 1);
    // The question is open, and it stays where it was put.
    run.draw();
    assert_eq!(run.held(), [("Lunch", "new")]);
    run.logic.landed();
    let request = asked_for(&run.logic.take_effects(), View::Week, day(21));
    let moved = Row {
        key: key(2),
        calendar: Some(id(TEAM)),
        ..row(2, "Lunch", timed(21, 12, 1))
    };
    let effects = run.comes(request, next_week(vec![moved]));
    let point = Pointed::Event {
        key: key(2),
        day: day(21),
    };
    assert_eq!(effects, [Effect::Send(CalendarCommand::Point(point))]);
    assert_eq!(run.held(), []);
}

#[test]
fn an_event_that_is_put_back_takes_the_view_home() {
    let home = |run: &mut Run| {
        // The view it was taken in, which has no weekend.
        let request = asked_for(&run.logic.take_effects(), View::WorkWeek, day(17));
        assert!(!run.logic.is_held());
        let point = Pointed::Event {
            key: key(2),
            day: day(17),
        };
        assert_eq!(
            run.comes(request, a_week()),
            [Effect::Send(CalendarCommand::Point(point))]
        );
        assert_eq!(run.held(), []);
    };
    // Escape.
    let mut run = Run::new();
    run.lunch_on_monday();
    run.logic.put_back();
    home(&mut run);
    // The question was answered with "Go back".
    run.lunch_on_monday();
    run.logic.drop_held(&run.calendar, &run.wall);
    assert_eq!(run.acts().len(), 1);
    run.logic.put_back();
    home(&mut run);
}

#[test]
fn the_keys_let_go_when_the_event_went_or_the_user_looks_elsewhere() {
    // It was deleted meanwhile, which its own days show.
    let mut run = Run::new();
    run.lunch_on_monday();
    let request = asked_for(&run.press("day-before"), View::Week, day(20));
    let mut view = whole_week();
    view.rows.remove(1);
    let view = shown(
        View::Week,
        &(14..=20).map(day).collect::<Vec<_>>(),
        view.rows,
        Room::Lines(5),
    );
    assert_eq!(run.comes(request, view), []);
    assert!(!run.logic.is_held());

    // Another day was asked for, which is not where it is.
    let mut run = Run::new();
    run.lunch_on_monday();
    run.logic.show_day(day(3));
    let request = asked_for(&run.logic.take_effects(), View::Day, day(3));
    let view = shown(View::Day, &[day(3)], Vec::new(), Room::Lines(5));
    let effects = run.comes(request, view);
    let says = |effect: &Effect| matches!(effect, Effect::Announce(_) | Effect::Send(_));
    assert!(!effects.iter().any(says), "{effects:?}");
    assert!(!run.logic.is_held());
}

#[test]
fn an_event_of_whole_days_is_seen_while_one_of_its_days_is() {
    let mut run = Run::new();
    run.choose(0, 1);
    // From Tuesday and Wednesday to Friday and Saturday.
    for _ in 0..3 {
        run.press("day-after");
    }
    assert_eq!(run.face().day, "Fri 18 December");
    let request = asked_for(&run.press("day-after"), View::WorkWeek, day(19));
    let request = asked_for(&run.comes(request, a_week()), View::Week, day(19));
    let effects = run.comes(request, whole_week());
    // What takes no time overlaps nothing, and that isn't said.
    assert!(!announced(&effects).contains("Overlaps"));
}

#[test]
fn keys_do_nothing_where_nothing_can_be_moved() {
    let mut run = Run::new();
    run.logic.nudge("later", &run.calendar, &run.wall);
    run.choose(2, 4);
    run.logic.nudge("later", &run.calendar, &run.wall);
    assert_eq!(run.logic.take_effects(), []);
    assert!(!run.logic.is_held());
}

#[test]
fn a_title_is_changed_in_place() {
    let mut run = Run::new();
    run.choose(1, 3);
    run.logic.rename(None);
    let lunch = usize::try_from(run.piece("Lunch")).ok();
    assert_eq!((run.face().row, run.face().text.as_str()), (lunch, "Lunch"));
    run.logic.accept_title("  ", &run.wall);
    assert_eq!(run.face().problem, "Give the event a title.");
    run.logic.accept_title(" Late lunch ", &run.wall);
    let acts = run.acts();
    let [(Act::Change { key: changed, wish }, about)] = acts.as_slice() else {
        panic!("{acts:?}")
    };
    assert_eq!(
        (changed, wish.title.as_deref()),
        (&key(2), Some("Late lunch"))
    );
    assert_eq!(
        (about.title.as_str(), &about.doing),
        ("Late lunch", &Doing::Change)
    );
    assert_eq!(run.face().row, None);
    // The same title changes nothing, Escape neither, and a holiday has no field.
    run.logic.rename(None);
    run.logic.accept_title("Lunch", &run.wall);
    run.logic.rename(None);
    run.logic.cancel_title();
    run.logic.accept_title("Other", &run.wall);
    run.logic.rename(Some(key(3)));
    assert_eq!((run.acts(), run.face().row), (Vec::new(), None));
}

#[test]
fn the_menu_has_what_can_be_done() {
    let mut run = Run::new();
    let ids = |lines: &[Line]| lines.iter().map(|line| line.id).collect::<Vec<_>>();
    let lunch = usize::try_from(run.piece("Lunch")).ok();
    let lines = run.logic.menu(lunch);
    assert_eq!(ids(&lines), ["edit", "rename", "move", "delete"]);
    let destructive: Vec<bool> = lines.iter().map(|line| line.destructive).collect();
    assert_eq!(destructive, [false, false, false, true]);
    let point = CalendarCommand::Point(Pointed::Event {
        key: key(2),
        day: day(17),
    });
    assert_eq!(run.logic.take_effects(), [Effect::Send(point)]);
    run.logic.run_menu("move", &run.calendar, &run.wall);
    assert_eq!(
        run.logic.take_effects(),
        [Effect::ChooseCalendar(key(2), Some(id(TEAM)))]
    );
    let holiday = usize::try_from(run.piece("Holiday")).ok();
    assert_eq!(ids(&run.logic.menu(holiday)), ["delete"]);
    run.logic.take_effects();
    run.logic.run_menu("delete", &run.calendar, &run.wall);
    assert_eq!(
        run.acts()[0].0,
        Act::Delete {
            key: key(3),
            note: String::new()
        }
    );
    assert_eq!(ids(&run.logic.menu(None)), ["new"]);
}

#[test]
fn a_draft_is_written_on_or_thrown_away() {
    let mut run = Run::new();
    let mut view = a_week();
    let draft = Row {
        meaning: Meaning::Draft,
        calendar: Some(id(TEAM)),
        ..row(9, "Offsite", timed(16, 9, 1))
    };
    let mut rows = view.rows.clone();
    rows.push(draft);
    view = shown(View::WorkWeek, &week(), rows, Room::Lines(5));
    run.show(view);
    let piece = usize::try_from(run.piece("Offsite")).ok();
    let ids = |lines: &[Line]| lines.iter().map(|line| line.id).collect::<Vec<_>>();
    // It can't be renamed or moved in place: nothing of it is in a calendar yet.
    assert_eq!(ids(&run.logic.menu(piece)), ["edit", "delete"]);
    run.logic.take_effects();
    run.logic.run_menu("edit", &run.calendar, &run.wall);
    assert_eq!(run.logic.take_effects(), [Effect::Form(Opening::Resume(9))]);
    run.logic.menu(piece);
    run.logic.take_effects();
    run.logic.run_menu("delete", &run.calendar, &run.wall);
    assert_eq!(
        run.logic.take_effects(),
        [Effect::Form(Opening::Drop(9, "Offsite".to_owned()))],
        "nothing is asked of the server"
    );
    // The key does the same.
    run.logic.delete(Some(Key::Draft(9)), &run.wall);
    assert_eq!(
        run.logic.take_effects(),
        [Effect::Form(Opening::Drop(9, "Offsite".to_owned()))]
    );
}

#[test]
fn an_event_goes_to_another_calendar() {
    let mut run = Run::new();
    run.logic
        .move_to(id(READ_ONLY), "Work · Holidays", Some(key(2)), &run.wall);
    let (act, about) = run.acts().remove(0);
    assert_eq!(
        act,
        Act::Move {
            key: key(2),
            to: id(READ_ONLY)
        }
    );
    assert_eq!(
        about.doing,
        Doing::Move {
            to: "Work · Holidays".to_owned(),
            series: false
        }
    );
    // Dropped on it in the left pane, and beside it.
    run.logic.grab(run.piece("Lunch"), 3, 720, false);
    run.logic.move_held_to(id(TEAM), &run.wall);
    let (act, about) = run.acts().remove(0);
    assert_eq!(
        act,
        Act::Move {
            key: key(2),
            to: id(TEAM)
        }
    );
    assert!(matches!(&about.doing, Doing::Move { to, .. } if to.ends_with(" · Team")));
    run.logic.grab(run.piece("Lunch"), 3, 720, false);
    run.logic.move_held_to(id(9), &run.wall);
    assert_eq!((run.acts(), run.logic.is_held()), (Vec::new(), false));
}

#[test]
fn a_new_event_begins_where_one_is() {
    let mut run = Run::new();
    let begun = |run: &mut Run| match run.logic.take_effects().as_slice() {
        [Effect::Quick(time, typed)] => (*time, typed.clone()),
        other => panic!("{other:?}"),
    };
    // Nothing is chosen: the next full hour.
    run.logic.begin_new("", None, &run.calendar, &run.wall);
    assert_eq!(begun(&mut run), (timed(17, 11, 1), String::new()));
    run.hear(&Event::Calendar(CalendarEvent::Chosen(free(1, 840, 960))));
    run.logic.take_effects();
    assert!(run.logic.type_title("l", &run.calendar, &run.wall));
    assert_eq!(begun(&mut run), (timed(15, 14, 2), "l".to_owned()));
    for text in ["", " ", "+", "ab"] {
        assert!(
            !run.logic.type_title(text, &run.calendar, &run.wall),
            "{text:?}"
        );
    }
    // The last half hour ends with the day.
    run.hear(&Event::Calendar(CalendarEvent::Chosen(free(
        1, 1_380, 1_440,
    ))));
    run.logic.take_effects();
    run.logic.begin_new("", None, &run.calendar, &run.wall);
    assert_eq!(begun(&mut run).0, timed(15, 23, 1));
}

/// The work week of Monday to Friday, with the keys where they begin, on its last day.
#[test]
fn at_the_weekend_a_new_event_is_for_today_and_not_for_the_friday_before() {
    let mut run = Run::new();
    // Saturday, as many hours into the day as `NOW` is.
    run.calendar = calendar(NOW + 2 * 24 * HOUR);
    run.show(ShownView {
        chosen: Some(free(4, 540, 570)),
        ..a_week()
    });
    let begun = |run: &mut Run| {
        run.logic.take_effects();
        run.logic.begin_new("", None, &run.calendar, &run.wall);
        match run.logic.take_effects().as_slice() {
            [Effect::Quick(time, _)] => *time,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(begun(&mut run), timed(19, 11, 1));
    // Who goes to the Friday means it.
    run.hear(&Event::Calendar(CalendarEvent::Chosen(free(4, 540, 600))));
    assert_eq!(begun(&mut run), timed(18, 9, 1));
    // The week after that, an older one is only shown because somebody went back to it.
    let mut run = Run::new();
    run.calendar = calendar(NOW + 9 * 24 * HOUR);
    run.show(ShownView {
        chosen: Some(free(4, 540, 600)),
        ..a_week()
    });
    assert_eq!(begun(&mut run), timed(18, 9, 1));
}

#[test]
fn a_new_event_stands_in_the_grid_while_it_is_written() {
    let mut run = Run::new();
    let new = |title: &str| NewEvent {
        time: timed(16, 9, 1),
        title: title.to_owned(),
        account: AccountId::random(),
        calendar: id(TEAM),
        look: Look {
            swatch: 0,
            shape: Shape::Square,
        },
    };
    run.logic.set_new(Some(new(" ")));
    run.draw();
    let title = |run: &Run| {
        let piece = run.logic.new_piece()?;
        Some((
            run.logic.pieces()[piece].title.clone(),
            run.logic.pieces()[piece].day,
        ))
    };
    assert_eq!(title(&run), Some(("(No title)".to_owned(), 2)));
    run.logic.set_new(Some(new("Lunch")));
    run.draw();
    assert_eq!(
        title(&run).map(|(title, _)| title).as_deref(),
        Some("Lunch")
    );
    // Nothing is dragged meanwhile.
    run.logic.grab(run.piece("Review"), 3, 900, false);
    assert!(!run.logic.is_held());
    run.logic.set_new(None);
    run.draw();
    assert_eq!(run.logic.new_piece(), None);
}

#[test]
fn the_form_opens_for_a_new_meeting_and_for_an_event() {
    let mut run = Run::new();
    let new = |time| {
        Effect::Form(Opening::New {
            calendar: None,
            time,
            title: String::new(),
            with_people: true,
        })
    };
    // Nothing is chosen: the next full hour.
    run.logic.new_meeting(&run.calendar, &run.wall);
    assert_eq!(run.logic.take_effects(), [new(timed(17, 11, 1))]);
    run.hear(&Event::Calendar(CalendarEvent::Chosen(free(1, 840, 960))));
    run.logic.take_effects();
    run.logic.new_meeting(&run.calendar, &run.wall);
    assert_eq!(run.logic.take_effects(), [new(timed(15, 14, 2))]);

    let lunch = usize::try_from(run.piece("Lunch")).ok();
    run.logic.menu(lunch);
    run.logic.take_effects();
    run.logic.run_menu("edit", &run.calendar, &run.wall);
    assert_eq!(
        run.logic.take_effects(),
        [Effect::Form(Opening::Edit {
            key: key(2),
            title: "Lunch".to_owned(),
        })]
    );
}
