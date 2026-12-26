//! The words of the form, over the meeting of the board: Wednesday 16 December 2026, 11:00 to 12:00. Now is Thursday the 17th, 10:00.

use my_mail_core::Timestamp;
use my_mail_core::calendar::{
    AttendeeKind, Edits, EventClock, EventTime, FormFields, FormOffers, Invitee, Keeping, Key,
    LocalTime,
};

use super::super::calendar_rows::tests::{day, timed};
use super::super::when::tests::{NOW, calendar};
use super::*;

/// `jonas@example.com`, who is needed.
pub(in crate::bridge) fn guest(name: &str, address: &str) -> Invitee {
    Invitee {
        address: address.parse().expect("an address"),
        name: name.to_owned(),
        kind: AttendeeKind::Required,
    }
}

pub(in crate::bridge) fn at(date: u8, from: u8, until: u8) -> EventTime {
    let clock = |hour| {
        let time = LocalTime::new(day(date), hour, 0, 0).expect("a time");
        (time, EventClock::Zone("Europe/Berlin".to_owned()))
    };
    EventTime::Timed {
        start: clock(from),
        end: clock(until),
    }
}

/// A new event in a calendar that has everything.
pub(in crate::bridge) fn form() -> ShownForm {
    ShownForm {
        key: None,
        is_change: false,
        calendar: None,
        calendars: Vec::new(),
        is_moving: false,
        says: FormFields {
            title: "Design review".to_owned(),
            place: "Room 4".to_owned(),
            time: at(16, 11, 12),
            repeats: None,
            people: Vec::new(),
            show_as: ShowAs::Busy,
            privacy: Privacy::Normal,
            categories: Vec::new(),
            reminder: Some(15),
            online: false,
        },
        words: WordsStand::Whole,
        edits: Edits::All,
        offers: FormOffers {
            is_known: true,
            online: Some(MeetingService::Teams),
            private: true,
            categories: true,
            show_as: vec![ShowAs::Free, ShowAs::Busy, ShowAs::Tentative],
            files: false,
            rich_text: true,
            free_busy: false,
        },
        unread_people: 0,
        files: Vec::new(),
        were_in: Vec::new(),
        sends: false,
        is_changed: false,
        is_held: false,
        loses_pictures: false,
        problems: Vec::new(),
        not_kept: Vec::new(),
        overlaps: Vec::new(),
        is_outside_work: false,
        elsewhere: None,
        keeping: Keeping::NotYet,
        written_at: None,
    }
}

fn category(name: &str) -> CategoryName {
    CategoryName::new(name).expect("a category")
}

fn texts(choices: &[Choice]) -> Vec<&str> {
    choices.iter().map(|one| one.text.as_str()).collect()
}

fn chosen(choices: &[Choice]) -> Vec<&str> {
    let chosen = choices.iter().filter(|one| one.chosen);
    chosen.map(|one| one.text.as_str()).collect()
}

#[test]
fn the_act_says_who_hears_of_it() {
    let mut form = form();
    assert_eq!(act(&form, 0), "Save");
    form.is_change = true;
    assert_eq!(act(&form, 0), "Save");
    form.sends = true;
    assert_eq!(act(&form, 5), "Send changes to 5 people");
    assert_eq!(act(&form, 1), "Send changes to 1 person");
    // Only a room is told.
    assert_eq!(act(&form, 0), "Send");
    form.is_change = false;
    assert_eq!(act(&form, 5), "Send");
    assert_eq!(window_title(" ", false), "New event");
    assert_eq!(window_title("Lunch", false), "Lunch");
    assert_eq!(window_title("Lunch", true), "Edit “Lunch”");
}

#[test]
fn what_is_wrong_stands_first_and_the_rest_is_only_said() {
    let mut form = form();
    form.overlaps = vec![Overlap {
        title: "Supplier call".to_owned(),
        time: timed(16, 13, 1),
    }];
    form.is_outside_work = true;
    form.not_kept = vec![EventField::ShowAs, EventField::Categories];
    let early = wrong(FormProblem::EndBeforeStart);
    let said = warnings(&form, &early, &calendar(NOW));
    let said: Vec<_> = said
        .iter()
        .map(|one| (one.icon, one.text.as_str(), one.tone))
        .collect();
    assert_eq!(
        said,
        [
            ("error", "The end is before the start.", "negative"),
            (
                "warning",
                "This calendar can't keep the category and how it shows you to others.",
                "warning"
            ),
            (
                "warning",
                "Overlaps with Supplier call, 13:00–14:00",
                "warning"
            ),
            ("clock", "Outside your working hours", "muted"),
        ]
    );
    let more = Overlap {
        title: "Lunch".to_owned(),
        time: OccurrenceTime::AllDay(day(16), day(17)),
    };
    form.overlaps.push(more.clone());
    let said = warnings(&form, &Wrong::default(), &calendar(NOW));
    assert_eq!(said[1].text, "Overlaps with Supplier call and 1 more");
    form.overlaps = vec![more];
    let said = warnings(&form, &Wrong::default(), &calendar(NOW));
    assert_eq!(said[1].text, "Overlaps with Lunch");
    // That of the people stands under their row.
    let people = Wrong {
        field: "people",
        text: NO_ADDRESS,
    };
    assert_ne!(warnings(&form, &people, &calendar(NOW))[0].text, NO_ADDRESS);
}

