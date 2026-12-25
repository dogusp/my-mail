//! When people are free: what is not known is never free, and the times that suit the most.

use my_mail_model::{AttendeeKind, Day, OccurrenceTime, PlaceName, ShowAs, Timestamp};
use my_mail_provider::calendar::BusyTime;

use super::super::days::tests::{day, wall};
use super::super::free::{of_answer, of_row, of_server, suggestions};
use super::super::*;
use super::local;
use super::shown::{here, row, timed};

fn taken(from: &str, until: &str, how: NotFree) -> Taken {
    Taken {
        from: local(&format!("2026-12-22T{from}")),
        until: local(&format!("2026-12-22T{until}")),
        how,
    }
}

fn person(name: &str, kind: AttendeeKind, taken: Option<Vec<Taken>>) -> PersonsTimes {
    PersonsTimes {
        who: format!("{name}@example.com").parse().unwrap(),
        name: name.to_owned(),
        kind,
        taken,
    }
}

fn needed(name: &str, taken: Vec<Taken>) -> PersonsTimes {
    person(name, AttendeeKind::Required, Some(taken))
}

fn times(people: Vec<PersonsTimes>) -> FreeTimes {
    FreeTimes {
        can_ask: Some(true),
        is_asking: false,
        first: day(2026, 12, 21),
        end: day(2026, 12, 24),
        mine: Some(Vec::new()),
        people,
        suggestions: Vec::new(),
        work: WorkHours::default(),
    }
}

fn at(from: &str, until: &str) -> (Timestamp, Timestamp) {
    let on = |time: &str| local(&format!("2026-12-22T{time}"));
    (on(from), on(until))
}

#[test]
fn whom_nobody_knows_anything_of_is_never_free() {
    let all = times(vec![
        needed("jonas", vec![taken("13:00", "14:30", NotFree::Busy)]),
        person("sam", AttendeeKind::Required, None),
        needed("priya", Vec::new()),
        person("room", AttendeeKind::Resource, Some(Vec::new())),
        person(
            "lena",
            AttendeeKind::Optional,
            Some(vec![taken("09:00", "18:00", NotFree::Away)]),
        ),
    ]);
    let (from, until) = at("14:00", "15:00");
    let verdict = all.verdict(from, until);
    // The room is free as well, and is nobody.
    assert_eq!((verdict.free, &verdict.not_known), (1, &vec![1]));
    let (busy, away) = (verdict.not_free[0], verdict.not_free[1]);
    assert_eq!((busy.person, busy.how), (0, NotFree::Busy));
    assert_eq!(busy.until, local("2026-12-22T14:30"));
    assert_eq!((away.person, away.how), (4, NotFree::Away));
    // What ends when it begins doesn't touch it, and what has no length is at a moment.
    let (from, until) = at("14:30", "15:00");
    assert_eq!(all.verdict(from, until).not_free.len(), 1);
    let (from, until) = at("14:29", "14:29");
    assert_eq!(all.verdict(from, until).not_free.len(), 2);
    assert!(all.covers(day(2026, 12, 23)) && !all.covers(day(2026, 12, 24)));
    let said = format!("{all:?}");
    assert!(
        !said.contains("jonas") && !said.contains("example.com"),
        "{said}"
    );
}

#[test]
fn somebody_is_busy_until_the_last_of_what_follows_without_a_gap() {
    let one = needed(
        "jonas",
        vec![
            taken("13:00", "14:00", NotFree::Maybe),
            taken("13:30", "14:30", NotFree::Busy),
            taken("14:30", "15:30", NotFree::Busy),
            taken("15:45", "16:00", NotFree::Busy),
        ],
    );
    let all = times(vec![one]);
    let (from, until) = at("13:30", "14:00");
    let found = all.verdict(from, until).not_free[0];
    assert_eq!(found.how, NotFree::Busy, "the most that can be said");
    assert_eq!(found.until, local("2026-12-22T15:30"));
    let (from, until) = at("13:00", "13:30");
    assert_eq!(all.verdict(from, until).not_free[0].how, NotFree::Maybe);
}

