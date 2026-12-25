//! The small month beside the views. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::calendar::{Cursor, On, RepeatDay, Room};

use super::super::calendar_rows::tests::{day, shown, week};
use super::super::calendar_settings_view::tests::preferences;
use super::super::when::tests::{NOW, american, calendar};
use super::*;

fn month(logic: &MonthLogic) -> Face {
    logic.face(&calendar(NOW))
}

/// The numbers of the days on screen.
fn band(face: &Face) -> Vec<&str> {
    let shown = face.cells.iter().filter(|cell| cell.shown);
    shown.map(|cell| cell.number.as_str()).collect()
}

fn at_cursor(face: &Face) -> &str {
    face.at_cursor().expect("the keys are on a day")
}

fn view(request: u64, view: View, days: &[Day]) -> ShownView {
    ShownView {
        request,
        ..shown(view, days, Vec::new(), Room::Lines(3))
    }
}

/// So many days from this one on.
fn from(first: Day, count: i32) -> Vec<Day> {
    (0..count).map(|ahead| first.plus(ahead)).collect()
}

fn on(year: u16, month: u8, date: u8) -> Day {
    Day::new(year, month, date).unwrap()
}

fn told(logic: &mut MonthLogic, view: &ShownView) {
    logic.told(view, &calendar(NOW));
}

#[test]
fn at_first_it_is_the_month_of_today() {
    let face = month(&MonthLogic::default());
    assert_eq!(face.title, "December 2026");
    assert_eq!(face.weekdays, ["M", "T", "W", "T", "F", "S", "S"]);
    assert_eq!(face.weeks, ["49", "50", "51", "52", "53"]);
    assert_eq!(face.cells.len(), 35);
    assert_eq!(band(&face), [""; 0]);
    let (first, last) = (&face.cells[0], &face.cells[34]);
    assert_eq!(
        (first.number.as_str(), first.outside, first.today),
        ("30", true, false)
    );
    assert_eq!(first.spoken, "Monday 30 November, week 49");
    assert_eq!((last.number.as_str(), last.outside), ("3", true));
    assert!(!face.cells[1].outside && !face.cells[31].outside);
    assert_eq!(face.cursor, 17);
    assert_eq!(at_cursor(&face), "Thursday 17 December, today, week 51");
    let today: Vec<usize> = (0..35).filter(|at| face.cells[*at].today).collect();
    assert_eq!(today, [17]);
}

/// Its weeks are the user's, as in the views.
#[test]
fn it_goes_by_the_user_s_week() {
    let mut logic = MonthLogic::default();
    let mut week = preferences();
    logic.follow(&week);
    assert_eq!(month(&logic), month(&MonthLogic::default()));
    week.week_starts = RepeatDay::Sunday;
    logic.follow(&week);
    let face = month(&logic);
    assert_eq!(face.weekdays, ["S", "M", "T", "W", "T", "F", "S"]);
    assert_eq!(
        (face.cells[0].number.as_str(), face.cells[0].outside),
        ("29", true)
    );
    assert_eq!(face.weeks.len(), 5);
    assert_eq!(logic.choose(0, &calendar(NOW)), Some(on(2026, 11, 29)));

    week.week_numbers = false;
    logic.follow(&week);
    logic.go_month(1, &calendar(NOW));
    logic.go_month(-1, &calendar(NOW));
    let face = month(&logic);
    assert_eq!(face.weeks, Vec::<String>::new());
    assert!(!at_cursor(&face).contains("week"), "{}", at_cursor(&face));
}

#[test]
fn nothing_is_said_of_a_month_without_days() {
    assert_eq!(Face::default().at_cursor(), None);
}

#[test]
fn a_month_can_need_six_weeks() {
    let mut logic = MonthLogic::default();
    for _ in 0..8 {
        logic.go_month(1, &calendar(NOW));
    }
    let face = month(&logic);
    assert_eq!(face.title, "August 2027");
    assert_eq!(face.cells.len(), 42);
    assert_eq!(face.weeks, ["30", "31", "32", "33", "34", "35"]);
}

