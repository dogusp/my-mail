//! The desk of the forms: what the core hears of what is typed, and what the window shows. Now is Thursday 17 December 2026, 10:00; the
//! meeting is on Wednesday the 16th, 11:00 to 12:00 in Berlin.

use my_mail_core::AccountKind;
use my_mail_core::calendar::{
    CalendarRights, EventId, Keeping, LocalTime, Look, Offers, RepeatEnd, Shape, ShowAs,
};

use super::super::calendar_rows::tests::{day, timed, wall};
use super::super::calendar_settings_view::tests::preferences;
use super::super::event_form_text::tests::{at, form, guest};
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

pub(super) fn id(raw: i64) -> CalendarId {
    CalendarId::from_raw(raw).expect("a calendar")
}

fn category(name: &str) -> CategoryName {
    CategoryName::new(name).expect("a category")
}

pub(super) struct Run {
    pub(super) desk: EventDesk,
    listed: Vec<ListedCalendar>,
}

impl Run {
    pub(super) fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let listed = |raw, name: &str, shape| ListedCalendar {
            id: id(raw),
            account: work.id,
            name: name.to_owned(),
            look: Look { swatch: 0, shape },
            is_hidden: false,
            is_main: raw == 1,
            is_opened: false,
            colleague: None,
            is_closed: false,
            waits: false,
            is_going: false,
            rights: CalendarRights::default(),
            offers: Offers::default(),
        };
        let listed = vec![
            listed(1, "Calendar", Shape::Square),
            listed(2, "Team", Shape::Ring),
        ];
        let mut desk = EventDesk::default();
        assert!(desk.apply(&Event::Accounts(vec![work])));
        assert!(desk.apply(&Event::Calendar(CalendarEvent::Calendars(listed.clone()))));
        Self { desk, listed }
    }

    pub(super) fn account(&self) -> AccountId {
        self.listed[0].account
    }

    /// A new event, open.
    pub(super) fn open() -> (Self, FormId) {
        let mut run = Self::new();
        let form = run.desk.open(Opening::New {
            calendar: None,
            time: timed(16, 10, 1),
            title: String::new(),
            with_people: false,
        });
        run.effects();
        let shown = run.shown();
        run.hear(form, shown);
        (run, form)
    }

    /// One that is changed.
    pub(super) fn change() -> (Self, FormId) {
        let mut run = Self::new();
        let form = run.desk.open(Opening::Edit {
            key: Key::Draft(7),
            title: "Offsite".to_owned(),
        });
        run.effects();
        let mut shown = run.shown();
        shown.is_change = true;
        run.hear(form, shown);
        (run, form)
    }

    pub(super) fn shown(&self) -> ShownForm {
        ShownForm {
            calendar: Some(id(1)),
            calendars: self.listed.clone(),
            ..form()
        }
    }

    pub(super) fn hear(&mut self, form: FormId, shown: ShownForm) {
        assert!(self.desk.apply(&Event::Calendar(CalendarEvent::Form {
            form,
            shown: Box::new(shown),
        })));
    }

    fn words(&mut self, form: FormId, words: ShownWords) {
        assert!(
            self.desk
                .apply(&Event::Calendar(CalendarEvent::FormWords { form, words }))
        );
    }

    pub(super) fn end(&mut self, form: FormId, end: FormEnd) -> Vec<Effect> {
        assert!(
            self.desk
                .apply(&Event::Calendar(CalendarEvent::FormEnded { form, end }))
        );
        self.effects()
    }

    pub(super) fn effects(&mut self) -> Vec<Effect> {
        self.desk.take_effects()
    }

    /// What was sent to the core since the last look.
    pub(super) fn acts(&mut self) -> Vec<FormAct> {
        let effects = self.effects();
        let act = |effect| match effect {
            Effect::Send(CalendarCommand::Form { act, .. }) => act,
            other => panic!("{other:?}"),
        };
        effects.into_iter().map(act).collect()
    }

    pub(super) fn values(&mut self) -> Vec<FormValue> {
        let value = |act| match act {
            FormAct::Set(value) => value,
            other => panic!("{other:?}"),
        };
        self.acts().into_iter().map(value).collect()
    }

    pub(super) fn face(&self, form: FormId) -> Face {
        around(|around| self.desk.face(form, around).expect("a form"))
    }

    pub(super) fn send(&mut self, form: FormId) -> Vec<Effect> {
        around(|around| self.desk.send(form, around));
        self.effects()
    }
}

