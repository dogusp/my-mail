//! "When everybody can", the places and whom to invite. Now is Thursday 17 December 2026, 10:00; the meeting is on Wednesday the 16th, 11:00 to
//! 12:00 in Berlin, which is 10:00 to 11:00 on the wall here.

use my_mail_core::calendar::{CalendarEvent, FormEnd, PlaceName, WorkHours};
use my_mail_core::contacts::{ContactGroupId, SuggestedDirectory};
use my_mail_core::writing::{Candidate, RecipientGroup, SuggestedGroup, Suggestion, WritingEvent};
use my_mail_core::{Command, Recipient, SignInAttempt, SignInState};

use super::super::super::calendar_rows::tests::{day, timed, wall};
use super::super::super::event_form_text::tests::{at, guest};
use super::super::super::when::tests::{NOW, american};
use super::super::End;
use super::super::tests::{Run, around};
use super::*;

/// A moment of December, on the wall.
fn moment_of(date: u8, hour: i64, minute: i64) -> Timestamp {
    let OccurrenceTime::Timed(start, _) = timed(date, hour, 1) else {
        panic!("a time");
    };
    after(start, minute)
}

fn taken(from: Timestamp, until: Timestamp, how: NotFree) -> Taken {
    Taken { from, until, how }
}

fn person(name: &str, address: &str, taken: Option<Vec<Taken>>) -> PersonsTimes {
    PersonsTimes {
        who: address.parse().expect("an address"),
        name: name.to_owned(),
        kind: AttendeeKind::Required,
        taken,
    }
}

fn jonas(taken: Option<Vec<Taken>>) -> PersonsTimes {
    person("Jonas Weber", "jonas@example.com", taken)
}

fn sam() -> PersonsTimes {
    person("Sam Lee", "sam@example.org", None)
}

fn room(taken: Option<Vec<Taken>>) -> PersonsTimes {
    PersonsTimes {
        kind: AttendeeKind::Resource,
        ..person("Room 4", "room4@example.com", taken)
    }
}

/// What is known of the week from Monday to Friday.
fn times(people: Vec<PersonsTimes>) -> FreeTimes {
    FreeTimes {
        can_ask: Some(true),
        is_asking: false,
        first: day(14),
        end: day(19),
        mine: Some(Vec::new()),
        people,
        suggestions: Vec::new(),
        work: WorkHours {
            from: 8 * 60,
            until: 17 * 60,
        },
    }
}

fn hear(run: &mut Run, form: FormId, times: FreeTimes) {
    assert!(run.desk.apply(&Event::Calendar(CalendarEvent::FreeTimes {
        form,
        times: Box::new(times),
    })));
}

/// A new event of which these times are known.
fn open(times: FreeTimes) -> (Run, FormId) {
    let (mut run, form) = Run::open();
    hear(&mut run, form, times);
    (run, form)
}

fn free(run: &Run, form: FormId) -> FreeFace {
    around(|around| run.desk.free_face(form, around)).expect("a form")
}

fn is_at(run: &Run, form: FormId) -> (i32, i32) {
    let face = free(run, form);
    (face.from, face.until)
}

fn warnings(run: &Run, form: FormId) -> Vec<String> {
    let said = run.face(form).warnings.0;
    said.into_iter().map(|one| one.text).collect()
}

