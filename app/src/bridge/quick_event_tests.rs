//! What the small panel reads and saves. Today is Thursday 17 December 2026.

use my_mail_core::AccountKind;
use my_mail_core::calendar::{CalendarRights, Look, Offers, Shape};

use super::super::calendar_rows::tests::{all_day, day, timed, wall};
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

fn id(raw: i64) -> CalendarId {
    CalendarId::from_raw(raw).expect("a calendar")
}

/// A calendar that can only be read, the main one, and another.
fn logic() -> QuickLogic {
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    let listed = |raw, name: &str, add| ListedCalendar {
        id: id(raw),
        account: work.id,
        name: name.to_owned(),
        look: Look {
            swatch: 0,
            shape: Shape::Square,
        },
        is_hidden: false,
        is_main: raw == 3,
        is_opened: false,
        colleague: None,
        is_closed: false,
        waits: false,
        is_going: false,
        offers: Offers {
            is_for_new: raw == 3,
            ..Offers::default()
        },
        rights: CalendarRights {
            add,
            ..CalendarRights::default()
        },
    };
    let mut logic = QuickLogic {
        calendars: vec![
            listed(1, "Holidays", false),
            listed(2, "Team", true),
            listed(3, "Calendar", true),
        ],
        ..QuickLogic::default()
    };
    logic.data.apply(&Event::Accounts(vec![work]));
    logic
}

fn begun(typed: &str) -> QuickLogic {
    let mut logic = logic();
    logic.begin(timed(17, 14, 1), typed);
    logic
}

/// The title and the time that come of what is typed.
fn made(typed: &str, begun: OccurrenceTime) -> (String, OccurrenceTime) {
    let (quick, time) = read(typed, begun, &calendar(NOW), &wall());
    (quick.title, time)
}

#[test]
fn the_time_is_the_chosen_one_until_another_is_typed() {
    let chosen = timed(17, 14, 2);
    assert_eq!(made("Lunch", chosen), ("Lunch".to_owned(), chosen));
    // As long as it was.
    assert_eq!(
        made("Lunch 12:00", chosen),
        ("Lunch".to_owned(), timed(17, 12, 2))
    );
    assert_eq!(
        made("Lunch 12:00-13:00", chosen),
        ("Lunch".to_owned(), timed(17, 12, 1))
    );
    // Over midnight.
    assert_eq!(
        made("Party 22:00-02:00", chosen),
        ("Party".to_owned(), timed(17, 22, 4))
    );
    // An event of whole days becomes one of an hour.
    assert_eq!(
        made("Lunch 12:00", all_day(17, 19)),
        ("Lunch".to_owned(), timed(17, 12, 1))
    );
    assert_eq!(
        made("Fair tomorrow", all_day(17, 19)),
        ("Fair".to_owned(), all_day(18, 20))
    );
    assert_eq!(
        made("Lunch tomorrow", chosen),
        ("Lunch".to_owned(), timed(18, 14, 2))
    );
}

#[test]
fn what_was_read_is_said_with_the_title_that_stays() {
    let said = |typed| begun(typed).face(&calendar(NOW), &wall()).read_text;
    assert_eq!(said("Lunch"), "");
    assert_eq!(
        said("Lunch 12:00"),
        "The time was read from what you typed. The title will be “Lunch”."
    );
    assert_eq!(
        said("Lunch tomorrow"),
        "The day was read from what you typed. The title will be “Lunch”."
    );
    assert_eq!(
        said("Lunch tomorrow 12:00"),
        "The day and the time were read from what you typed. The title will be “Lunch”."
    );
}