#[test]
fn dates_are_said_as_the_desktop_writes_them() {
    let face = MonthLogic::default().face(&american(NOW));
    assert_eq!(at_cursor(&face), "Thursday, December 17, today, week 51");
}

#[test]
fn the_days_on_screen_are_marked() {
    let mut logic = MonthLogic::default();
    told(&mut logic, &view(1, View::WorkWeek, &week()));
    assert_eq!(band(&month(&logic)), ["14", "15", "16", "17", "18"]);
    // Today is one of them, so the keys stay there.
    assert_eq!(month(&logic).cursor, 17);
}

#[test]
fn it_goes_along_with_the_view_and_not_with_every_event() {
    let mut logic = MonthLogic::default();
    let here = view(1, View::WorkWeek, &week());
    told(&mut logic, &here);
    logic.go_month(1, &calendar(NOW));
    logic.go_month(1, &calendar(NOW));
    assert_eq!(month(&logic).title, "February 2027");
    assert_eq!(at_cursor(&month(&logic)), "Wednesday 17 February, week 7");
    assert_eq!(band(&month(&logic)), [""; 0]);
    // An event of the week changed: the same days come once more.
    told(&mut logic, &here);
    assert_eq!(month(&logic).title, "February 2027");
    // "Today" was pressed: the days are the same, and it is asked for them.
    told(&mut logic, &view(2, View::WorkWeek, &week()));
    assert_eq!(month(&logic).title, "December 2026");
    assert_eq!(month(&logic).cursor, 17);
    // An older answer is none.
    told(&mut logic, &view(1, View::Day, &[on(2027, 5, 3)]));
    assert_eq!(band(&month(&logic)), ["14", "15", "16", "17", "18"]);
    // Other days, without having been asked: the keys in the view went there.
    told(&mut logic, &view(2, View::Week, &from(on(2027, 1, 4), 7)));
    let face = month(&logic);
    assert_eq!(face.title, "January 2027");
    assert_eq!(at_cursor(&face), "Monday 4 January, week 1");
}

#[test]
fn a_week_in_two_months_turns_no_month() {
    let mut logic = MonthLogic::default();
    let days = from(on(2026, 12, 28), 7);
    told(&mut logic, &view(1, View::Week, &days));
    let face = month(&logic);
    assert_eq!(face.title, "December 2026");
    assert_eq!(band(&face), ["28", "29", "30", "31", "1", "2", "3"]);
    assert_eq!(at_cursor(&face), "Monday 28 December, week 53");
    // Coming from the other side it is January's.
    logic.go_month(1, &calendar(NOW));
    told(&mut logic, &view(2, View::Week, &days));
    let face = month(&logic);
    assert_eq!(face.title, "January 2027");
    assert_eq!(at_cursor(&face), "Friday 1 January, week 53");
}

#[test]
fn the_view_s_choice_is_where_the_keys_go() {
    let mut logic = MonthLogic::default();
    let mut next = view(1, View::Week, &from(day(21), 7));
    next.chosen = Some(Cursor {
        day: 2,
        minute: 600,
        on: On::Day,
    });
    told(&mut logic, &next);
    assert_eq!(at_cursor(&month(&logic)), "Wednesday 23 December, week 52");
}

#[test]
fn a_month_on_screen_is_that_month() {
    let mut logic = MonthLogic::default();
    let days = from(on(2026, 12, 28), 35);
    let january = ShownView {
        title: Title::Month(on(2027, 1, 1)),
        ..view(1, View::Month, &days)
    };
    // Days of December are in it, and it is January's all the same.
    told(&mut logic, &january);
    let face = month(&logic);
    assert_eq!(face.title, "January 2027");
    assert_eq!(at_cursor(&face), "Friday 1 January, week 53");
    assert_eq!(band(&face).len(), 35);
}

#[test]
fn days_that_go_on_after_the_month_do_not_lose_the_keys() {
    let mut logic = MonthLogic::default();
    // Chosen is a day that December's weeks don't have.
    let mut next = view(1, View::Agenda, &from(on(2026, 12, 31), 8));
    next.chosen = Some(Cursor {
        day: 5,
        minute: 0,
        on: On::Day,
    });
    told(&mut logic, &next);
    let face = month(&logic);
    assert_eq!(face.title, "January 2027");
    assert_eq!(at_cursor(&face), "Tuesday 5 January, week 1");
}