#[test]
fn everybody_has_a_day() {
    let lena = person(
        "Lena Fischer",
        "lena@example.com",
        Some(vec![taken(
            moment_of(16, 0, 0),
            moment_of(17, 0, 0),
            NotFree::Away,
        )]),
    );
    let busy = taken(moment_of(16, 10, 0), moment_of(16, 11, 30), NotFree::Busy);
    let (run, form) = open(FreeTimes {
        mine: Some(vec![taken(
            moment_of(16, 9, 0),
            moment_of(16, 10, 0),
            NotFree::Busy,
        )]),
        ..times(vec![jonas(Some(vec![busy])), lena, sam()])
    });
    let face = free(&run, form);
    assert_eq!(face.day_text, "Wednesday 16 December");
    assert_eq!((face.from, face.until), (600, 660));
    assert_eq!(face.time_text, "10:00–11:00");
    assert_eq!(face.chosen_text, "Wed 16 December, 10:00–11:00");
    assert_eq!(
        face.short_text,
        "Jonas Weber is busy until 11:30 · Lena Fischer is away · Sam Lee isn't known"
    );
    assert!(!face.short_good);
    assert_eq!(
        face.spoken,
        "10:00 to 11:00: one busy, one away, one not known."
    );
    assert_eq!((face.open_text, face.note.as_str()), ("Find a time…", ""));
    assert_eq!((face.work_from, face.hours.len()), (480, 24));
    assert_eq!(
        (face.hours[8].as_str(), face.widest_time.len()),
        ("08:00", 5)
    );

    let spoken: Vec<_> = face
        .columns
        .0
        .iter()
        .map(|one| one.spoken.as_str())
        .collect();
    assert_eq!(
        spoken,
        [
            "You: busy 09:00 to 10:00.",
            "Jonas Weber: busy 10:00 to 11:30.",
            "Lena Fischer: away all day.",
            "Sam Lee: not known."
        ]
    );
    let known: Vec<_> = face.columns.0.iter().map(|one| one.known).collect();
    assert_eq!(known, [true, true, true, false]);
    let letters: Vec<_> = face
        .columns
        .0
        .iter()
        .map(|one| one.initials.as_str())
        .collect();
    assert_eq!(letters, ["YO", "JW", "LF", "SL"]);
    assert_eq!(
        face.columns.0[1].blocks,
        [Block {
            from: 600,
            until: 690,
            kind: "busy"
        }]
    );
    // It stands under When too, and is none of what keeps it from being sent.
    let said = warnings(&run, form);
    assert!(said.contains(&"Jonas Weber is busy until 11:30".to_owned()));
    assert!(said.contains(&"Lena Fischer is away".to_owned()));
    assert_eq!(run.face(form).problem_text, "");
}

#[test]
fn who_isnt_known_is_never_called_free() {
    let (mut run, form) = open(times(vec![sam()]));
    let face = free(&run, form);
    assert_eq!(
        (face.short_text.as_str(), face.short_good),
        ("Sam Lee isn't known", false)
    );
    assert_eq!(face.spoken, "10:00 to 11:00: one not known.");
    // Those of whom it is known are.
    hear(&mut run, form, times(vec![jonas(Some(Vec::new())), sam()]));
    let face = free(&run, form);
    assert_eq!(
        (face.short_text.as_str(), face.short_good),
        ("All free · Sam Lee isn't known", true)
    );
    assert_eq!(face.spoken, "10:00 to 11:00: one free, one not known.");
    // While they are asked for nothing is said before its time.
    hear(
        &mut run,
        form,
        FreeTimes {
            is_asking: true,
            ..times(vec![jonas(Some(Vec::new())), sam()])
        },
    );
    let face = free(&run, form);
    assert_eq!((face.short_text.as_str(), face.short_good), ("", false));
    assert!(!face.columns.0[2].known);
    // Neither are those who only may be busy.
    let maybe = taken(moment_of(16, 10, 30), moment_of(16, 12, 0), NotFree::Maybe);
    hear(&mut run, form, times(vec![jonas(Some(vec![maybe]))]));
    let face = free(&run, form);
    assert_eq!(
        (face.short_text.as_str(), face.short_good),
        ("Jonas Weber may be busy until 12:00", false)
    );
    assert_eq!(face.spoken, "10:00 to 11:00: one maybe.");
    assert!(warnings(&run, form).contains(&"Jonas Weber may be busy until 12:00".to_owned()));
    // Whoever has no name is called by the address.
    hear(
        &mut run,
        form,
        times(vec![person(" ", "sam@example.org", None)]),
    );
    assert_eq!(free(&run, form).short_text, "sam@example.org isn't known");
}

#[test]
fn an_end_on_another_day_is_said_with_its_day() {
    let long = taken(moment_of(16, 10, 0), moment_of(17, 9, 0), NotFree::Busy);
    let (mut run, form) = open(times(vec![jonas(Some(vec![long]))]));
    let face = free(&run, form);
    assert_eq!(face.short_text, "Jonas Weber is busy until Thursday, 09:00");
    assert_eq!(face.columns.0[1].blocks[0].until, 1_440);
    run.desk.go_day(form, 1, &wall());
    let next = free(&run, form).columns.0.remove(1).blocks;
    assert_eq!((next[0].from, next[0].until), (0, 540));
    // The name of a day alone would mean the one before it a week later.
    let of_days = |ahead: i64| {
        let until = after(moment_of(16, 9, 0), ahead * DAY);
        taken(moment_of(16, 10, 0), until, NotFree::Busy)
    };
    for (ahead, words) in [
        (6, "Jonas Weber is busy until Tuesday, 09:00"),
        (7, "Jonas Weber is busy until Wed 23 December, 09:00"),
    ] {
        let (run, form) = open(times(vec![jonas(Some(vec![of_days(ahead)]))]));
        assert_eq!(free(&run, form).short_text, words);
    }
}

