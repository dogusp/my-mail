//! The time of a form. Wednesday is 16 December 2026.

use super::super::calendar_rows::tests::{day, wall};
use super::super::when::tests::{NOW, calendar};
use super::*;

/// From `from` on one day to `until` on another, on the clock of New York.
pub(in crate::bridge) fn timed(
    first: u8,
    from: HourMinute,
    last: u8,
    until: HourMinute,
) -> EventTime {
    let clock = || EventClock::Zone("America/New_York".to_owned());
    EventTime::Timed {
        start: (at(day(first), from).expect("a start"), clock()),
        end: (at(day(last), until).expect("an end"), clock()),
    }
}

fn whole(first: u8, until: u8) -> EventTime {
    EventTime::AllDay {
        first: day(first),
        until: day(until),
    }
}

#[test]
fn another_start_keeps_the_length() {
    let time = timed(16, (11, 0), 16, (12, 30));
    assert_eq!(
        starting(&time, (14, 0)),
        Some(timed(16, (14, 0), 16, (15, 30)))
    );
    // Over midnight, and back.
    let late = starting(&time, (23, 0)).expect("a time");
    assert_eq!(late, timed(16, (23, 0), 17, (0, 30)));
    assert_eq!(starting(&late, (11, 0)), Some(time));
    assert_eq!(starting(&whole(16, 17), (9, 0)), None);
}

#[test]
fn an_end_after_midnight_is_on_the_next_day_once_all_of_it_is_written() {
    let dinner = timed(16, (19, 0), 16, (22, 0));
    assert_eq!(
        ending(&dinner, (1, 0), true),
        Some(timed(16, (19, 0), 17, (1, 0)))
    );
    assert_eq!(
        ending(&dinner, (0, 0), true),
        Some(timed(16, (19, 0), 17, (0, 0)))
    );
    // The first digit of "11:30".
    let morning = timed(16, (11, 0), 16, (12, 0));
    let typed = ending(&dinner, (1, 0), false).expect("a time");
    assert_eq!(typed, timed(16, (19, 0), 16, (1, 0)));
    assert!(ends_early(&typed, &wall()));
    // In the morning an earlier time is a mistake, not the next day.
    let wrong = ending(&morning, (10, 0), true).expect("a time");
    assert_eq!(wrong, timed(16, (11, 0), 16, (10, 0)));
    assert!(ends_early(&wrong, &wall()));
    assert_eq!(length(&wrong, &wall()), None);
    // And back from the night.
    let night = timed(16, (19, 0), 17, (1, 0));
    assert_eq!(ending(&night, (22, 0), true), Some(dinner));
}

#[test]
fn the_end_of_several_days_stays_on_its_day() {
    let fair = timed(16, (9, 0), 18, (17, 0));
    assert_eq!(
        ending(&fair, (8, 0), true),
        Some(timed(16, (9, 0), 18, (8, 0)))
    );
    assert_eq!(ending(&whole(16, 17), (8, 0), true), None);
}

#[test]
fn a_day_moves_all_of_it_or_only_its_end() {
    let night = timed(16, (19, 0), 17, (1, 0));
    assert_eq!(
        on_day(&night, End::Start, day(20)),
        Some(timed(20, (19, 0), 21, (1, 0)))
    );
    assert_eq!(
        on_day(&night, End::Finish, day(19)),
        Some(timed(16, (19, 0), 19, (1, 0)))
    );
    assert_eq!(
        on_day(&whole(16, 19), End::Start, day(20)),
        Some(whole(20, 23))
    );
    assert_eq!(
        on_day(&whole(16, 19), End::Finish, day(16)),
        Some(whole(16, 17))
    );
}