#[test]
fn every_problem_with_a_field_has_words() {
    assert_eq!(
        wrong(FormProblem::NoCalendar),
        Wrong {
            field: "calendar",
            text: "Give the event a calendar.",
        }
    );
    assert_eq!(wrong(FormProblem::NotPrivateThere).field, "calendar");
    // What is wrong with a file stands on its card, and not under When.
    let file = wrong(FormProblem::File);
    assert_eq!((file.field, file.text), ("files", ""));
    assert_eq!(warnings(&form(), &file, &calendar(NOW)), []);
    for without in [
        FormProblem::FilesComing,
        FormProblem::Gone,
        FormProblem::ChangedElsewhere,
        FormProblem::WordsTooLong,
    ] {
        assert_eq!(wrong(without), Wrong::default());
    }
}

#[test]
fn the_notice_says_what_matters_most() {
    let mut form = form();
    let over = |form: &ShownForm, is_known, asks_new| {
        let said = said(form, is_known, asks_new);
        let over = notice(form, said, &calendar(NOW));
        let ids: Vec<_> = over.actions.iter().map(|(id, _)| *id).collect();
        (over.text, ids)
    };
    let none = (String::new(), Vec::<&str>::new());
    assert_eq!(over(&form, false, false), none);

    form.loses_pictures = true;
    assert_eq!(
        over(&form, false, false).0,
        "The pictures in this text would be lost when you change it."
    );
    // 09:41.
    form.written_at = Some(Timestamp::from_unix_millis(NOW - 19 * 60_000));
    assert_eq!(
        over(&form, false, false),
        (
            "Your changes from 09:41 aren't sent yet.".to_owned(),
            vec!["go-on", "start-over"]
        )
    );
    assert_eq!(over(&form, true, false).1, Vec::<&str>::new());
    // Three days ago a clock alone would say nothing.
    form.written_at = Some(Timestamp::from_unix_millis(NOW - 3 * 86_400_000));
    assert_eq!(
        over(&form, false, false).0,
        "Your changes from 14 December aren't sent yet."
    );

    form.words = WordsStand::CannotBeRead;
    assert_eq!(
        over(&form, false, false).0,
        "my-mail couldn't read all of this event yet, so nothing can be saved. It tries again by itself."
    );

    let mut now = form.says.clone();
    now.place = "Room 2".to_owned();
    form.elsewhere = Some(Elsewhere {
        fields: vec![EventField::Place],
        now,
        at: Timestamp::from_unix_millis(NOW - 19 * 60_000),
    });
    assert_eq!(
        over(&form, false, false),
        (
            "This meeting was also changed, at 09:41: it is in Room 2 now.".to_owned(),
            vec!["take-over", "keep-mine"]
        )
    );
    if let Some(theirs) = &mut form.elsewhere {
        theirs.at = Timestamp::from_unix_millis(NOW - 3 * 86_400_000);
        theirs.fields = vec![EventField::Place];
    }
    assert_eq!(
        over(&form, false, false).0,
        "This meeting was also changed, on 14 December: it is in Room 2 now."
    );

    form.problems = vec![FormProblem::Gone];
    assert_eq!(
        over(&form, false, false),
        (
            "This event is gone. Somebody deleted it meanwhile.".to_owned(),
            vec!["as-new", "discard"]
        )
    );
    assert_eq!(over(&form, false, true).0, "This makes a new event.");
    form.says
        .people
        .push(guest("Jonas Weber", "jonas@example.com"));
    assert_eq!(
        over(&form, false, true),
        (
            "This makes a new event. Everybody in it gets a new invitation.".to_owned(),
            vec!["go-on-new", "go-back"]
        )
    );
}