/// The names of many would fill the panel.
#[test]
fn more_than_two_are_counted() {
    let busy = || {
        Some(vec![taken(
            moment_of(16, 10, 0),
            moment_of(16, 11, 30),
            NotFree::Busy,
        )])
    };
    let away = || {
        Some(vec![taken(
            moment_of(16, 0, 0),
            moment_of(17, 0, 0),
            NotFree::Away,
        )])
    };
    let maybe = || {
        Some(vec![taken(
            moment_of(16, 10, 0),
            moment_of(16, 12, 0),
            NotFree::Maybe,
        )])
    };
    let lena = |taken| person("Lena Fischer", "lena@example.com", taken);
    let mara = |taken| person("Mara Lindqvist", "mara@example.com", taken);
    let priya = |taken| person("Priya Raman", "priya@example.com", taken);
    let short = |people| {
        let (run, form) = open(times(people));
        (free(&run, form).short_text, warnings(&run, form).len())
    };
    assert_eq!(
        short(vec![jonas(busy()), lena(away())]).0,
        "Jonas Weber is busy until 11:30 · Lena Fischer is away"
    );
    let (three, warned) = short(vec![jonas(busy()), lena(away()), mara(busy())]);
    assert_eq!(
        three,
        "Jonas Weber is busy until 11:30, Lena Fischer is away and 1 more can't"
    );
    assert_eq!(
        short(vec![
            jonas(busy()),
            priya(maybe()),
            lena(away()),
            mara(busy()),
            room(busy())
        ])
        .0,
        "Jonas Weber is busy until 11:30, Lena Fischer is away and 2 more can't \
         · Priya Raman may be busy until 12:00"
    );
    // Those who only may be busy are counted by themselves, and two of them are named.
    assert_eq!(
        short(vec![jonas(maybe()), lena(maybe())]).0,
        "Jonas Weber may be busy until 12:00 · Lena Fischer may be busy until 12:00"
    );
    assert_eq!(
        short(vec![
            jonas(maybe()),
            lena(maybe()),
            sam(),
            mara(maybe()),
            priya(maybe())
        ])
        .0,
        "Jonas Weber may be busy until 12:00, Lena Fischer may be busy until 12:00 and 2 more may be busy \
         · Sam Lee isn't known"
    );
    let (mixed, warned_of_all) = short(vec![
        jonas(busy()),
        lena(maybe()),
        mara(maybe()),
        priya(maybe()),
    ]);
    assert_eq!(
        mixed,
        "Jonas Weber is busy until 11:30 · Lena Fischer may be busy until 12:00, \
         Mara Lindqvist may be busy until 12:00 and 1 more may be busy"
    );
    // Under When every one of them has a line.
    let (_, nobody) = short(Vec::new());
    assert_eq!((warned - nobody, warned_of_all - nobody), (3, 4));
    assert_eq!(
        short(vec![lena(None), mara(None)]).0,
        "Lena Fischer isn't known · Mara Lindqvist isn't known"
    );
    assert_eq!(
        short(vec![jonas(Some(Vec::new())), lena(None), mara(None), sam()]).0,
        "All free · 3 aren't known"
    );
}

#[test]
fn an_account_that_cant_ask_says_so() {
    let nobody = FreeTimes {
        can_ask: Some(false),
        ..times(Vec::new())
    };
    let (mut run, form) = open(nobody.clone());
    let face = free(&run, form);
    assert_eq!((face.note.as_str(), face.open_text), ("", "Your day…"));
    let mut shown = run.shown();
    shown.says.people = vec![guest("Jonas Weber", "jonas@example.com")];
    run.hear(form, shown);
    hear(&mut run, form, nobody);
    let face = free(&run, form);
    assert_eq!(
        face.note,
        "Work can't show when others are free. This is your own day."
    );
    assert_eq!(face.open_text, "Your day…");
    assert_eq!(face.columns.0.len(), 1);
    assert_eq!(
        (face.short_text.as_str(), face.spoken.as_str()),
        ("", "10:00 to 11:00.")
    );
    // Before the server was asked for what it can nothing is claimed.
    hear(
        &mut run,
        form,
        FreeTimes {
            can_ask: None,
            ..times(vec![jonas(None)])
        },
    );
    assert_eq!(free(&run, form).note, "");
}

