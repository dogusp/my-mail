//! The panel "Repeat". The event is on Wednesday 16 December 2026.

use my_mail_core::calendar::WhichWeek;

use super::super::calendar_rows::tests::day;
use super::super::when::tests::{NOW, calendar};
use super::*;

const WEDNESDAY: RepeatDay = RepeatDay::ALL[2];

fn view(rule: Option<RepeatRule>) -> RepeatView {
    RepeatView::new(rule.as_ref(), day(16), RepeatDay::Monday)
}

fn face(view: &RepeatView) -> Face {
    view.face(&calendar(NOW))
}

fn weekly(every: u32, ends: RepeatEnd) -> RepeatRule {
    RepeatRule {
        every,
        on: RepeatOn::Weeks {
            days: [WEDNESDAY].into_iter().collect(),
            starts: RepeatDay::Monday,
        },
        ends,
    }
}

fn chosen(choices: &Choices) -> Vec<&str> {
    let chosen = choices.0.iter().filter(|one| one.chosen);
    chosen.map(|one| one.text.as_str()).collect()
}

#[test]
fn it_begins_with_every_week_on_its_day() {
    let view = view(None);
    assert_eq!(view.take(), Some(weekly(1, RepeatEnd::Never)));
    let face = face(&view);
    assert_eq!((face.every_text.as_str(), face.unit_text), ("1", "week"));
    assert_eq!(chosen(&face.everies), ["1"]);
    assert_eq!(chosen(&face.units), ["week"]);
    assert_eq!(
        (face.ends, face.until_text.as_str()),
        ("never", "Never ends")
    );
    assert!(face.days_shown);
    let on: Vec<_> = face.days.0.iter().filter(|day| day.on).collect();
    assert_eq!(on.len(), 1);
    assert_eq!((on[0].letter, on[0].name), ("W", "Wednesday"));
    assert_eq!(face.days.0[0].name, "Monday");
    assert_eq!(face.summary, "Every Wednesday");
}

#[test]
fn the_week_begins_where_the_user_s_does() {
    let view = RepeatView::new(None, day(16), RepeatDay::ALL[6]);
    let face = face(&view);
    assert_eq!(face.days.0[0].name, "Sunday");
    assert_eq!(face.days.0[6].name, "Saturday");
}

#[test]
fn every_second_wednesday_until_march() {
    let mut view = view(None);
    view.set_every(1);
    let until = Day::new(2027, 3, 31).expect("a day");
    view.set_until(until);
    let face = face(&view);
    assert_eq!((face.unit_text, face.ends), ("weeks", "on"));
    assert_eq!(chosen(&face.untils), ["On a day…"]);
    assert_eq!(face.until_text, "Wed 31 March 2027");
    assert_eq!(
        face.summary,
        "Every second Wednesday, 8 times, until 31 March 2027"
    );
    assert_eq!(view.take(), Some(weekly(2, RepeatEnd::On(until))));
    // Not before it begins.
    view.set_until(day(1));
    assert_eq!(view.until(), day(16));
    assert_eq!(
        self::face(&view).summary,
        "Every second Wednesday, 1 time, until 16 December 2026"
    );
}

#[test]
fn a_week_without_a_day_is_not_taken() {
    let mut view = view(None);
    view.toggle_day(2);
    assert_eq!(view.take(), None);
    assert_eq!(face(&view).problem, "Choose a day.");
    assert_eq!(face(&view).summary, "");
    view.toggle_day(4);
    assert_eq!(face(&view).problem, "");
    assert!(view.take().is_some());
    // The days of a week mean nothing to a month.
    view.toggle_day(4);
    view.set_unit(2);
    assert_eq!(face(&view).problem, "");
    assert!(!face(&view).days_shown);
    view.toggle_day(9);
    view.set_every(99);
    view.set_unit(9);
    assert_eq!(view.rule().on, RepeatOn::MonthDay(16));
}

#[test]
fn it_ends_after_some_times() {
    let mut view = view(None);
    view.set_ends("after");
    assert_eq!(face(&view).until_text, "After 10 times");
    view.set_times(1);
    assert_eq!(face(&view).until_text, "After 1 time");
    assert_eq!(view.rule().ends, RepeatEnd::After(1));
    view.set_times(-3);
    assert_eq!(face(&view).times, 1);
    view.set_times(5_000);
    assert_eq!(face(&view).times, MOST_TIMES);
    view.set_ends("never");
    assert_eq!(view.rule().ends, RepeatEnd::Never);
}

#[test]
fn a_rule_of_another_kind_stays_what_it_is() {
    let third = RepeatRule {
        every: 15,
        on: RepeatOn::MonthWeekday(WhichWeek::Third, WEDNESDAY),
        ends: RepeatEnd::After(3),
    };
    let mut view = view(Some(third));
    assert_eq!(view.take(), Some(third));
    let shown = face(&view);
    // A number that is not among the usual ones stands there too.
    assert_eq!(shown.everies.0.len(), 13);
    assert_eq!(chosen(&shown.everies), ["15"]);
    view.set_unit(3);
    assert_eq!(view.rule().on, RepeatOn::YearDay(12, 16));
    view.set_unit(2);
    assert_eq!(view.rule().on, third.on, "it was only looked at");
}

#[test]
fn what_the_server_decides_is_not_counted() {
    let until = Day::new(2027, 6, 30).expect("a day");
    let of = |on, every, first| {
        let rule = RepeatRule {
            every,
            on,
            ends: RepeatEnd::On(until),
        };
        RepeatView::new(Some(&rule), first, RepeatDay::Monday).count(&rule, until)
    };
    assert_eq!(of(RepeatOn::MonthDay(31), 1, day(31)), None);
    assert_eq!(of(RepeatOn::MonthDay(16), 1, day(16)), Some(7));
    assert_eq!(of(RepeatOn::MonthDay(16), 3, day(16)), Some(3));
    assert_eq!(of(RepeatOn::Days, 7, day(16)), Some(29));
    assert_eq!(
        of(
            RepeatOn::MonthWeekday(WhichWeek::Last, WEDNESDAY),
            1,
            day(30)
        ),
        Some(7)
    );
    assert_eq!(of(RepeatOn::YearDay(12, 16), 1, day(16)), Some(1));
    // It begins on the first of its own days.
    assert_eq!(of(RepeatOn::MonthDay(20), 1, day(16)), Some(7));
}