pub(super) fn around<R>(call: impl FnOnce(&Around<'_>) -> R) -> R {
    call(&Around {
        calendar: &calendar(NOW),
        wall: &wall(),
        categories: &|_| vec![(category("Project"), "blue"), (category("Travel"), "green")],
    })
}

fn addresses(entries: Option<Vec<RecipientEntry>>) -> Vec<String> {
    let entries = entries.expect("a form");
    entries.iter().map(entry_text).collect()
}

#[test]
fn a_window_comes_with_what_the_core_says() {
    let mut run = Run::new();
    let time = timed(16, 10, 1);
    let form = run.desk.open(Opening::New {
        calendar: Some(id(2)),
        time,
        title: "Lunch".to_owned(),
        with_people: true,
    });
    assert_eq!(
        run.acts(),
        [FormAct::New {
            calendar: Some(id(2)),
            time,
            title: "Lunch".to_owned(),
        }]
    );
    assert_eq!(run.desk.windows(), [] as [FormId; 0]);
    assert_eq!(around(|around| run.desk.face(form, around)), None);
    let shown = run.shown();
    run.hear(form, shown);
    assert_eq!(run.desk.windows(), [form]);
    assert_eq!(run.face(form).starts_at, "people");
    let edited = run.desk.open(Opening::Edit {
        key: Key::Draft(7),
        title: "Offsite".to_owned(),
    });
    let resumed = run.desk.open(Opening::Resume(3));
    run.desk.open(Opening::BringBack);
    assert_eq!(
        run.acts(),
        [
            FormAct::Edit { key: Key::Draft(7) },
            FormAct::Resume { draft: 3 },
            FormAct::BringBack
        ]
    );
    assert!(edited != resumed && form != edited);
    // Of a form nobody opened nothing is shown.
    let shown = run.shown();
    run.hear(99, shown);
    assert_eq!(run.desk.windows(), [form]);
}

#[test]
fn it_is_shown_as_the_board_has_it() {
    let (run, form) = Run::open();
    let face = run.face(form);
    assert_eq!(face.window_title, "Design review");
    assert_eq!(face.act_text, "Save");
    assert_eq!(face.kept_text, "");
    assert_eq!(face.calendar_text, "Work · Calendar");
    assert_eq!(face.shape, "square");
    let chosen: Vec<_> = face.calendars.0.iter().map(|one| one.chosen).collect();
    assert_eq!(chosen, [true, false]);
    assert_eq!(face.date_text, "Wed 16 December");
    assert_eq!(face.until_date_text, "");
    assert_eq!(
        (face.from_text.as_str(), face.until_text.as_str()),
        ("11:00", "12:00")
    );
    assert_eq!(face.length_text, "1 h");
    assert_eq!(face.zone_text, "Berlin time (UTC+1)");
    assert_eq!(face.repeat_text, "Doesn't repeat");
    assert_eq!(face.reminder_text, "15 minutes before");
    assert_eq!(face.online_text, "Teams meeting");
    assert_eq!((face.problem_field, face.problem_text), ("", ""));
    assert!(!face.held && !face.own_part && !face.all_day && !face.people_fixed);
    assert_eq!(face.notice, Over::default());
}

#[test]
fn what_is_typed_counts_before_the_core_has_answered() {
    let (mut run, form) = Run::open();
    run.desk.set_title(form, "Desi");
    run.desk.set_title(form, "Design");
    run.desk.set_place(form, "Room 2");
    assert_eq!(
        run.values(),
        [
            FormValue::Title("Desi".to_owned()),
            FormValue::Title("Design".to_owned()),
            FormValue::Place("Room 2".to_owned())
        ]
    );
    // The answer to the first letters is not shown over the later ones.
    let mut shown = run.shown();
    shown.says.title = "Desi".to_owned();
    run.hear(form, shown.clone());
    let face = run.face(form);
    assert_eq!(
        (face.title.as_str(), face.place.as_str()),
        ("Design", "Room 2")
    );
    // What somebody else wrote and was taken over is.
    shown.says.title = "Design review 2".to_owned();
    run.hear(form, shown);
    assert_eq!(run.face(form).title, "Design review 2");
}

#[test]
fn the_times_are_read_and_the_length_stays() {
    let (mut run, form) = Run::open();
    run.desk.type_time(form, End::Start, "14:00");
    assert_eq!(run.values(), [FormValue::Time(at(16, 14, 15))]);
    assert_eq!(run.face(form).until_text, "15:00");
    run.desk.type_time(form, End::Finish, "16:00");
    assert_eq!(run.values(), [FormValue::Time(at(16, 14, 16))]);
    assert_eq!(run.face(form).length_text, "2 h");
    // The same time once more is no change.
    run.desk.type_time(form, End::Finish, "16");
    assert_eq!(run.values(), []);
    run.desk.set_day(form, End::Start, day(20));
    assert_eq!(run.values(), [FormValue::Time(at(20, 14, 16))]);
    assert_eq!(run.desk.day(form, End::Start), Some(day(20)));
    assert_eq!(run.desk.day(form, End::Finish), Some(day(20)));
    assert_eq!(run.desk.day(99, End::Start), None);
}

#[test]
fn a_time_that_can_t_be_read_keeps_it_from_being_sent() {
    let (mut run, form) = Run::open();
    for (which, field) in [(End::Start, "when"), (End::Finish, "until")] {
        run.desk.type_time(form, which, "lunch");
        assert_eq!(run.values(), [], "nothing is guessed");
        let face = run.face(form);
        assert_eq!(
            (face.problem_field, face.problem_text),
            (field, "Type a time like 08:00.")
        );
        assert_eq!(face.warnings.0[0].text, "Type a time like 08:00.");
        assert_eq!(
            run.send(form),
            [
                Effect::Problem(form),
                Effect::Announce(form, "Type a time like 08:00.".to_owned())
            ]
        );
        assert!(!run.face(form).held);
        let right = if which == End::Start {
            "11:00"
        } else {
            "12:00"
        };
        run.desk.type_time(form, which, right);
        assert_eq!(run.face(form).problem_field, "");
    }
}

#[test]
fn an_end_before_the_start_is_said_at_once() {
    let (mut run, form) = Run::open();
    run.desk.type_time(form, End::Finish, "10:00");
    let face = run.face(form);
    assert_eq!(
        (face.problem_field, face.problem_text),
        ("until", "The end is before the start.")
    );
    assert_eq!(face.length_text, "");
    // It is put right, and the core still says it of the time before.
    let mut shown = run.shown();
    shown.says.time = at(16, 11, 10);
    shown.problems = vec![FormProblem::EndBeforeStart];
    run.desk.type_time(form, End::Finish, "13:00");
    run.hear(form, shown);
    assert_eq!(run.face(form).problem_field, "");
    run.effects();
    assert!(matches!(run.send(form).as_slice(), [Effect::Ask(..)]));
}

#[test]
fn whole_days_come_and_go() {
    let (mut run, form) = Run::open();
    run.desk.set_all_day(form, true, &wall());
    let face = run.face(form);
    assert!(face.all_day);
    assert_eq!(face.until_date_text, "Wed 16 December");
    assert_eq!(
        (face.from_text, face.length_text, face.zone_text),
        (String::new(), String::new(), String::new())
    );
    run.desk.set_day(form, End::Finish, day(18));
    assert_eq!(run.face(form).until_date_text, "Fri 18 December");
    run.desk.set_all_day(form, false, &wall());
    let face = run.face(form);
    assert_eq!(face.from_text, "11:00");
    assert_eq!(face.until_date_text, "Fri 18 December");
    assert_eq!(run.values().len(), 3);
    run.desk.set_zone(form, "America/New_York");
    assert_eq!(run.face(form).zone_text, "New York time (UTC-5)");
}

#[test]
fn people_are_in_one_row_and_what_is_no_address_stays() {
    let (mut run, form) = Run::open();
    assert_eq!(
        run.desk.typed(form, Row::People, "jonas@example.com, mar"),
        "mar"
    );
    run.desk.add(form, Row::Optional, "Sam <sam@example.org>");
    run.desk.add(form, Row::People, "nobody");
    assert_eq!(
        addresses(run.desk.entries(form, Row::People)),
        ["jonas@example.com", "nobody"]
    );
    let kinds = |values: &[FormValue]| match values.last() {
        Some(FormValue::People(people)) => people
            .iter()
            .map(|one| (one.address.as_str().to_owned(), one.kind))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let values = run.values();
    // What is no address is only here.
    assert_eq!(values.len(), 2);
    assert_eq!(
        kinds(&values),
        [
            ("jonas@example.com".to_owned(), AttendeeKind::Required),
            ("sam@example.org".to_owned(), AttendeeKind::Optional)
        ]
    );
    // Nobody is needed and optional at once.
    run.desk.add(form, Row::Optional, "jonas@example.com");
    assert_eq!(addresses(run.desk.entries(form, Row::People)), ["nobody"]);
    assert_eq!(
        kinds(&run.values()),
        [
            ("sam@example.org".to_owned(), AttendeeKind::Optional),
            ("jonas@example.com".to_owned(), AttendeeKind::Optional)
        ]
    );

    assert_eq!(run.face(form).problem_field, "");
    assert_eq!(
        run.send(form),
        [
            Effect::Problem(form),
            Effect::Announce(form, "This isn't a valid address".to_owned())
        ]
    );
    let face = run.face(form);
    assert_eq!(face.problem_field, "people");
    // It stands under its row and not under When.
    assert_eq!(
        face.warnings.0,
        [] as [crate::bridge::event_form_text::Warning; 0]
    );
    assert_eq!(run.desk.remove(form, Row::People, 0), "nobody");
    assert_eq!(run.desk.remove(form, Row::People, 4), "");
    assert_eq!(run.face(form).problem_field, "");
    assert_eq!(run.effects(), []);
}

#[test]
fn a_room_stays_one_and_those_who_can_t_be_read_are_not_uninvited() {
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    shown.is_change = true;
    let mut room = guest("Room 4", "room4@example.com");
    room.kind = AttendeeKind::Resource;
    let mut sam = guest("Sam", "sam@example.org");
    sam.kind = AttendeeKind::Optional;
    shown.says.people = vec![room.clone(), sam.clone()];
    shown.sends = true;
    run.hear(form, shown.clone());
    assert!(run.face(form).optional_shown);
    run.desk.add(form, Row::People, "jonas@example.com");
    let values = run.values();
    let [FormValue::People(people)] = values.as_slice() else {
        panic!("{values:?}");
    };
    assert_eq!(people[0], room);
    assert_eq!(people[2], sam);
    assert_eq!(run.face(form).act_text, "Send changes to 2 people");

    shown.unread_people = 4;
    shown.says.people.clone_from(people);
    run.hear(form, shown);
    let face = run.face(form);
    assert!(face.people_fixed);
    assert_eq!(
        face.people_note,
        "4 people in this meeting can't be shown here, so its people can't be changed."
    );
    assert_eq!(run.face(form).act_text, "Send changes to 6 people");
    run.desk.add(form, Row::People, "mara@example.com");
    run.desk.remove(form, Row::People, 0);
    assert_eq!(run.effects(), []);
    assert_eq!(
        run.desk.entries(form, Row::People).as_ref().map(Vec::len),
        Some(2)
    );
}

/// Whoever is taken out hears of it as well.
#[test]
fn everybody_who_hears_of_a_change_is_counted() {
    let (mut run, form) = Run::change();
    let mut room = guest("Room 4", "room4@example.com");
    room.kind = AttendeeKind::Resource;
    let jonas = guest("Jonas Weber", "jonas@example.com");
    let mut shown = run.shown();
    (shown.is_change, shown.sends) = (true, true);
    shown.says.people = vec![jonas.clone(), room.clone()];
    shown.were_in = vec![jonas.address.clone(), "mara@example.com".parse().unwrap()];
    run.hear(form, shown.clone());
    assert_eq!(run.face(form).act_text, "Send changes to 2 people");
    // Before the core has answered, and whatever case they are typed in.
    run.desk.remove(form, Row::People, 0);
    assert_eq!(run.face(form).act_text, "Send changes to 2 people");
    run.desk.add(form, Row::People, "JONAS@example.com");
    run.desk.add(form, Row::People, "sam@example.org");
    assert_eq!(run.face(form).act_text, "Send changes to 3 people");
    // Only a room is left, and only a room was there.
    let (mut run, form) = Run::change();
    (shown.says.people, shown.were_in) = (vec![room], Vec::new());
    run.hear(form, shown.clone());
    assert_eq!(run.face(form).act_text, "Send");
    // The last one is taken out.
    shown.says.people = Vec::new();
    shown.were_in = vec![jonas.address];
    run.hear(form, shown);
    assert_eq!(run.face(form).act_text, "Send changes to 1 person");
}

/// "…, so nothing can be saved": neither by the button nor by the keys. What was written can still be thrown away or kept.
#[test]
fn nothing_is_sent_of_an_event_that_could_not_be_read() {
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    shown.is_change = true;
    shown.is_changed = true;
    shown.words = WordsStand::CannotBeRead;
    run.hear(form, shown.clone());
    let face = run.face(form);
    assert!(!face.can_send && !face.held && face.can_discard);
    assert!(face.notice.text.ends_with("It tries again by itself."));
    assert_eq!(run.send(form), [Effect::Notice(form)], "it says why");
    run.desk.set_title(form, "Mine");
    assert_eq!(run.values(), [FormValue::Title("Mine".to_owned())]);
    run.desk.discard(form);
    run.desk.close(form);
    assert_eq!(run.acts(), [FormAct::Discard, FormAct::Close]);
    // It was read meanwhile; while it is being read nobody has to wait.
    for words in [WordsStand::Whole, WordsStand::InPart, WordsStand::Reading] {
        shown.words = words;
        run.hear(form, shown.clone());
        assert!(run.face(form).can_send);
    }
    run.effects();
    assert!(matches!(run.send(form).as_slice(), [Effect::Ask(..)]));
}

/// The event can't be changed any more: what was written to it is still the user's.
#[test]
fn what_can_t_be_sent_any_more_can_be_thrown_away() {
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    (shown.is_change, shown.is_changed) = (true, true);
    shown.edits = Edits::Nothing;
    run.hear(form, shown);
    let face = run.face(form);
    assert!(face.held && !face.can_send && face.can_discard);
    assert_eq!(run.send(form), []);
    run.desk.discard(form);
    assert_eq!(run.acts(), [FormAct::Discard]);
}

#[test]
fn it_is_sent_once_and_held_meanwhile() {
    let (mut run, form) = Run::open();
    let effects = run.send(form);
    let [Effect::Ask(asked, about)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(*asked, form);
    assert_eq!(about.title, "Design review");
    assert_eq!(about.calendar, Some(id(1)));
    assert_eq!(about.row, -1);
    assert!(matches!(&about.doing, Doing::Make(when) if when.contains("Wed 16 December")));
    let face = run.face(form);
    assert!(face.held && !face.can_send && !face.can_discard);
    assert_eq!(face.kept_text, "Saving…", "why nothing can be done with it");
    assert_eq!(run.send(form), []);
    run.desk.set_title(form, "Other");
    run.desk.set_private(form, true);
    run.desk.discard(form);
    assert_eq!(run.effects(), []);

    // "Go back".
    run.desk.stays(form, None);
    assert_eq!(run.effects(), []);
    let face = run.face(form);
    assert!(!face.held && face.can_send && face.can_discard);
    run.desk.set_title(form, "Other");
    assert_eq!(run.values(), [FormValue::Title("Other".to_owned())]);
    run.desk.stays(99, None);
}

#[test]
fn a_change_says_what_it_does() {
    let (mut run, form) = Run::change();
    let doing = |effects: Vec<Effect>| match effects.as_slice() {
        [Effect::Ask(_, about)] => about.doing.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(doing(run.send(form)), Doing::Change);
    run.desk.stays(form, None);
    run.desk.type_time(form, End::Start, "14:00");
    run.effects();
    assert!(matches!(doing(run.send(form)), Doing::Time(_)));
    assert_eq!(run.face(form).window_title, "Edit “Design review”");
}

#[test]
fn what_the_core_doesn_t_take_gets_the_keyboard_or_the_toast() {
    let (mut run, form) = Run::open();
    run.send(form);
    run.desk
        .stays(form, Some(Cannot::Unfinished(FormProblem::NoCalendar)));
    assert_eq!(
        run.effects(),
        [
            Effect::Problem(form),
            Effect::Announce(form, "Give the event a calendar.".to_owned())
        ]
    );
    let couldnt = Effect::Tell(Notice::error(
        "Couldn't save “Design review”. It can't repeat like that. Choose again how it repeats."
            .to_owned(),
    ));
    run.desk.stays(
        form,
        Some(Cannot::Unfinished(FormProblem::Repeats(
            my_mail_core::calendar::RepeatProblem::StartsElsewhere,
        ))),
    );
    assert_eq!(run.effects(), [couldnt]);
    let too_long = Effect::Tell(Notice::error(
        "The text is too long for an event. Make it shorter, or attach it as a file.".to_owned(),
    ));
    run.desk
        .stays(form, Some(Cannot::Unfinished(FormProblem::WordsTooLong)));
    assert_eq!(run.effects(), std::slice::from_ref(&too_long));
    // The same, known beforehand.
    let mut shown = run.shown();
    shown.problems = vec![FormProblem::WordsTooLong];
    run.hear(form, shown.clone());
    assert_eq!(run.effects(), std::slice::from_ref(&too_long), "at once");
    run.hear(form, shown.clone());
    assert_eq!(run.effects(), [], "and once");
    assert_eq!(run.send(form), [too_long]);
    // The notice over the rows says these.
    shown.problems = vec![FormProblem::Gone];
    run.hear(form, shown);
    assert_eq!(run.send(form), [Effect::Notice(form)]);
    run.desk
        .stays(form, Some(Cannot::Unfinished(FormProblem::Gone)));
    assert_eq!(run.effects(), [Effect::Notice(form)]);
}

#[test]
fn a_change_elsewhere_is_told_over_what_stood_there() {
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    shown.is_change = true;
    shown.written_at = Some(calendar(NOW).now());
    run.hear(form, shown.clone());
    assert_eq!(run.effects(), [], "a notice that comes says itself");
    let mut now = shown.says.clone();
    now.place = "Room 2".to_owned();
    shown.elsewhere = Some(my_mail_core::calendar::Elsewhere {
        fields: vec![my_mail_core::calendar::EventField::Place],
        now,
        at: calendar(NOW).now(),
    });
    run.hear(form, shown.clone());
    assert_eq!(run.effects(), [Effect::Notice(form)]);
    assert_eq!(
        run.desk.notice_text(form, &calendar(NOW)),
        "This meeting was also changed, at 10:00: it is in Room 2 now."
    );
    run.hear(form, shown);
    assert_eq!(run.effects(), [], "once");
    run.desk.notice(form, "take-over");
    run.desk.notice(form, "keep-mine");
    run.desk.notice(form, "whatever");
    assert_eq!(run.acts(), [FormAct::TakeTheirs, FormAct::KeepMine]);
}

#[test]
fn what_was_written_before_goes_on_or_goes() {
    let (mut run, form) = Run::open();
    let mut shown = run.shown();
    shown.written_at = Some(calendar(NOW).now());
    run.hear(form, shown.clone());
    assert_eq!(
        run.face(form).notice.text,
        "Your changes from 10:00 aren't sent yet."
    );
    run.desk.notice(form, "go-on");
    assert_eq!(run.effects(), []);
    assert_eq!(run.face(form).notice, Over::default());
    // Of a new event nothing would be left.
    run.desk.notice(form, "start-over");
    assert_eq!(run.acts(), [FormAct::Discard]);

    let (mut run, form) = Run::change();
    shown.is_change = true;
    shown.says.title = "What I wrote".to_owned();
    run.hear(form, shown);
    run.desk.notice(form, "start-over");
    assert_eq!(run.acts(), [FormAct::StartOver]);
    assert_eq!(run.desk.windows(), [form], "its window stays");
    let mut shown = run.shown();
    shown.is_change = true;
    run.hear(form, shown);
    assert_eq!(run.face(form).title, "Design review");
}

#[test]
fn a_gone_event_is_made_anew_after_a_yes() {
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    shown.is_change = true;
    shown.problems = vec![FormProblem::Gone];
    run.hear(form, shown.clone());
    // Nobody else is in it.
    run.desk.notice(form, "as-new");
    assert_eq!(run.acts(), [FormAct::AsNew]);

    shown.says.people = vec![guest("Jonas Weber", "jonas@example.com")];
    run.hear(form, shown);
    run.desk.notice(form, "as-new");
    assert_eq!(run.effects(), [Effect::Notice(form)]);
    assert_eq!(
        run.face(form).notice.text,
        "This makes a new event. Everybody in it gets a new invitation."
    );
    run.desk.notice(form, "go-back");
    assert_eq!(run.effects(), []);
    assert_eq!(run.face(form).notice.actions[0].0, "as-new");
    run.desk.notice(form, "as-new");
    run.effects();
    run.desk.notice(form, "go-on-new");
    run.desk.notice(form, "discard");
    assert_eq!(run.acts(), [FormAct::AsNew, FormAct::Discard]);
}

#[test]
fn a_form_ends_with_words_and_a_way_back() {
    let tell = |text: &str, offer, undoable| {
        Effect::Tell(Notice {
            text: text.to_owned(),
            offer: Some(offer),
            error: false,
            undoable,
        })
    };
    let (mut run, form) = Run::open();
    assert_eq!(
        run.end(form, FormEnd::Kept { draft: 5 }),
        [tell(
            "Not sent yet. Kept as a draft.",
            ("Open", Offer::EventForm(Opening::Resume(5))),
            false
        )]
    );
    assert_eq!(run.desk.windows(), [] as [FormId; 0]);
    assert_eq!(run.end(form, FormEnd::Unchanged), [], "it is gone already");

    let (mut run, form) = Run::open();
    assert_eq!(
        run.end(form, FormEnd::Discarded),
        [tell(
            "Discarded “Design review”",
            ("Undo", Offer::EventForm(Opening::BringBack)),
            true
        )]
    );
    for end in [FormEnd::Unchanged, FormEnd::Sent { step: 4 }] {
        let (mut run, form) = Run::open();
        assert_eq!(run.end(form, end), []);
        assert_eq!(run.desk.windows(), [] as [FormId; 0]);
    }
    let (mut run, form) = Run::open();
    let second = run.desk.open(Opening::Edit {
        key: Key::Draft(7),
        title: "Offsite".to_owned(),
    });
    run.effects();
    assert_eq!(
        run.end(second, FormEnd::IsOpen { form }),
        [Effect::Raise(form)]
    );
    let third = run.desk.open(Opening::Edit {
        key: Key::Draft(8),
        title: "Offsite".to_owned(),
    });
    run.effects();
    assert_eq!(
        run.end(third, FormEnd::Cannot(Cannot::Gone)),
        [Effect::Tell(Notice::error(
            "This meeting isn't in your calendar any more.".to_owned()
        ))]
    );
    assert_eq!(run.desk.windows(), [form]);
}

#[test]
fn what_can_t_be_opened_is_named() {
    let mut run = Run::new();
    let not_opened = |run: &mut Run, how, title: &str| {
        let form = run.desk.open(how);
        run.effects();
        let words = format!("Couldn't open {title}.");
        assert_eq!(
            run.end(form, FormEnd::Cannot(Cannot::NotRead)),
            [Effect::Tell(Notice::error(words))]
        );
    };
    let edit = Opening::Edit {
        key: Key::Draft(7),
        title: "Offsite".to_owned(),
    };
    not_opened(&mut run, edit, "“Offsite”");
    let new = Opening::New {
        calendar: None,
        time: timed(17, 11, 1),
        title: "Lunch".to_owned(),
        with_people: false,
    };
    not_opened(&mut run, new, "“Lunch”");

    // What was written before is known by its number: from the core, and from the form that was closed.
    let written = |id, title: &str| my_mail_core::calendar::WrittenEvent {
        id,
        account: AccountId::random(),
        calendar: None,
        key: None,
        is_change: false,
        title: title.to_owned(),
        time: timed(17, 11, 1),
        place: String::new(),
        is_online: false,
        repeats: false,
        has_people: false,
        is_private: false,
        at: my_mail_core::Timestamp::from_unix_millis(NOW),
    };
    let all = CalendarEvent::Written(vec![written(3, "Dinner"), written(4, "Trip")]);
    assert!(run.desk.apply(&Event::Calendar(all)));
    not_opened(&mut run, Opening::Resume(4), "“Trip”");
    let (mut run, form) = Run::open();
    run.end(form, FormEnd::Kept { draft: 5 });
    not_opened(&mut run, Opening::Resume(5), "“Design review”");

    let (mut run, form) = Run::open();
    run.end(form, FormEnd::Discarded);
    not_opened(&mut run, Opening::BringBack, "“Design review”");
}

#[test]
fn what_was_taken_back_opens_again() {
    let mut run = Run::new();
    assert!(run.desk.apply(&Event::Calendar(CalendarEvent::CameBack {
        step: 4,
        draft: 5
    })));
    assert_eq!(run.acts(), [FormAct::Resume { draft: 5 }]);
}

#[test]
fn the_words_go_to_the_core_only_when_somebody_typed() {
    let (mut run, form) = Run::open();
    run.words(form, ShownWords::Whole("<p>Agenda</p>".to_owned()));
    assert_eq!(run.effects(), [Effect::Load(form)]);
    let words = run.desk.words(form).expect("a form");
    assert_eq!((words.html.as_str(), words.held), ("<p>Agenda</p>", false));
    run.desk.content(form, "<p>Agenda</p><p></p>");
    assert_eq!(run.effects(), [], "read back it is not always the same");
    assert!(run.desk.edited(form) && run.desk.is_edited(form));
    run.desk.content(form, "<p>New</p>");
    assert_eq!(run.values(), [FormValue::Words("<p>New</p>".to_owned())]);
    assert!(!run.desk.is_edited(form));
    assert_eq!(run.desk.words(form).expect("a form").html, "<p>New</p>");

    // The rest of them is still being read.
    let mut shown = run.shown();
    shown.words = WordsStand::InPart;
    run.hear(form, shown);
    run.words(form, ShownWords::InPart("<p>Beg".to_owned()));
    run.effects();
    assert!(run.desk.words(form).expect("a form").held);
    assert!(!run.desk.edited(form));
    run.desk.content(form, "<p>Beg</p>");
    assert_eq!(run.effects(), []);
    run.words(form, ShownWords::NotRead);
    assert_eq!(run.desk.words(form).expect("a form").html, "");
    assert_eq!(run.desk.words(99), None);
}

#[test]
fn the_choices_go_to_the_core() {
    let (mut run, form) = Run::open();
    run.desk.set_private(form, true);
    run.desk.set_private(form, false);
    run.desk.choose_calendar(form, 1);
    run.desk.choose_calendar(form, 9);
    run.desk.set_online(form, true);
    run.desk.choose_shows_as(form, 0);
    run.desk.choose_shows_as(form, 9);
    run.desk.choose_reminder(form, 0);
    run.desk.choose_reminder(form, 1);
    around(|around| run.desk.choose_category(form, 2, around));
    assert_eq!(
        run.values(),
        [
            FormValue::Privacy(Privacy::Private),
            FormValue::Privacy(Privacy::Normal),
            FormValue::Calendar(id(2)),
            FormValue::Online(true),
            FormValue::ShowAs(ShowAs::Free),
            FormValue::Reminder(None),
            FormValue::Reminder(Some(0)),
            FormValue::Categories(vec![category("Travel")])
        ]
    );
    let mut shown = run.shown();
    shown.says.categories = vec![category("travel")];
    shown.says.privacy = Privacy::Confidential;
    shown.offers.private = false;
    run.hear(form, shown);
    let face = run.face(form);
    assert_eq!(face.category_colour, "green");
    assert!(
        face.is_private && face.can_be_private,
        "it can be opened up"
    );
}

/// An event that is saved goes to another calendar at once, which the core asks about in this window: nothing of it stands in the form.
#[test]
fn another_calendar_moves_an_event_that_is_saved() {
    let key = |occurrence| Key::Stored {
        event: EventId::from_raw(3).expect("an event"),
        occurrence,
    };
    let monday = OccurrenceKey::Day(day(21));
    for (occurrence, is_series) in [(None, false), (Some(monday), true)] {
        let (mut run, form) = Run::change();
        let mut shown = run.shown();
        shown.is_change = true;
        shown.key = Some(key(occurrence));
        run.hear(form, shown.clone());
        run.effects();
        assert_eq!(run.face(form).calendar_note, "");
        // Where it is already, and where nothing is.
        run.desk.choose_calendar(form, 0);
        run.desk.choose_calendar(form, 9);
        assert_eq!(run.effects(), []);
        run.desk.choose_calendar(form, 1);
        let effects = run.effects();
        let [Effect::Do(of, act, about)] = effects.as_slice() else {
            panic!("{effects:?}")
        };
        let wanted = Act::Move {
            key: key(occurrence),
            to: id(2),
        };
        assert_eq!((*of, act), (form, &wanted));
        assert_eq!(
            (about.title.as_str(), about.calendar),
            ("Design review", Some(id(1)))
        );
        let Doing::Move { to, series } = &about.doing else {
            panic!("{about:?}")
        };
        assert!(to.ends_with(" · Team"), "{to}");
        assert_eq!(*series, is_series);
        // Nothing is written meanwhile, and it is asked for once.
        let face = run.face(form);
        assert_eq!((face.held, face.kept_text.as_str()), (true, ""));
        run.desk.choose_calendar(form, 1);
        run.desk.set_title(form, "Offsite");
        assert_eq!(run.effects(), []);
        run.desk.stays(form, None);
        assert!(!run.face(form).held);
    }
}

/// What was changed here would be left behind.
#[test]
fn other_changes_are_saved_before_an_event_goes_to_another_calendar() {
    const NOTE: &str = "Save your other changes first.";
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    shown.is_change = true;
    shown.key = Some(Key::Draft(7));
    run.hear(form, shown.clone());
    run.effects();
    // The core has not heard of it yet.
    run.desk.set_title(form, "Offsite");
    run.effects();
    assert_eq!(run.face(form).calendar_note, NOTE);
    run.desk.choose_calendar(form, 1);
    assert_eq!(run.effects(), []);
    shown.says.title = "Offsite".to_owned();
    shown.is_changed = true;
    run.hear(form, shown.clone());
    assert_eq!(run.face(form).calendar_note, NOTE);
    // It says again what is saved.
    shown.says.title = "Design review".to_owned();
    shown.is_changed = false;
    run.hear(form, shown.clone());
    assert_eq!(run.face(form).calendar_note, "");
    run.desk.type_time(form, End::Start, "soon");
    assert_eq!(run.face(form).calendar_note, NOTE);
    run.desk.type_time(form, End::Start, "11:00");
    assert_eq!(run.face(form).calendar_note, "");
    // On its way it can go nowhere else, whatever is written meanwhile.
    shown.is_moving = true;
    run.hear(form, shown.clone());
    assert_eq!(run.face(form).calendar_note, "Still being moved.");
    shown.is_moving = false;
    // With nowhere to go there is nothing to say, and a new event can be in any.
    shown.is_changed = true;
    shown.calendars.truncate(1);
    run.hear(form, shown.clone());
    assert_eq!(run.face(form).calendar_note, "");
    shown.calendars = run.shown().calendars;
    shown.is_change = false;
    run.hear(form, shown);
    assert_eq!(run.face(form).calendar_note, "");
}

#[test]
fn of_somebody_else_s_meeting_only_one_s_own_part_changes() {
    let (mut run, form) = Run::change();
    let mut shown = run.shown();
    shown.is_change = true;
    shown.edits = Edits::OwnPart;
    run.hear(form, shown);
    let face = run.face(form);
    assert!(face.own_part && !face.held);
    run.desk.set_title(form, "Mine");
    run.desk.set_place(form, "Here");
    run.desk.type_time(form, End::Start, "14:00");
    run.desk.set_day(form, End::Start, day(20));
    run.desk.add(form, Row::People, "sam@example.org");
    run.desk.set_online(form, true);
    run.desk.choose_repeat(form, "day", &calendar(NOW));
    run.desk.choose_calendar(form, 1);
    assert!(!run.desk.edited(form));
    assert_eq!(run.effects(), []);
    run.desk.choose_reminder(form, 0);
    assert_eq!(run.values(), [FormValue::Reminder(None)]);
}

#[test]
fn it_repeats_by_the_menu_or_the_panel() {
    let (mut run, form) = Run::open();
    let now = calendar(NOW);
    run.desk.choose_repeat(form, "week", &now);
    run.desk.choose_repeat(form, "none", &now);
    run.desk.choose_repeat(form, "whatever", &now);
    let values = run.values();
    assert!(matches!(
        values.as_slice(),
        [FormValue::Repeats(Some(_)), FormValue::Repeats(None)]
    ));
    assert_eq!(run.desk.repeat_face(form, &now), None);
    run.desk.choose_repeat(form, "else", &now);
    assert_eq!(run.effects(), [], "the panel says how");
    let face = run.desk.repeat_face(form, &now).expect("a panel");
    assert_eq!(face.summary, "Every Wednesday");
    let view = run.desk.repeat_view(form).expect("a panel");
    view.set_ends("after");
    let rule = view.take().expect("a rule");
    assert_eq!(rule.ends, RepeatEnd::After(10));
    run.desk.repeat(form, Some(rule));
    assert_eq!(run.values(), [FormValue::Repeats(Some(rule))]);
}

/// The panel's week begins with the user's first day: the one that is set, at the start, and what counts once the calendar was shown.
#[test]
fn its_week_is_the_user_s() {
    let (mut run, form) = Run::open();
    let now = calendar(NOW);
    let first = |run: &mut Run| {
        run.desk.choose_repeat(form, "else", &now);
        let face = run.desk.repeat_face(form, &now).expect("a panel");
        face.days.0[0].name
    };
    assert_eq!(first(&mut run), "Monday", "the desktop's");
    run.desk.begin_week_with(Some(RepeatDay::Saturday));
    assert_eq!(first(&mut run), "Saturday");
    let mut told = preferences();
    told.week_starts = RepeatDay::Sunday;
    let told = CalendarEvent::Preferences(Box::new(told));
    assert!(run.desk.apply(&Event::Calendar(told)));
    assert_eq!(first(&mut run), "Sunday");
}

#[test]
fn a_form_without_a_change_is_only_closed() {
    let (mut run, form) = Run::open();
    run.desk.discard(form);
    assert_eq!(run.acts(), [FormAct::Close], "there is nothing to undo");
    run.desk.set_title(form, "Lunch");
    run.effects();
    run.desk.discard(form);
    assert_eq!(run.acts(), [FormAct::Discard]);
    run.desk.close(form);
    run.desk.close(99);
    assert_eq!(run.acts(), [FormAct::Close]);
}

#[test]
fn what_is_kept_is_said_only_of_what_is_sent() {
    let (mut run, form) = Run::open();
    let mut shown = run.shown();
    shown.sends = true;
    run.hear(form, shown.clone());
    let face = run.face(form);
    assert_eq!(face.act_text, "Send");
    assert_eq!(face.kept_text, "Kept on this computer until you send it");
    // The core has it on its way.
    shown.is_held = true;
    run.hear(form, shown.clone());
    let face = run.face(form);
    assert_eq!(
        (face.kept_text.as_str(), face.can_discard),
        ("Sending…", false)
    );
    run.desk.discard(form);
    assert_eq!(run.effects(), []);
    shown.is_held = false;
    shown.sends = false;
    shown.keeping = Keeping::Failed;
    run.hear(form, shown);
    assert_eq!(run.face(form).kept_text, "Couldn't save");
}

#[test]
fn one_meeting_of_a_series_has_its_day() {
    let of = |occurrence| {
        meeting_day(Some(&Key::Stored {
            event: EventId::from_raw(7).expect("an event"),
            occurrence,
        }))
    };
    assert_eq!(of(None), None, "the whole series");
    assert_eq!(of(Some(OccurrenceKey::Day(day(16)))), Some(day(16)));
    let time = LocalTime::new(day(23), 11, 0, 0).expect("a time");
    assert_eq!(of(Some(OccurrenceKey::Floating(time))), Some(day(23)));
    assert_eq!(of(Some(OccurrenceKey::Utc(time))), Some(day(23)));
    assert_eq!(meeting_day(None), None);
    assert_eq!(meeting_day(Some(&Key::Draft(1))), None);
}

#[test]
fn a_draft_is_thrown_away_without_a_window() {
    let mut run = Run::new();
    let form = run.desk.open(Opening::Drop(3, "Site visit".to_owned()));
    assert_eq!(run.acts(), [FormAct::Drop { draft: 3 }]);
    assert_eq!(run.desk.windows(), [] as [FormId; 0]);
    let effects = run.end(form, FormEnd::Discarded);
    let [Effect::Tell(notice)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(notice.text, "Discarded “Site visit”");
    assert!(notice.undoable);
    assert_eq!(
        notice.offer,
        Some(("Undo", Offer::EventForm(Opening::BringBack)))
    );
}