#[test]
fn before_anything_is_known_there_is_only_the_time() {
    let (run, form) = Run::open();
    let face = free(&run, form);
    assert_eq!(face.columns, Columns::default());
    assert_eq!((face.from, face.until), (600, 660));
    assert_eq!(
        (face.short_text.as_str(), face.open_text),
        ("", "Your day…")
    );
    assert_eq!(around(|around| run.desk.free_face(99, around)), None);
}

#[test]
fn a_suggested_time_is_taken_with_a_press() {
    let suggested = vec![
        (moment_of(17, 13, 0), moment_of(17, 14, 0)),
        (moment_of(16, 10, 0), moment_of(16, 11, 0)),
    ];
    let busy = taken(moment_of(16, 10, 0), moment_of(16, 11, 30), NotFree::Busy);
    let (mut run, form) = open(FreeTimes {
        suggestions: suggested,
        ..times(vec![jonas(Some(vec![busy]))])
    });
    let of = |title: &str, note: &str, chosen| Suggested {
        title: title.to_owned(),
        note: note.to_owned(),
        chosen,
    };
    let now = "Jonas Weber is busy until 11:30";
    assert_eq!(
        free(&run, form).suggestions.0,
        [
            of("Thu 17 December, 13:00–14:00", "All free", false),
            of("Wed 16 December, 10:00–11:00", now, true)
        ]
    );
    run.desk.choose_suggestion(form, 0, &wall());
    assert_eq!(run.values(), [FormValue::Time(at(17, 14, 15))]);
    let face = free(&run, form);
    assert_eq!(face.day_text, "Thursday 17 December");
    let chosen: Vec<_> = face.suggestions.0.iter().map(|one| one.chosen).collect();
    assert_eq!(chosen, [true, false]);
    // The same once more is no change, and there is no third one.
    run.desk.choose_suggestion(form, 0, &wall());
    run.desk.choose_suggestion(form, 2, &wall());
    assert_eq!(run.acts(), []);
}

#[test]
fn the_pointer_draws_the_time() {
    let (mut run, form) = open(times(vec![jonas(Some(Vec::new()))]));
    // A press alone: as long as it was, and a hand that shakes changes nothing of that.
    run.desk.press_at(form, 787, &wall());
    run.desk.pull_to(form, 790);
    assert_eq!(is_at(&run, form), (780, 840));
    assert_eq!(run.acts(), [], "it is still down");
    run.desk.let_go(form, &wall());
    assert_eq!(run.values(), [FormValue::Time(at(16, 14, 15))]);
    // Down, and up again over what was pressed first.
    run.desk.press_at(form, 780, &wall());
    run.desk.pull_to(form, 852);
    assert_eq!(is_at(&run, form), (780, 855));
    assert_eq!(free(&run, form).time_text, "13:00–14:15");
    run.desk.pull_to(form, 742);
    assert_eq!(is_at(&run, form), (735, 795));
    run.desk.let_go(form, &wall());
    assert_eq!(run.values().len(), 1);
    let face = run.face(form);
    assert_eq!(
        (face.from_text.as_str(), face.until_text.as_str()),
        ("13:15", "14:15")
    );
    // Over the end of the day, and out of it.
    run.desk.press_at(form, 1_435, &wall());
    assert_eq!(is_at(&run, form), (1_425, 1_440));
    run.desk.let_go(form, &wall());
    assert_eq!(is_at(&run, form), (1_425, 1_440));
    run.desk.press_at(form, 9_000, &wall());
    run.desk.pull_to(form, -5);
    assert_eq!(is_at(&run, form), (0, 1_440));
    run.effects();
    // What was not pressed is not let go.
    run.desk.go_day(form, 1, &wall());
    run.desk.pull_to(form, 100);
    run.desk.let_go(form, &wall());
    assert_eq!(run.acts(), []);
}

#[test]
fn the_keys_move_it_and_its_end() {
    let (mut run, form) = open(times(vec![jonas(Some(Vec::new()))]));
    run.desk.nudge(form, 1, false, &wall());
    assert_eq!(is_at(&run, form), (615, 675));
    run.desk.nudge(form, -10, true, &wall());
    assert_eq!(is_at(&run, form), (615, 630), "a quarter is left of it");
    run.desk.nudge(form, 2, true, &wall());
    assert_eq!(is_at(&run, form), (615, 660));
    assert_eq!(run.values().len(), 3);
    // On another day it comes there, as late and as long.
    run.desk.go_day(form, 1, &wall());
    let face = free(&run, form);
    assert_eq!(
        (face.day_text.as_str(), face.from),
        ("Thursday 17 December", -1)
    );
    assert_eq!(face.chosen_text, "Wed 16 December, 10:15–11:00");
    run.desk.nudge(form, 1, false, &wall());
    assert_eq!(is_at(&run, form), (615, 660));
    assert_eq!(free(&run, form).chosen_text, "Thu 17 December, 10:15–11:00");
}