#[test]
fn it_goes_to_the_calendar_for_new_events_until_another_is_chosen() {
    let mut logic = begun("Lunch");
    let face = logic.face(&calendar(NOW), &wall());
    assert!(face.calendar_text.ends_with(" · Calendar"));
    // What can only be read isn't offered.
    let names: Vec<_> = face
        .calendars
        .0
        .iter()
        .map(|one| one.text.clone())
        .collect();
    assert!(
        names.len() == 2 && names[0].ends_with(" · Team"),
        "{names:?}"
    );
    logic.calendar = Some(id(2));
    assert!(
        logic
            .face(&calendar(NOW), &wall())
            .calendar_text
            .ends_with(" · Team")
    );
    // It was deleted meanwhile.
    logic.calendars.remove(1);
    assert!(
        logic
            .face(&calendar(NOW), &wall())
            .calendar_text
            .ends_with(" · Calendar")
    );
    logic.calendars.clear();
    assert_eq!(logic.face(&calendar(NOW), &wall()), Face::default());
    assert_eq!(logic.save(&calendar(NOW), &wall()), None);
}

#[test]
fn it_is_saved_once() {
    let mut logic = begun("Lunch 12:00");
    let (act, about) = logic.save(&calendar(NOW), &wall()).expect("it is saved");
    let Act::Make {
        calendar: to,
        draft,
    } = act
    else {
        panic!("{act:?}")
    };
    assert_eq!((to, draft.says.title.as_deref()), (id(3), Some("Lunch")));
    let EventTime::Timed { start, .. } = &draft.time else {
        panic!("{:?}", draft.time)
    };
    assert_eq!(
        (start.0.day(), start.0.second_of_day()),
        (day(17), 12 * 3_600)
    );
    assert_eq!(
        about.doing,
        Doing::Make("Thu 17 December, 12:00".to_owned())
    );
    assert!(!logic.face(&calendar(NOW), &wall()).can_save);
    assert_eq!(logic.save(&calendar(NOW), &wall()), None);
}

#[test]
fn an_answer_to_the_event_before_leaves_this_one_alone() {
    let mut logic = begun("Lunch 12:00");
    logic.save(&calendar(NOW), &wall()).expect("it is saved");
    assert_eq!(logic.made(false), Made::Stays, "with what was typed");
    assert!(logic.face(&calendar(NOW), &wall()).can_save);
    logic.save(&calendar(NOW), &wall()).expect("once more");
    // The panel was closed and another event begun before the core answered.
    let time = logic.time.expect("it was begun");
    logic.begin(time, "Dinner");
    assert_eq!(logic.made(true), Made::Stays);
    assert_eq!(logic.face(&calendar(NOW), &wall()).title, "Dinner");
    logic.save(&calendar(NOW), &wall()).expect("the other one");
    assert_eq!(logic.made(true), Made::Over);
    assert_eq!(logic.time, None);
}

#[test]
fn the_form_goes_on_with_what_was_typed() {
    let mut logic = begun("Lunch tomorrow 12:00");
    assert_eq!(
        logic.more(&calendar(NOW), &wall()),
        Some(Opening::New {
            calendar: Some(id(3)),
            time: timed(18, 12, 1),
            title: "Lunch".to_owned(),
            with_people: false,
        })
    );
    assert_eq!(logic.time, None, "it stands in the form now");
    assert_eq!(logic.more(&calendar(NOW), &wall()), None);

    let mut logic = begun("Lunch");
    logic.save(&calendar(NOW), &wall()).expect("it is saved");
    assert_eq!(logic.more(&calendar(NOW), &wall()), None, "not twice");
}

#[test]
fn what_was_typed_can_be_brought_back_after_the_panel_was_closed() {
    let throw = |logic: &mut QuickLogic| logic.throw_away(&calendar(NOW), &wall());
    let mut logic = begun("Lunch with Sam 12:00-13:00");
    logic.calendar = Some(id(2));
    let (title, thrown) = throw(&mut logic).expect("it was typed");
    // The title it would have had, without the time that was read from it.
    assert_eq!(title, "Lunch with Sam");
    assert_eq!(logic.new_event(&calendar(NOW), &wall()), None);
    // Closed twice, it is thrown away once.
    assert_eq!(throw(&mut logic), None);

    // Another event was begun meanwhile: this one takes its place, as it was.
    logic.begin(timed(18, 9, 1), "Dinner");
    logic.bring_back(&thrown);
    assert_eq!(
        (logic.time, logic.typed.as_str(), logic.calendar),
        (
            Some(timed(17, 14, 1)),
            "Lunch with Sam 12:00-13:00",
            Some(id(2))
        )
    );
    assert!(logic.face(&calendar(NOW), &wall()).can_save);
}