#[test]
fn what_somebody_else_changed_is_named_where_all_of_it_can_be() {
    let mut form = form();
    let mut said = |fields: &[EventField], change: &dyn Fn(&mut FormFields)| {
        let mut now = form.says.clone();
        change(&mut now);
        form.elsewhere = Some(Elsewhere {
            fields: fields.to_vec(),
            now,
            at: Timestamp::from_unix_millis(NOW - 19 * 60_000),
        });
        let over = notice(&form, Some(Said::Elsewhere), &calendar(NOW));
        let rest = over
            .text
            .strip_prefix("This meeting was also changed, at 09:41");
        rest.expect("the same beginning").to_owned()
    };
    let nothing = |_: &mut FormFields| {};
    let time = [EventField::Time];
    assert_eq!(
        said(&time, &|now| now.time = at(16, 14, 15)),
        ": it is at 14:00–15:00 now."
    );
    // The hours alone would hide that it is on another day, and whole days have none.
    assert_eq!(
        said(&time, &|now| now.time = at(17, 14, 15)),
        ": it is on Thursday 17 December, 14:00–15:00 now."
    );
    let over_midnight = |now: &mut FormFields| {
        let (EventTime::Timed { start, .. }, EventTime::Timed { end, .. }) =
            (at(17, 22, 23), at(18, 1, 2))
        else {
            panic!("hours");
        };
        now.time = EventTime::Timed { start, end };
    };
    assert_eq!(
        said(&time, &over_midnight),
        ": it is on Thursday 17 December, 22:00 – Friday 18 December, 02:00 now."
    );
    let whole = |now: &mut FormFields| {
        now.time = EventTime::AllDay {
            first: day(16),
            until: day(17),
        };
    };
    assert_eq!(
        said(&time, &whole),
        ": it is on Wednesday 16 December, all day now."
    );
    let several = |now: &mut FormFields| {
        now.time = EventTime::AllDay {
            first: day(16),
            until: day(19),
        };
    };
    assert_eq!(
        said(&time, &several),
        ": it is on Wednesday 16 December – Friday 18 December now."
    );
    let title = [EventField::Title];
    assert_eq!(
        said(&title, &|now| now.title = "Offsite in Bergen".to_owned()),
        ": it is called “Offsite in Bergen” now."
    );
    assert_eq!(
        said(&[EventField::People], &nothing),
        ": its people are others now."
    );
    // It has no place any more.
    assert_eq!(said(&[EventField::Place], &|now| now.place.clear()), ".");
    assert_eq!(said(&[EventField::Description], &nothing), ".");
    // Several, in the order of the form, whatever order they come in.
    let several = [EventField::Description, EventField::Place, EventField::Time];
    assert_eq!(
        said(&several, &nothing),
        ": its time, place and text are others now."
    );
    let two = [EventField::Title, EventField::People];
    assert_eq!(
        said(&two, &nothing),
        ": its title and people are others now."
    );
    // The reminder has no word here: the rest alone would say that nothing else is different.
    let more = [EventField::Title, EventField::Time, EventField::Reminder];
    assert_eq!(said(&more, &nothing), ".");
}

#[test]
fn what_the_calendar_can_t_keep_is_one_line() {
    use EventField::{Categories, Files, Online, ShowAs, Title};
    for (fields, words) in [
        (vec![], None),
        (vec![Title], None),
        (
            vec![ShowAs],
            Some("This calendar can't keep how the event shows you to others."),
        ),
        (vec![Online], Some("This calendar has no online meetings.")),
        (
            vec![Categories],
            Some("This calendar can't keep the category."),
        ),
        (
            vec![Categories, Online],
            Some("This calendar can't keep the category and the online meeting."),
        ),
        (
            vec![Files],
            Some("This calendar can't keep the attached files."),
        ),
        (
            vec![Files, Categories],
            Some("This calendar can't keep the category and the attached files."),
        ),
        (
            vec![ShowAs, Categories, Online],
            Some(
                "This calendar can't keep the category, how it shows you to others and the online meeting.",
            ),
        ),
    ] {
        assert_eq!(not_kept(&fields).as_deref(), words);
    }
}

#[test]
fn people_who_can_t_be_shown_are_counted() {
    let mut form = form();
    assert_eq!(people_note(&form), "");
    form.unread_people = 1;
    assert_eq!(
        people_note(&form),
        "1 person in this meeting can't be shown here, so its people can't be changed."
    );
    form.unread_people = 2;
    assert_eq!(
        people_note(&form),
        "2 people in this meeting can't be shown here, so its people can't be changed."
    );
}

#[test]
fn a_new_event_is_asked_about_only_where_it_means_more() {
    let mut form = form();
    assert!(!asks_before_new(&form));
    form.says
        .people
        .push(guest("Jonas Weber", "jonas@example.com"));
    assert!(asks_before_new(&form));
    form.says.people.clear();
    form.key = Some(Key::Draft(1));
    assert!(!asks_before_new(&form));
}