#[test]
fn whole_days_have_no_hours_until_they_get_some() {
    let (mut run, form) = open(times(vec![jonas(Some(Vec::new()))]));
    run.desk.set_all_day(form, true, &wall());
    run.effects();
    let face = free(&run, form);
    assert_eq!((face.from, face.until), (-1, -1));
    assert_eq!(face.chosen_text, "Wed 16 December, all day");
    assert_eq!((face.time_text.as_str(), face.spoken.as_str()), ("", ""));
    assert_eq!(warnings(&run, form), Vec::<String>::new());
    run.desk.nudge(form, 1, false, &wall());
    assert_eq!(is_at(&run, form), (480, 540));
    assert!(!run.face(form).all_day);
    run.desk.set_all_day(form, true, &wall());
    run.desk.press_at(form, 780, &wall());
    run.desk.let_go(form, &wall());
    assert_eq!(is_at(&run, form), (780, 840));
}

#[test]
fn a_day_nobody_was_asked_about_is_asked_for() {
    let (mut run, form) = open(times(vec![jonas(Some(Vec::new()))]));
    run.desk.go_day(form, -1, &wall());
    run.desk.go_day(form, -1, &wall());
    assert_eq!(run.acts(), [], "it is known already");
    run.desk.go_day(form, -1, &wall());
    assert_eq!(run.acts(), [FormAct::LookAtDay(day(13))]);
    let face = free(&run, form);
    assert_eq!(face.day_text, "Sunday 13 December");
    let spoken: Vec<_> = face
        .columns
        .0
        .iter()
        .map(|one| one.spoken.as_str())
        .collect();
    assert_eq!(spoken, ["You: not known.", "Jonas Weber: not known."]);
    // The event's own day again, once it changes.
    run.desk.set_day(form, End::Start, day(18));
    assert_eq!(free(&run, form).day_text, "Friday 18 December");
    assert_eq!(free(&run, form).short_text, "All free");
    run.desk.set_day(form, End::Start, day(21));
    let face = free(&run, form);
    assert_eq!((face.short_text.as_str(), face.short_good), ("", false));
}

#[test]
fn on_its_own_page_a_time_counts_once_it_is_used() {
    let (mut run, form) = open(FreeTimes {
        suggestions: vec![(moment_of(17, 13, 0), moment_of(17, 14, 0))],
        ..times(vec![jonas(Some(Vec::new()))])
    });
    run.desk.begin_finding(form);
    run.desk.choose_suggestion(form, 0, &wall());
    run.desk.nudge(form, 4, false, &wall());
    assert_eq!(run.acts(), []);
    assert_eq!(free(&run, form).chosen_text, "Thu 17 December, 14:00–15:00");
    assert_eq!(run.face(form).from_text, "11:00");
    run.desk.drop_found(form, &wall());
    assert_eq!(free(&run, form).chosen_text, "Wed 16 December, 10:00–11:00");
    assert_eq!(run.acts(), []);
    // What was given up is not used later.
    run.desk.use_found(form);
    assert_eq!(run.acts(), []);
    run.desk.begin_finding(form);
    run.desk.choose_suggestion(form, 0, &wall());
    run.desk.use_found(form);
    assert_eq!(run.values(), [FormValue::Time(at(17, 14, 15))]);
    assert_eq!(run.face(form).from_text, "14:00");
}

#[test]
fn what_is_being_sent_stays_as_it_is() {
    let (mut run, form) = open(times(vec![jonas(Some(Vec::new()))]));
    around(|around| run.desk.send(form, around));
    run.effects();
    run.desk.nudge(form, 1, false, &wall());
    run.desk.press_at(form, 780, &wall());
    run.desk.let_go(form, &wall());
    run.desk.begin_finding(form);
    run.desk.find_people(form, Row::People, "mar");
    run.desk.choose_place(form, 0);
    assert_eq!(run.effects(), []);
    assert_eq!(is_at(&run, form), (600, 660));
}