#[test]
fn the_keys_turn_the_month() {
    let now = calendar(NOW);
    let mut logic = MonthLogic::default();
    logic.move_cursor(7, &now);
    assert_eq!(at_cursor(&month(&logic)), "Thursday 24 December, week 52");
    logic.move_cursor(7, &now);
    logic.move_cursor(1, &now);
    let face = month(&logic);
    assert_eq!(face.title, "January 2027");
    assert_eq!(at_cursor(&face), "Friday 1 January, week 53");
    logic.move_cursor(-1, &now);
    assert_eq!(month(&logic).title, "December 2026");
    // The last day of a shorter month stands for the 31st.
    logic.go_month(-1, &now);
    assert_eq!(at_cursor(&month(&logic)), "Monday 30 November, week 49");
}

#[test]
fn a_chosen_day_is_the_day_to_go_to() {
    let now = calendar(NOW);
    let mut logic = MonthLogic::default();
    assert_eq!(logic.choose(24, &now), Some(day(24)));
    assert_eq!(month(&logic).cursor, 24);
    // One of the next month doesn't turn it under the pointer.
    assert_eq!(logic.choose(32, &now), Some(on(2027, 1, 1)));
    assert_eq!(month(&logic).title, "December 2026");
    assert_eq!(month(&logic).cursor, 32);
    // "Next month" is January all the same, and not February.
    logic.go_month(1, &now);
    assert_eq!(month(&logic).title, "January 2027");
    for nowhere in [-1, 42, i32::MAX] {
        assert_eq!(logic.choose(nowhere, &now), None);
    }
}

proptest::proptest! {
    /// Whatever the month and the day weeks begin with: whole weeks, one day after the other, and each day of the month once.
    #[test]
    fn every_day_of_a_month_stands_in_it_once(ahead in 0_i32..1_200, starts in 0_usize..7) {
        let now = calendar(NOW);
        let mut week = preferences();
        week.week_starts = RepeatDay::ALL[starts];
        let mut logic = MonthLogic::default();
        logic.follow(&week);
        for _ in 0..ahead {
            logic.go_month(1, &now);
        }
        let face = month(&logic);
        proptest::prop_assert_eq!(face.cells.len(), face.weeks.len() * 7);
        let days: Vec<Day> = (0..whole(face.cells.len()))
            .map(|at| logic.choose(at, &now).expect("a day"))
            .collect();
        for (before, after) in days.iter().zip(&days[1..]) {
            proptest::prop_assert_eq!(before.plus(1), *after);
        }
        let own: Vec<Day> = days
            .iter()
            .zip(&face.cells)
            .filter(|(_, cell)| !cell.outside)
            .map(|(day, _)| *day)
            .collect();
        let (first, last) = (own[0], own[own.len() - 1]);
        proptest::prop_assert_eq!((first.date().2, last.plus(1).date().2), (1, 1));
        proptest::prop_assert_eq!(last, first.plus(whole(own.len()) - 1));
        // There are five weeks at least, as in the month view; beyond them none is only of other months.
        proptest::prop_assert!(!face.cells[..7].iter().all(|cell| cell.outside));
        proptest::prop_assert!(days.len() >= 35);
        proptest::prop_assert!(days.len() == 35 || !face.cells[days.len() - 7..].iter().all(|cell| cell.outside));
    }
}

fn whole(count: usize) -> i32 {
    i32::try_from(count).expect("a few")
}

#[test]
fn it_ends_with_the_calendar() {
    let now = calendar(NOW);
    let mut logic = MonthLogic::default();
    logic.move_cursor(i32::MAX, &now);
    logic.go_month(i32::MAX, &now);
    let face = month(&logic);
    assert_eq!(face.title, "December 9999");
    assert_eq!(at_cursor(&face), "Friday 31 December, week 52");
    assert_eq!(logic.choose(41, &now), None);
}