#[test]
fn the_repeat_menu_speaks_of_its_day() {
    let mut form = form();
    let now = calendar(NOW);
    assert_eq!(repeat_text(&form, &now), "Doesn't repeat");
    let lines = repeats(&form, &now);
    assert_eq!(
        texts(&lines),
        [
            "Doesn't repeat",
            "Every day",
            "Every weekday",
            "Every week on Wednesday",
            "Every month on the 16th",
            "Every year on 16 December",
            "Something else…"
        ]
    );
    assert_eq!(chosen(&lines), ["Doesn't repeat"]);
    for (id, words) in [
        ("day", "Every day"),
        ("weekday", "Every weekday"),
        ("week", "Every week on Wednesday"),
        ("month", "Every month on the 16th"),
        ("year", "Every year on 16 December"),
    ] {
        // However the user's week begins: with every week that makes no difference.
        let rule = rule_of(id, day(16), RepeatDay::ALL[6]).expect("a rule");
        assert_eq!(rule.check(day(16)), Ok(()), "{id}");
        form.says.repeats = Some(Repeats::By(rule));
        assert_eq!(repeat_text(&form, &now), words);
        assert_eq!(chosen(&repeats(&form, &now)), [words]);
        form.says.repeats = Some(Repeats::By(RepeatRule {
            ends: RepeatEnd::After(8),
            ..rule
        }));
        assert_eq!(chosen(&repeats(&form, &now)), ["Something else…"]);
        assert!(repeat_text(&form, &now).ends_with(", 8 times"), "{id}");
    }
    assert_eq!(rule_of("none", day(16), RepeatDay::Monday), None);
    assert_eq!(rule_of("else", day(16), RepeatDay::Monday), None);
}

#[test]
fn a_repetition_only_the_server_knows_stays() {
    let mut form = form();
    form.says.repeats = Some(Repeats::OwnWay(vec!["FREQ=HOURLY".to_owned()]));
    assert_eq!(repeat_text(&form, &calendar(NOW)), "Stays as it is");
    assert_eq!(repeats(&form, &calendar(NOW)), []);
}

#[test]
fn the_reminders_are_the_usual_ones_and_its_own() {
    let mut form = form();
    let lines = reminders(&form);
    assert_eq!(
        texts(&lines),
        [
            "No reminder",
            "At the start",
            "5 minutes before",
            "10 minutes before",
            "15 minutes before",
            "30 minutes before",
            "1 hour before",
            "2 hours before",
            "1 day before"
        ]
    );
    assert_eq!(chosen(&lines), ["15 minutes before"]);
    form.says.reminder = Some(45);
    assert_eq!(chosen(&reminders(&form)), ["45 minutes before"]);
    assert_eq!(reminders(&form).len(), 10);
    form.says.reminder = None;
    assert_eq!(reminder_text(None), "No reminder");
    assert_eq!(chosen(&reminders(&form)), ["No reminder"]);
    // Nobody wants to hear of a whole day five minutes before it.
    form.says.time = time::all_day(&form.says.time);
    assert_eq!(
        texts(&reminders(&form)),
        [
            "No reminder",
            "At the start",
            "1 day before",
            "2 days before",
            "7 days before"
        ]
    );
    assert_eq!(reminder_values(&form)[3], Some(2_880));
}

#[test]
fn categories_are_put_on_and_taken_off() {
    let mut form = form();
    let known = [category("Project"), category("Travel")];
    assert_eq!(category_text(&form), "Category");
    let lines = categories(&form, &known);
    assert_eq!(texts(&lines), ["None", "Project", "Travel"]);
    assert_eq!(chosen(&lines), ["None"]);
    assert_eq!(
        toggled(&form, &known, 2),
        Some(FormValue::Categories(vec![category("Travel")]))
    );
    // One the account doesn't have any more stands there as well.
    form.says.categories = vec![category("travel"), category("Old")];
    assert_eq!(category_text(&form), "travel, Old");
    let lines = categories(&form, &known);
    assert_eq!(texts(&lines), ["None", "Project", "Travel", "Old"]);
    assert_eq!(chosen(&lines), ["Travel", "Old"]);
    assert_eq!(
        toggled(&form, &known, 2),
        Some(FormValue::Categories(vec![category("Old")]))
    );
    assert_eq!(
        toggled(&form, &known, 0),
        Some(FormValue::Categories(Vec::new()))
    );
    assert_eq!(toggled(&form, &known, 9), None);
    form.offers.categories = false;
    assert_eq!(categories(&form, &known), []);
}

#[test]
fn how_it_shows_and_where_it_is_held() {
    let form = form();
    assert_eq!(shows_as_text(&form), "Busy");
    let lines = shows_as(&form);
    assert_eq!(texts(&lines), ["Free", "Busy", "Maybe"]);
    assert_eq!(chosen(&lines), ["Busy"]);
    assert_eq!(online(None), "");
    assert_eq!(online(Some(MeetingService::Teams)), "Teams meeting");
    assert_eq!(online(Some(MeetingService::GoogleMeet)), "Google Meet");
    assert!(is_private(Privacy::Confidential) && !is_private(Privacy::Normal));
}