#[test]
fn the_clock_of_twelve_hours_is_used() {
    let busy = taken(moment_of(16, 10, 0), moment_of(16, 11, 30), NotFree::Busy);
    let (run, form) = open(times(vec![jonas(Some(vec![busy]))]));
    let face = run.desk.free_face(
        form,
        &Around {
            calendar: &american(NOW),
            wall: &wall(),
            categories: &|_| Vec::new(),
        },
    );
    let face = face.expect("a form");
    assert_eq!(face.short_text, "Jonas Weber is busy until 11:30 AM");
    assert_eq!(
        face.columns.0[1].spoken,
        "Jonas Weber: busy 10:00 AM to 11:30 AM."
    );
    assert_eq!(face.widest_time.len(), 5);
    assert_eq!(face.hours[13], "1 PM");
}

fn place(name: &str, room: Option<&str>) -> UsedPlace {
    UsedPlace {
        name: PlaceName::new(name),
        room: room.map(|address| address.parse().expect("an address")),
    }
}

fn hear_places(run: &mut Run, form: FormId) {
    let places = vec![
        place("Room 4", Some("room4@example.com")),
        place("Café Nord", None),
        place("Room 2", Some("room2@example.com")),
    ];
    assert!(
        run.desk
            .apply(&Event::Calendar(CalendarEvent::Places { form, places }))
    );
}

#[test]
fn places_used_before_are_offered_and_a_room_is_invited() {
    let (mut run, form) = Run::open();
    assert_eq!(run.face(form).places, [] as [String; 0]);
    hear_places(&mut run, form);
    run.desk.set_place(form, "roo");
    assert_eq!(run.face(form).places, ["Room 4", "Room 2"]);
    run.effects();
    run.desk.choose_place(form, 1);
    assert_eq!(
        run.values(),
        [FormValue::Room {
            name: "Room 2".to_owned(),
            address: "room2@example.com".parse().expect("an address"),
        }]
    );
    assert_eq!(run.face(form).place, "Room 2");
    assert!(run.face(form).places.is_empty(), "it stands there already");
    run.desk.set_place(form, "nord");
    run.effects();
    run.desk.choose_place(form, 0);
    assert_eq!(run.values(), [FormValue::Place("Café Nord".to_owned())]);
    run.desk.choose_place(form, 7);
    assert_eq!(run.acts(), []);
    // Where not everybody could be read nobody is invited: the others would be uninvited with it.
    let mut shown = run.shown();
    shown.unread_people = 2;
    run.hear(form, shown);
    run.desk.set_place(form, "room");
    run.effects();
    run.desk.choose_place(form, 0);
    assert_eq!(run.values(), [FormValue::Place("Room 4".to_owned())]);
}

#[test]
fn a_room_is_said_to_be_free_when_it_is() {
    let note = |run: &Run, form| {
        let face = run.face(form);
        (face.place_note, face.place_good)
    };
    let said = |words: &str, is_good| (words.to_owned(), is_good);
    let (mut run, form) = open(times(vec![room(Some(Vec::new()))]));
    assert_eq!(note(&run, form), said("Free then", true));
    // A room alone is nobody who could come.
    assert_eq!(free(&run, form).short_text, "");
    hear(&mut run, form, times(vec![room(None)]));
    assert_eq!(note(&run, form), said("", false));
    let busy = taken(moment_of(16, 9, 0), moment_of(16, 12, 0), NotFree::Busy);
    hear(&mut run, form, times(vec![room(Some(vec![busy]))]));
    assert_eq!(note(&run, form), said("Taken until 12:00", false));
    let names_it = |run: &Run| warnings(run, form).iter().any(|one| one.contains("Room 4"));
    assert!(!names_it(&run), "once is enough");
    assert_eq!(free(&run, form).short_text, "Room 4 is busy until 12:00");
    let long = taken(moment_of(16, 9, 0), moment_of(18, 8, 0), NotFree::Away);
    hear(&mut run, form, times(vec![room(Some(vec![long]))]));
    assert_eq!(note(&run, form), said("Taken until Friday, 08:00", false));
    // Whether it is taken isn't known: that is said as of a person, and it is not called free.
    let maybe = taken(moment_of(16, 9, 0), moment_of(16, 12, 0), NotFree::Maybe);
    hear(&mut run, form, times(vec![room(Some(vec![maybe]))]));
    assert_eq!(note(&run, form), said("", false));
    assert!(warnings(&run, form).contains(&"Room 4 may be busy until 12:00".to_owned()));
    hear(&mut run, form, times(vec![room(Some(vec![busy]))]));
    run.desk.set_place(form, "Café Nord");
    assert!(
        names_it(&run),
        "it is still invited, and stands there no more"
    );
    run.desk.set_place(form, "Room 4");
    // Another place says nothing of the room.
    hear(&mut run, form, times(vec![room(Some(Vec::new()))]));
    run.desk.set_place(form, "Café Nord");
    assert_eq!(note(&run, form), said("", false));
}