#[test]
fn whole_days_and_back_are_the_hours_there_were() {
    let time = timed(16, (11, 0), 16, (12, 0));
    let days = all_day(&time);
    assert_eq!(days, whole(16, 17));
    assert_eq!(with_hours(&days, Some(&time), &wall()), Some(time.clone()));
    // On the day that was chosen meanwhile.
    assert_eq!(
        with_hours(&whole(20, 21), Some(&time), &wall()),
        Some(timed(20, (11, 0), 20, (12, 0)))
    );
    let night = timed(16, (19, 0), 17, (1, 0));
    assert_eq!(all_day(&night), whole(16, 18));
    // What ends at midnight has nothing of the next day.
    let evening = timed(16, (19, 0), 17, (0, 0));
    assert_eq!(all_day(&evening), whole(16, 17));
    assert_eq!(
        with_hours(&whole(16, 17), Some(&evening), &wall()),
        Some(evening)
    );
    // Without any before: an hour in the morning, on this computer's clock.
    let new = with_hours(&whole(16, 18), None, &wall()).expect("a time");
    assert_eq!(hours(&new), Some(((9, 0), (10, 0))));
    assert_eq!((first_day(&new), last_day(&new)), (day(16), day(17)));
    assert_eq!(with_hours(&time, None, &wall()), Some(time.clone()));
    assert_eq!(all_day(&whole(16, 18)), whole(16, 18));
}

#[test]
fn another_zone_keeps_the_hours() {
    let time = timed(16, (11, 0), 16, (12, 0));
    assert_eq!(zone(&time, &wall()), Some(("New York".to_owned(), -300)));
    let berlin = in_zone(&time, "Europe/Berlin").expect("a zone");
    assert_eq!(hours(&berlin), hours(&time));
    assert_eq!(zone(&berlin, &wall()), Some(("Berlin".to_owned(), 60)));
    let utc = in_zone(&time, "UTC").expect("a zone");
    assert_eq!(zone(&utc, &wall()), Some(("UTC".to_owned(), 0)));
    assert_eq!(in_zone(&time, "Atlantis/Capital"), None);
    assert_eq!(in_zone(&whole(16, 17), "UTC"), None);
    assert_eq!(zone(&whole(16, 17), &wall()), None);
}

#[test]
fn the_length_is_that_of_the_clock_and_said_shortly() {
    assert_eq!(length(&timed(16, (11, 0), 16, (12, 30)), &wall()), Some(90));
    assert_eq!(length(&whole(16, 17), &wall()), None);
    // The night of 28 March 2027, in which Berlin loses an hour.
    let clock = || EventClock::Zone("Europe/Berlin".to_owned());
    let of = |month, date, hour| {
        let day = Day::new(2027, month, date).expect("a day");
        LocalTime::new(day, hour, 0, 0).expect("a time")
    };
    let short = EventTime::Timed {
        start: (of(3, 28, 1), clock()),
        end: (of(3, 28, 4), clock()),
    };
    assert_eq!(length(&short, &wall()), Some(120));
    for (minutes, words) in [
        (0, "0 min"),
        (30, "30 min"),
        (60, "1 h"),
        (90, "1 h 30 min"),
        (1_500, "25 h"),
    ] {
        assert_eq!(length_words(minutes), words);
    }
}

#[test]
fn the_ends_go_on_into_the_night() {
    let calendar = calendar(NOW);
    assert_eq!(half_hours(&calendar).len(), 48);
    assert_eq!(half_hours(&calendar)[21], "10:30");
    let (texts, notes) = ends(&timed(16, (11, 0), 16, (12, 0)), &calendar);
    assert_eq!((texts[0].as_str(), notes[0].as_str()), ("11:30", "30 min"));
    assert_eq!(texts.last().map(String::as_str), Some("00:00"));
    let (texts, notes) = ends(&timed(16, (22, 0), 16, (23, 0)), &calendar);
    assert_eq!(texts.last().map(String::as_str), Some("10:00"));
    assert_eq!(notes.last().map(String::as_str), Some("12 h"));
    assert_eq!(ends(&whole(16, 17), &calendar), (Vec::new(), Vec::new()));
}

#[test]
fn what_is_typed_is_read() {
    assert_eq!(read("9"), Some(((9, 0), false)));
    assert_eq!(read("11"), Some(((11, 0), false)));
    assert_eq!(read("11:30"), Some(((11, 30), true)));
    assert_eq!(read("lunch"), None);
    assert_eq!(read(""), None);
}