#[test]
fn the_event_itself_is_not_what_keeps_its_people() {
    let busy = |from: &str, until: &str, show_as| {
        let (from, until) = at(from, until);
        BusyTime {
            from,
            until,
            show_as,
        }
    };
    let said = [
        busy("14:00", "15:00", ShowAs::Busy),
        busy("14:00", "15:00", ShowAs::Tentative),
        busy("09:00", "10:00", ShowAs::Away),
        busy("11:00", "12:00", ShowAs::Elsewhere),
    ];
    // Once: another one at the same time stays.
    let without = |answer, from, until| {
        let found = of_server(&said, of_answer(answer, at(from, until)));
        found.iter().map(|one| one.how).collect::<Vec<_>>()
    };
    assert_eq!(
        without(Answer::Accepted, "14:00", "15:00"),
        [NotFree::Away, NotFree::Maybe]
    );
    assert_eq!(of_server(&said, None).len(), 3);
    // One that is only partly the same time is another one.
    assert_eq!(without(Answer::Accepted, "14:00", "15:30").len(), 3);
    // Whoever has not said yes may be busy with it, and is not busy with it for certain.
    for answer in [Answer::None, Answer::Tentative] {
        assert_eq!(
            without(answer, "14:00", "15:00"),
            [NotFree::Away, NotFree::Busy]
        );
    }
    // Whoever declined is busy with something else at that time.
    assert_eq!(without(Answer::Declined, "14:00", "15:00").len(), 3);
    let only_busy = &said[..1];
    let own = of_answer(Answer::None, at("14:00", "15:00"));
    assert_eq!(of_server(only_busy, own).len(), 1, "nothing proves it");
}

#[test]
fn the_users_own_time_is_taken_by_what_takes_it() {
    let here = here("2026-12-22T08:00");
    let one = row(1, timed("2026-12-22T10:00", "2026-12-22T11:00"));
    assert_eq!(of_row(&one, &here).unwrap().how, NotFree::Busy);
    let mut free = one.clone();
    free.show_as = ShowAs::Free;
    assert_eq!(of_row(&free, &here), None);
    let mut asked = one.clone();
    asked.answer = Some(my_mail_model::Answer::None);
    assert_eq!(of_row(&asked, &here).unwrap().how, NotFree::Maybe);
    let mut cancelled = one.clone();
    cancelled.signs.is_cancelled = true;
    assert_eq!(of_row(&cancelled, &here), None);
    let moment = row(2, timed("2026-12-22T10:00", "2026-12-22T10:00"));
    assert_eq!(of_row(&moment, &here), None);
    let mut away = row(
        3,
        OccurrenceTime::AllDay(day(2026, 12, 22), day(2026, 12, 23)),
    );
    away.show_as = ShowAs::Away;
    let found = of_row(&away, &here).unwrap();
    assert_eq!(found.from, local("2026-12-22T00:00"));
    assert_eq!(found.until, local("2026-12-23T00:00"));
}

const HOUR: i64 = 3_600_000;

fn suggested(people: &[PersonsTimes], mine: &[Taken], now: &str) -> Vec<(Timestamp, Timestamp)> {
    let days: Vec<Day> = (0..7).map(|ahead| day(2026, 12, 22).plus(ahead)).collect();
    suggestions(&days, HOUR, Some(mine), people, &here(now))
}