fn found(run: &mut Run, request: u64, name: &str, address: &str) {
    let person = Recipient::new(name, address.parse().expect("an address"));
    let one = Candidate::Person(Suggestion {
        person,
        name_marks: vec![(0, 3)],
        address_marks: Vec::new(),
    });
    whom(run, request, vec![one], Vec::new());
}

fn whom(
    run: &mut Run,
    request: u64,
    candidates: Vec<Candidate>,
    directories: Vec<SuggestedDirectory>,
) {
    let whom = Whom {
        candidates,
        directories,
    };
    assert!(
        run.desk
            .apply(&Event::Writing(WritingEvent::PeopleFound { request, whom }))
    );
}

fn names(run: &Run, form: FormId) -> Vec<String> {
    let people = run.desk.people_found(form);
    let line = |one: Line| format!("{} <{}>", one.name, one.address);
    people.into_iter().map(line).collect()
}

#[test]
fn people_are_found_for_what_is_typed() {
    let (mut run, form) = Run::open();
    run.desk.add(form, Row::Optional, "jonas@example.com");
    run.effects();
    run.desk.find_people(form, Row::People, "ma");
    run.desk.find_people(form, Row::People, "mar");
    let ask = |request, text: &str| Effect::Find {
        request,
        text: text.to_owned(),
        there: vec!["jonas@example.com".parse().expect("an address")],
    };
    assert_eq!(run.effects(), [ask(1, "ma"), ask(2, "mar")]);
    found(&mut run, 1, "Max", "max@example.com");
    assert!(names(&run, form).is_empty(), "that was asked before");
    found(&mut run, 2, "Mara Lindqvist", "mara@example.com");
    assert_eq!(names(&run, form), ["Mara Lindqvist <mara@example.com>"]);
    // They stay while the next ones are looked for, but in their own row alone.
    run.desk.find_people(form, Row::People, "mara");
    assert_eq!(names(&run, form).len(), 1);
    run.effects();
    run.desk.invite(form, 3);
    assert_eq!(run.effects(), []);
    run.desk.invite(form, 0);
    let values = run.values();
    let [FormValue::People(people)] = values.as_slice() else {
        panic!("{values:?}");
    };
    let invited: Vec<_> = people
        .iter()
        .map(|one| (one.address.as_str(), one.kind))
        .collect();
    assert_eq!(
        invited,
        [
            ("mara@example.com", AttendeeKind::Required),
            ("jonas@example.com", AttendeeKind::Optional)
        ]
    );
    assert_eq!(names(&run, form), [] as [String; 0]);
    // What comes after it was chosen shows nothing.
    found(&mut run, 3, "Mara Lindqvist", "mara@example.com");
    assert_eq!(names(&run, form), [] as [String; 0]);

    run.desk.find_people(form, Row::People, "sam");
    found(&mut run, 4, "Sam Lee", "sam@example.org");
    run.effects();
    run.desk.find_people(form, Row::Optional, "s");
    assert_eq!(names(&run, form), [] as [String; 0]);
    found(&mut run, 5, "Sam Lee", "sam@example.org");
    run.desk.invite(form, 0);
    run.effects();
    run.desk.find_people(form, Row::People, " ");
    assert_eq!(run.effects(), [], "nothing is typed");
    assert_eq!(names(&run, form), [] as [String; 0]);
}

#[test]
fn a_group_is_invited_as_its_people() {
    let (mut run, form) = Run::open();
    run.desk.find_people(form, Row::People, "pl");
    let person = |address: &str| Recipient::new("", address.parse().expect("an address"));
    let group = RecipientGroup::new(
        ContactGroupId::from_raw(4).expect("a number"),
        "Platform team",
        vec![person("ann@example.com"), person("ben@example.com")],
        Vec::new(),
    );
    let team = Candidate::Group(SuggestedGroup {
        group,
        account: run.account(),
        name_marks: Vec::new(),
    });
    whom(&mut run, 1, vec![team], Vec::new());
    run.effects();
    run.desk.invite(form, 0);
    let values = run.values();
    let [FormValue::People(people)] = values.as_slice() else {
        panic!("{values:?}");
    };
    let invited: Vec<&str> = people.iter().map(|one| one.address.as_str()).collect();
    assert_eq!(invited, ["ann@example.com", "ben@example.com"]);
    assert!(!run.desk.is_inviting(form));
}