#[test]
fn a_panel_without_words_and_one_that_is_saved_throw_nothing_away() {
    let throw = |logic: &mut QuickLogic| logic.throw_away(&calendar(NOW), &wall());
    for typed in ["", "  "] {
        let mut logic = begun(typed);
        assert_eq!((throw(&mut logic), logic.time), (None, None));
    }
    // On its way to the core.
    let mut logic = begun("Lunch 12:00");
    logic.save(&calendar(NOW), &wall()).expect("it is saved");
    assert_eq!((throw(&mut logic), logic.time), (None, None));
}

/// The panel was closed while the core had it: nothing of it is lost until it is stored.
#[test]
fn what_could_not_be_saved_comes_back_after_the_panel_was_closed() {
    let throw = |logic: &mut QuickLogic| logic.throw_away(&calendar(NOW), &wall());
    let save = |logic: &mut QuickLogic| {
        logic.save(&calendar(NOW), &wall()).expect("it is saved");
    };
    let lost = Made::Lost(
        "Lunch".to_owned(),
        Thrown {
            time: timed(17, 14, 1),
            typed: "Lunch 12:00".to_owned(),
            calendar: Some(id(3)),
        },
    );
    let mut logic = begun("Lunch 12:00");
    save(&mut logic);
    assert_eq!(throw(&mut logic), None);
    assert_eq!(logic.made(false), lost);
    assert_eq!(logic.made(false), Made::Stays, "once");

    // Another event is written, and sent off too, before the answers: each has its own.
    let mut logic = begun("Lunch 12:00");
    save(&mut logic);
    logic.begin(timed(18, 9, 1), "Dinner");
    assert!(logic.face(&calendar(NOW), &wall()).can_save);
    save(&mut logic);
    assert_eq!(logic.save(&calendar(NOW), &wall()), None, "not twice");
    assert_eq!(logic.made(false), lost);
    assert_eq!(logic.face(&calendar(NOW), &wall()).title, "Dinner");
    assert_eq!(logic.made(true), Made::Over);

    // The reason stays, with the way back to what was typed.
    let why = "Couldn't save “Lunch”.".to_owned();
    let Made::Lost(_, thrown) = &lost else {
        panic!("{lost:?}")
    };
    let offer = Some(("Try again", Offer::QuickEvent(thrown.clone())));
    let told = not_saved(why.clone(), lost);
    assert_eq!(
        (told.offer, told.text.as_str(), told.error),
        (offer, why.as_str(), true)
    );
    assert_eq!(not_saved(why.clone(), Made::Stays), Notice::error(why));

    // Stored, there is nothing to say.
    let mut logic = begun("Lunch 12:00");
    save(&mut logic);
    throw(&mut logic);
    assert_eq!((logic.made(true), logic.time), (Made::Stays, None));
}

#[test]
fn another_calendar_for_new_events_counts_more_than_the_one_chosen_here() {
    let mut logic = begun("Lunch");
    let mut listed = logic.calendars.clone();
    logic.calendar = Some(id(2));
    logic.set_calendars(listed.clone());
    assert_eq!(logic.place().map(|one| one.id), Some(id(2)));
    // The user chooses a third one for them, in the left pane.
    listed.push(ListedCalendar {
        id: id(4),
        offers: Offers {
            is_for_new: true,
            ..Offers::default()
        },
        ..listed[1].clone()
    });
    listed[2].offers.is_for_new = false;
    logic.set_calendars(listed);
    assert_eq!(logic.place().map(|one| one.id), Some(id(4)));
}