#[test]
fn times_are_suggested_when_the_most_can_come() {
    // Everybody can at eleven and at three; the half hours between two suggestions belong to the first of them.
    let people = [
        needed("jonas", vec![taken("08:00", "11:00", NotFree::Busy)]),
        person(
            "lena",
            AttendeeKind::Optional,
            Some(vec![taken("12:00", "15:00", NotFree::Busy)]),
        ),
        person("sam", AttendeeKind::Required, None),
    ];
    let mine = [taken("16:00", "23:00", NotFree::Busy)];
    let found = suggested(&people, &mine, "2026-12-22T08:00");
    assert_eq!(found.len(), 3);
    assert_eq!(found[0], at("11:00", "12:00"));
    assert_eq!(found[1], at("15:00", "16:00"));
    // The next day everybody can as well, from the first half hour one works.
    let work = WorkHours::default();
    let first = wall("Europe/Berlin").moment(WallTime {
        day: day(2026, 12, 23),
        minute: work.from,
    });
    assert_eq!(found[2].0, first);
}

#[test]
fn nothing_is_suggested_that_is_over_outside_the_hours_or_on_a_day_off() {
    let people = [needed("jonas", Vec::new())];
    let found = suggested(&people, &[], "2026-12-22T09:10");
    assert_eq!(found[0], at("09:30", "10:30"));
    let here = here("2026-12-26T08:00");
    assert!(!WorkWeek::default().is_work_day(day(2026, 12, 26)));
    let weekend = [day(2026, 12, 26), day(2026, 12, 27)];
    assert_eq!(suggestions(&weekend, HOUR, Some(&[]), &people, &here), []);
    // Longer than one works.
    let days = [day(2026, 12, 28)];
    assert_eq!(suggestions(&days, 20 * HOUR, Some(&[]), &people, &here), []);
    assert_eq!(suggestions(&days, HOUR, Some(&[]), &people, &here).len(), 3);
}

#[test]
fn nothing_is_suggested_when_nobody_knows() {
    let here = here("2026-12-22T08:00");
    let days = [day(2026, 12, 22)];
    let known = [needed("jonas", Vec::new())];
    let not_known = [person("sam", AttendeeKind::Required, None)];
    let room = [person("room", AttendeeKind::Resource, Some(Vec::new()))];
    for (length, mine, people) in [
        (HOUR, Some(&[][..]), &not_known),
        (HOUR, Some(&[][..]), &room),
        // The user's own days are not all here.
        (HOUR, None, &known),
        // A whole day, or something without a length.
        (0, Some(&[][..]), &known),
    ] {
        assert_eq!(suggestions(&days, length, mine, people, &here), []);
    }
    // Nobody who is asked can come, or the user can't.
    let all_day = taken("00:00", "23:59", NotFree::Busy);
    let busy = [needed("jonas", vec![all_day])];
    assert_eq!(suggestions(&days, HOUR, Some(&[]), &busy, &here), []);
    assert_eq!(
        suggestions(&days, HOUR, Some(&[all_day]), &known, &here),
        []
    );
    // Who may be busy is worse than who isn't, and better than who is.
    let maybe = [needed(
        "jonas",
        vec![taken("00:00", "14:00", NotFree::Maybe)],
    )];
    let found = suggestions(&days, HOUR, Some(&[]), &maybe, &here);
    assert_eq!(found[0], at("14:00", "15:00"));
}

fn used(name: &str) -> UsedPlace {
    UsedPlace {
        name: PlaceName::new(name),
        room: None,
    }
}

#[test]
fn places_fit_what_is_typed_by_the_beginnings_of_their_words() {
    let places: Vec<UsedPlace> = [
        "Room 4",
        "Berlin (Room 12)",
        "Café Örtlich",
        "Room 1",
        "R 5",
        "R 6",
        "R 7",
    ]
    .map(used)
    .into();
    assert_eq!(matching_places(&places, "roo"), [0, 1, 3]);
    assert_eq!(matching_places(&places, "room 1"), [1]);
    assert_eq!(matching_places(&places, " ÖRT "), [2]);
    assert_eq!(matching_places(&places, "oom"), Vec::<usize>::new());
    // Nothing typed: the last ones used.
    assert_eq!(matching_places(&places, " "), [0, 1, 2, 3, 4, 5]);
    // The one that stands there is no suggestion.
    assert_eq!(matching_places(&places, "Room 4"), Vec::<usize>::new());
}