#[test]
fn a_group_moves_nobody_who_is_invited() {
    let (mut run, form) = Run::open();
    run.desk.add(form, Row::People, "Ann@example.com");
    run.desk.add(form, Row::Optional, "ben@example.com");
    let person = |address: &str| Recipient::new("", address.parse().expect("an address"));
    let team = |people: &[&str]| {
        let people: Vec<Recipient> = people.iter().map(|one| person(one)).collect();
        let id = ContactGroupId::from_raw(4).expect("a number");
        RecipientGroup::new(id, "Platform team", people, Vec::new())
    };
    let shown = |run: &Run| -> Vec<(String, AttendeeKind)> {
        let sheet = run.desk.sheets.get(&form).expect("a form");
        let rows = [
            (Row::People, AttendeeKind::Required),
            (Row::Optional, AttendeeKind::Optional),
        ];
        rows.into_iter()
            .flat_map(|(row, kind)| {
                let people = sheet.rows[row as usize].recipients();
                people.map(move |one| (one.address().as_str().to_lowercase(), kind))
            })
            .collect()
    };
    let ann = ("ann@example.com".to_owned(), AttendeeKind::Required);
    let ben = ("ben@example.com".to_owned(), AttendeeKind::Optional);
    let carl = ("carl@example.com".to_owned(), AttendeeKind::Optional);
    let choose = |run: &mut Run, request, group| {
        run.desk.find_people(form, Row::Optional, "pl");
        let group = Candidate::Group(SuggestedGroup {
            group,
            account: run.account(),
            name_marks: Vec::new(),
        });
        whom(run, request, vec![group], Vec::new());
        run.desk.invite(form, 0);
        assert!(!run.desk.is_inviting(form));
    };
    choose(
        &mut run,
        1,
        team(&["ann@example.com", "ben@example.com", "carl@example.com"]),
    );
    assert_eq!(shown(&run), [ann.clone(), ben.clone(), carl.clone()]);
    // Nobody of it is new.
    run.effects();
    choose(&mut run, 2, team(&["ann@example.com", "ben@example.com"]));
    let effects = run.effects();
    assert!(
        !effects.iter().any(|one| matches!(one, Effect::Send(_))),
        "{effects:?}"
    );
    assert_eq!(shown(&run), [ann, ben, carl]);
}

#[test]
fn a_directory_is_asked_for_a_guest_until_the_form_goes() {
    let (mut run, form) = Run::open();
    run.desk.find_people(form, Row::Optional, "pl");
    let directory = SuggestedDirectory {
        account: run.account(),
        name: "Example Ltd".to_owned(),
        needs_permission: true,
    };
    whom(&mut run, 1, Vec::new(), vec![directory]);
    run.effects();
    run.desk.invite(form, 0);
    let effects = run.effects();
    let [Effect::Allow(attempt, account)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(*account, run.account());
    assert!(run.desk.is_inviting(form), "the list stays");
    assert!(
        !run.desk.apply(&Event::SignIn {
            attempt: SignInAttempt::next(),
            state: SignInState::Idle
        }),
        "somebody else's"
    );
    let ended = CalendarEvent::FormEnded {
        form,
        end: FormEnd::Discarded,
    };
    run.desk.apply(&Event::Calendar(ended));
    let cancelled = Effect::Core(Command::CancelSignIn { attempt: *attempt });
    assert!(run.effects().contains(&cancelled));
}

#[test]
fn what_is_known_stays_when_the_event_is_begun_anew() {
    let (mut run, form) = Run::change();
    hear(&mut run, form, times(vec![jonas(Some(Vec::new()))]));
    hear_places(&mut run, form);
    run.desk.begin_finding(form);
    run.desk.go_day(form, 1, &wall());
    run.desk.notice(form, "start-over");
    let mut shown = run.shown();
    shown.is_change = true;
    shown.says.place.clear();
    run.hear(form, shown);
    let face = free(&run, form);
    assert_eq!(face.short_text, "All free", "the core tells it only once");
    assert_eq!(face.day_text, "Wednesday 16 December");
    assert_eq!(run.face(form).places.len(), 3);
    run.effects();
    // What was looked for is over: a time counts at once again.
    run.desk.nudge(form, 1, false, &wall());
    assert_eq!(run.values().len(), 1);
}
