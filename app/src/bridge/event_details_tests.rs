//! What the quick look and an event's own window say and offer. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::calendar::{
    Allowed, AttendeeKind, Changeable, ClaimedAddress, CutSince, Deed, DisplayName, Edits,
    EventCall, EventClock, EventDraft, EventFile, EventId, EventRecord, EventReminder, EventSeen,
    EventTime, EventWish, EventWork, FileAt, Invited, ItemCall, ItemChangeId, LocalTime, Look,
    NewItemKey, NotNow, Online, PlaceName, ReminderAt, Reminders, RemoteId, RepeatDay, RepeatEnd,
    RepeatOn, RepeatRule, Repeats, Saving, Shape, ShowAs, Telling, Times, ToldGuests, WhyNot,
};
use my_mail_core::{FileProblem, FileState, Mailbox, SafeFileName, Subject};

use super::super::calendar_rows::tests::{all_day, day, timed, wall};
use super::super::when::tests::{NOW, calendar};
use super::*;

const KEY: Key = Key::Draft(7);
const LINK: &str = "https://teams.microsoft.com/l/meetup-join/1";

/// A meeting every second Tuesday, of the user's own, without anybody in it.
pub(in crate::bridge) fn event() -> EventRecord {
    let at = |hour| {
        let time = LocalTime::new(day(1), hour, 0, 0).expect("a time");
        (time, EventClock::Utc)
    };
    let tuesday = RepeatOn::Weeks {
        days: [RepeatDay::Tuesday].into_iter().collect(),
        starts: RepeatDay::Monday,
    };
    EventRecord {
        id: "1".parse::<RemoteId>().expect("an id"),
        version: None,
        uid: "1".to_owned(),
        kind: EventKind::Series(Repeats::By(RepeatRule {
            every: 2,
            on: tuesday,
            ends: RepeatEnd::Never,
        })),
        title: Subject::new("Design review"),
        description: None,
        place: PlaceName::new("Room 4"),
        time: EventTime::Timed {
            start: at(11),
            end: at(12),
        },
        moments: None,
        zone_is_guessed: false,
        organizer: None,
        is_own: true,
        people: Vec::new(),
        unread_people: 0,
        answer: None,
        wants_answer: false,
        takes_proposals: false,
        show_as: ShowAs::Busy,
        privacy: Privacy::Normal,
        categories: Vec::new(),
        reminders: Reminders::Own(Vec::new()),
        online: Online::No,
        has_files: false,
        is_cancelled: false,
        is_tentative: false,
        changeable: Changeable::All,
    }
}

fn who(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

fn guest(name: &str, address: &str, answer: Answer, kind: AttendeeKind) -> Invited {
    Invited {
        who: who(name, address),
        kind,
        answer,
        note: String::new(),
        proposes: None,
    }
}

/// The user's own, today from 11 to 12.
fn own() -> Details {
    Details {
        key: KEY,
        account: AccountId::random(),
        calendar: CalendarId::from_raw(1).expect("a calendar"),
        calendar_name: "Calendar".to_owned(),
        look: Look {
            swatch: 0,
            shape: Shape::Square,
        },
        event: event(),
        series: None,
        words: None,
        time: timed(17, 11, 1),
        meaning: Meaning::Busy,
        phase: EventPhase::Ahead,
        joins: false,
        allowed: Allowed {
            edits: Edits::All,
            times: Times::Move,
            deletes: Deletes::Delete,
            answers: false,
            proposes: false,
            moves: Moves::Anywhere,
            copies: false,
            not_now: None,
        },
        overlaps: Vec::new(),
        is_free: None,
        is_first_only: false,
        missing: None,
        saving: Saving::Saved,
        told_unknown: false,
        after: Vec::new(),
        is_only_busy: false,
    }
}

/// Priya's, with the user, two others and a room.
fn invitation() -> Details {
    let mut details = own();
    details.event.kind = EventKind::Single;
    details.event.is_own = false;
    details.event.organizer = Some(who("Priya Raman", "priya@example.org"));
    details.event.people = vec![
        guest(
            "Priya Raman",
            "priya@example.org",
            Answer::Accepted,
            AttendeeKind::Required,
        ),
        guest(
            "Lena Fischer",
            "lena@example.org",
            Answer::Accepted,
            AttendeeKind::Required,
        ),
        guest(
            "Sam Lee",
            "sam@example.org",
            Answer::None,
            AttendeeKind::Optional,
        ),
        guest(
            "Room 4",
            "room4@example.org",
            Answer::Accepted,
            AttendeeKind::Resource,
        ),
    ];
    details.event.answer = Some(Answer::None);
    details.allowed.deletes = Deletes::Decline;
    details.allowed.answers = true;
    details.allowed.edits = Edits::OwnPart;
    details.allowed.moves = Moves::Nowhere;
    details.is_free = Some(true);
    details
}

fn looking_at(details: Details) -> EventLogic {
    let mut logic = EventLogic::default();
    logic.look(details.key.clone());
    logic.take_effects();
    logic.apply(&looked(Looked::At(Box::new(details))));
    assert_eq!(logic.take_effects(), [Effect::Replaced]);
    logic
}

const fn looked(looked: Looked) -> CalendarEvent {
    CalendarEvent::Looked {
        look: QUICK,
        looked,
    }
}

fn face(details: Details) -> Face {
    looking_at(details).face(&calendar(NOW), &wall(), &Whose::default())
}

fn texts(face: &Face) -> Vec<&str> {
    face.facts.iter().map(|fact| fact.text.as_str()).collect()
}

fn ids(buttons: &[Button]) -> Vec<&str> {
    buttons.iter().map(|button| button.id).collect()
}

#[test]
fn ones_own_event_says_when_and_where() {
    let mut details = own();
    details.event.reminders = Reminders::Own(vec![EventReminder {
        at: ReminderAt::BeforeStart(15),
        by_mail: false,
    }]);
    details.event.privacy = Privacy::Private;
    details.words = Some(" Bring the drawings. ".to_owned());
    let face = face(details);
    assert_eq!(
        (face.state, face.title.as_str(), face.struck),
        ("event", "Design review", false)
    );
    let texts = texts(&face);
    assert!(texts[0].contains("11:00"), "{texts:?}");
    assert_eq!(
        texts[1..],
        [
            "Every second Tuesday",
            "Room 4",
            "Private: others see only that you are busy",
            "Reminder 15 minutes before",
        ]
    );
    assert_eq!(face.preview, "Bring the drawings.");
    assert_eq!(
        (ids(&face.actions), ids(&face.foot)),
        (vec![], vec!["edit", "window", "delete", "more"])
    );
    assert!(face.spoken.starts_with("Design review. "));
}

#[test]
fn the_form_opens_where_something_can_be_changed() {
    let opens = |details: Details| {
        let mut logic = looking_at(details);
        logic.act("edit");
        logic.take_effects()
    };
    let form = [
        Effect::Finished,
        Effect::Form(Opening::Edit {
            key: KEY,
            title: "Design review".to_owned(),
        }),
    ];
    assert_eq!(opens(own()), form);
    // One's own part of somebody else's, under More.
    assert_eq!(opens(invitation()), form);
    let menu = |details| -> Vec<_> {
        let logic = looking_at(details);
        logic.menu().iter().map(|line| line.id).collect()
    };
    assert_eq!(menu(invitation()), ["edit"]);
    assert_eq!(menu(own()), ["move"]);
    // Joining comes first when it is time.
    let mut soon = own();
    soon.joins = true;
    soon.event.online = Online::Link {
        url: LINK.to_owned(),
        service: None,
    };
    assert_eq!(ids(&face(soon.clone()).foot), ["window", "delete", "more"]);
    assert_eq!(menu(soon), ["edit", "move"]);
    let mut fixed = own();
    fixed.allowed.edits = Edits::Nothing;
    assert_eq!(ids(&face(fixed.clone()).foot), ["window", "delete", "more"]);
    assert_eq!(opens(fixed), []);
}

#[test]
fn a_reminder_is_said_in_the_largest_whole_unit() {
    let said = [0, 15, 60, 120, 1_440, 2_880, 90].map(reminder);
    assert_eq!(
        said,
        [
            "Reminder when it starts",
            "Reminder 15 minutes before",
            "Reminder 1 hour before",
            "Reminder 2 hours before",
            "Reminder 1 day before",
            "Reminder 2 days before",
            "Reminder 90 minutes before",
        ]
    );
}

#[test]
fn an_invitation_can_be_answered() {
    let details = invitation();
    let face = face(details.clone());
    let texts = texts(&face);
    assert!(
        texts.contains(&"Priya Raman and 2 people · 1 accepted"),
        "{texts:?}"
    );
    assert!(texts.contains(&"You are free then"));
    assert_eq!(ids(&face.actions), ["accept", "maybe", "decline"]);
    assert_eq!(ids(&face.foot), ["reply", "window", "delete", "more"]);
    for (id, answer) in [
        ("accept", Answer::Accepted),
        ("maybe", Answer::Tentative),
        ("decline", Answer::Declined),
        ("delete", Answer::Declined),
    ] {
        let mut logic = looking_at(details.clone());
        logic.act(id);
        let act = Act::Answer {
            key: KEY,
            reply: Reply::new(answer),
        };
        let doing = Doing::Answer(answer, "Priya Raman".to_owned());
        assert_eq!(
            logic.take_effects(),
            [Effect::Finished, Effect::Perform(KEY, act, doing)]
        );
    }
}

/// The same, whose organiser takes another time.
fn open_to_another_time() -> Details {
    let mut details = invitation();
    details.allowed.proposes = true;
    details
}

/// The panel for it, asked for in this window.
fn panel(window: Option<u64>) -> Effect {
    let OccurrenceTime::Timed(start, end) = timed(17, 11, 1) else {
        panic!("a time");
    };
    Effect::Propose(Box::new(OfCalendar {
        key: KEY,
        start,
        end,
        wanted: None,
        change: About {
            title: "Design review".to_owned(),
            calendar: CalendarId::from_raw(1),
            doing: Doing::Propose("Priya Raman".to_owned()),
            day: None,
            dropped: None,
            row: -1,
        },
        window,
    }))
}

#[test]
fn another_time_can_be_proposed_in_the_quick_look() {
    let details = open_to_another_time();
    let shown = face(details.clone());
    assert_eq!(
        ids(&shown.actions),
        ["accept", "maybe", "decline", "propose"]
    );
    let propose = shown.actions.last().expect("a button");
    assert_eq!((propose.text, propose.kind), ("Propose a time", "link"));
    assert_eq!(ids(&shown.foot), ["reply", "window", "delete", "more"]);
    let mut logic = looking_at(details.clone());
    logic.act("propose");
    // It closes first: the panel stands at the event itself.
    assert_eq!(logic.take_effects(), [Effect::Finished, panel(None)]);

    // Once it is answered, under More with the other answers.
    let mut answered = details;
    answered.event.answer = Some(Answer::Accepted);
    assert_eq!(ids(&face(answered.clone()).actions), Vec::<&str>::new());
    let mut logic = looking_at(answered);
    let menu: Vec<_> = logic.menu().iter().map(|line| line.id).collect();
    assert_eq!(menu, ["accept", "maybe", "decline", "propose", "edit"]);
    logic.act("propose");
    assert_eq!(logic.take_effects(), [Effect::Finished, panel(None)]);
}

#[test]
fn another_time_is_not_offered_where_it_cannot_be() {
    let mut days = open_to_another_time();
    days.time = all_day(17, 18);
    for details in [invitation(), days] {
        let shown = face(details.clone());
        assert_eq!(ids(&shown.actions), ["accept", "maybe", "decline"]);
        assert!(!ids(&whole(details.clone()).foot).contains(&"propose"));
        let mut logic = looking_at(details);
        logic.act("propose");
        assert_eq!(logic.take_effects(), []);
    }
}

#[test]
fn the_whole_event_has_it_in_its_bar() {
    let mut details = open_to_another_time();
    for answer in [Answer::None, Answer::Accepted] {
        details.event.answer = Some(answer);
        let shown = whole(details.clone());
        assert!(!ids(&shown.actions).contains(&"propose"));
        let button = shown.foot.iter().find(|one| one.id == "propose");
        let button = button.expect("a button");
        assert_eq!(
            (button.text, button.icon, button.kind),
            ("Propose a new time", "calendar", "words")
        );
        let mut logic = window_of(details.clone());
        assert!(logic.menu().iter().all(|line| line.id != "propose"));
        logic.act("propose");
        // The window stays.
        assert_eq!(logic.take_effects(), [panel(Some(WINDOW))]);
    }
    // On the page beside the results of a search too, and there the calendar does it.
    let mut logic = EventLogic::default();
    logic.look_in_full(KEY);
    logic.apply(&looked(Looked::At(Box::new(details))));
    logic.take_effects();
    let shown = logic.face(&calendar(NOW), &wall(), &Whose::default());
    assert!(ids(&shown.foot).contains(&"propose"));
    logic.act("propose");
    assert_eq!(logic.take_effects(), [panel(None)]);
}

#[test]
fn declined_with_another_time_its_window_goes_with_it() {
    let gone = |logic: &mut EventLogic| {
        logic.apply(&seen(Looked::Gone));
        logic.take_effects()
    };
    let mut logic = window_of(open_to_another_time());
    logic.declined();
    let effects = gone(&mut logic);
    assert!(effects.contains(&Effect::Finished), "{effects:?}");
    // Not when nothing came of it.
    let mut logic = window_of(open_to_another_time());
    logic.declined();
    logic.stays();
    let effects = gone(&mut logic);
    assert!(!effects.contains(&Effect::Finished), "{effects:?}");
    // The quick look has no window that could go.
    let mut logic = looking_at(open_to_another_time());
    logic.declined();
    assert!(!logic.leaves);
}

#[test]
fn ones_own_answer_and_a_reminder_at_the_start_are_said() {
    for (answer, words) in [
        (
            Answer::Tentative,
            "Priya Raman and 2 people · you said maybe",
        ),
        (Answer::Declined, "Priya Raman and 2 people · you declined"),
        (Answer::None, "Priya Raman and 2 people · 1 accepted"),
    ] {
        let mut details = invitation();
        details.event.answer = Some(answer);
        let face = face(details);
        assert!(texts(&face).contains(&words), "{:?}", texts(&face));
    }
    let mut details = own();
    details.event.reminders = Reminders::Own(vec![EventReminder {
        at: ReminderAt::BeforeStart(0),
        by_mail: false,
    }]);
    let face = face(details);
    assert!(texts(&face).contains(&"Reminder when it starts"));
}

#[test]
fn an_answer_can_be_another_one_later() {
    let mut details = invitation();
    details.event.answer = Some(Answer::Accepted);
    let logic = looking_at(details);
    let face = logic.face(&calendar(NOW), &wall(), &Whose::default());
    assert!(texts(&face).contains(&"Priya Raman and 2 people · you accepted"));
    assert!(!texts(&face).contains(&"You are free then"));
    assert_eq!(
        (ids(&face.actions), ids(&face.foot)),
        (vec![], vec!["mail-everyone", "window", "delete", "more"])
    );
    let menu: Vec<_> = logic.menu().iter().map(|line| line.id).collect();
    assert_eq!(menu, ["accept", "maybe", "decline", "edit"]);
}

/// In a calendar that can only be read, such as the holidays.
#[test]
fn what_can_only_be_read_is_copied() {
    let mut details = own();
    details.allowed = Allowed {
        edits: Edits::Nothing,
        times: Times::Nothing,
        deletes: Deletes::Nothing,
        moves: Moves::Nowhere,
        copies: true,
        not_now: Some(NotNow::ReadOnly),
        ..details.allowed
    };
    let title = details.event.title.as_str().to_owned();
    let shown = face(details.clone());
    assert_eq!(ids(&shown.foot), ["copy", "window"]);
    assert_eq!(shown.foot[0].text, "Copy to my calendar");
    let mut logic = looking_at(details.clone());
    logic.act("copy");
    let copy = Effect::CopyEvent(KEY, title);
    assert_eq!(logic.take_effects(), [Effect::Finished, copy.clone()]);
    // Its own window stays: nothing about it has changed.
    let mut logic = window_of(details.clone());
    logic.act("copy");
    assert_eq!(logic.take_effects(), [copy]);
    // Without a calendar to copy it to, or where nobody can see what it is, there is no button and nothing happens.
    details.allowed.copies = false;
    assert_eq!(ids(&face(details.clone()).foot), ["window"]);
    let mut logic = looking_at(details);
    logic.act("copy");
    assert_eq!(logic.take_effects(), []);
}

#[test]
fn mail_goes_to_the_people_and_not_to_rooms() {
    let addresses = |id: &str| {
        let mut logic = looking_at(invitation());
        logic.act(id);
        match logic.take_effects().as_slice() {
            [Effect::Finished, Effect::Write { to, subject, .. }] => {
                assert_eq!(subject.as_str(), "Design review");
                to.iter()
                    .map(|one| one.address().as_str().to_owned())
                    .collect::<Vec<_>>()
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(addresses("reply"), ["priya@example.org"]);
    assert_eq!(
        addresses("mail-everyone"),
        ["priya@example.org", "lena@example.org", "sam@example.org"]
    );
}

#[test]
fn ones_own_meeting_names_who_was_invited() {
    let mut details = invitation();
    details.event.is_own = true;
    details.event.answer = None;
    details.event.unread_people = 1;
    details.allowed.answers = false;
    details.allowed.edits = Edits::All;
    details.allowed.deletes = Deletes::Cancel { with_message: true };
    let face = face(details);
    assert!(
        texts(&face).contains(&"You invited 3 people · 1 accepted"),
        "{:?}",
        texts(&face)
    );
    assert_eq!(
        ids(&face.foot),
        ["edit", "mail-everyone", "window", "delete"]
    );
}

#[test]
fn only_a_link_that_is_known_can_be_joined() {
    let online = |url: &str, joins| {
        let mut details = own();
        details.joins = joins;
        details.event.online = Online::Link {
            url: url.to_owned(),
            service: None,
        };
        details
    };
    assert_eq!(
        ids(&face(online(LINK, true)).actions),
        ["join", "copy-link"]
    );
    assert_eq!(ids(&face(online(LINK, false)).actions), Vec::<&str>::new());
    for url in [
        "http://teams.microsoft.com/l/1",
        "https://example.org/teams.microsoft.com",
        "tel:+123",
    ] {
        let details = online(url, true);
        assert_eq!(
            ids(&face(details.clone()).actions),
            Vec::<&str>::new(),
            "{url}"
        );
        let mut logic = looking_at(details);
        logic.act("join");
        logic.act("copy-link");
        assert_eq!(logic.take_effects(), []);
    }
    let mut logic = looking_at(online(LINK, true));
    logic.act("join");
    logic.act("copy-link");
    assert_eq!(
        logic.take_effects(),
        [Effect::Open(LINK.to_owned()), Effect::Copy(LINK.to_owned())]
    );
    assert!(texts(&face(online(LINK, true))).contains(&"Room 4 and online"));
}

#[test]
fn a_cancelled_meeting_can_only_go() {
    let mut details = invitation();
    details.meaning = Meaning::Cancelled;
    details.allowed.deletes = Deletes::Remove;
    details.allowed.answers = false;
    let face = face(details.clone());
    assert!(face.struck);
    assert_eq!(
        texts(&face).last(),
        Some(&"Priya Raman cancelled this meeting.")
    );
    assert_eq!(
        (ids(&face.actions), ids(&face.foot)),
        (vec!["remove"], vec![])
    );
    let mut logic = looking_at(details);
    logic.act("remove");
    let act = Act::Delete {
        key: KEY,
        note: String::new(),
    };
    assert_eq!(
        logic.take_effects(),
        [Effect::Finished, Effect::Perform(KEY, act, Doing::Delete)]
    );
}

#[test]
fn a_series_that_repeats_very_often_says_how_far_it_is_shown() {
    use my_mail_core::calendar::{MissingMeetings, OccurrenceKey};
    let key = |date| OccurrenceKey::Day(day(date));
    for (missing, words) in [
        (
            MissingMeetings::After(timed(29, 9, 1)),
            "This repeats very often. my-mail shows it only up to Tue 29 December.",
        ),
        (
            MissingMeetings::Among(key(1), key(9)),
            "This repeats very often. my-mail doesn't show all of it.",
        ),
    ] {
        let details = Details {
            missing: Some(missing),
            ..own()
        };
        let facts = face(details).facts;
        let repeats = facts.iter().position(|fact| fact.icon == "retry");
        let said = &facts[repeats.expect("how it repeats") + 1];
        assert_eq!(
            (said.icon, said.text.as_str(), said.tone),
            ("info", words, "")
        );
    }
    assert!(face(own()).facts.iter().all(|fact| fact.icon != "info"));
}

#[test]
fn what_overlaps_and_what_cant_be_worked_out_is_a_warning() {
    let mut details = own();
    details.overlaps = vec![my_mail_core::calendar::Overlap {
        title: "Lunch".to_owned(),
        time: timed(17, 11, 2),
    }];
    details.is_first_only = true;
    let face = face(details);
    let warnings: Vec<_> = face
        .facts
        .iter()
        .filter(|fact| fact.tone == "warning")
        .collect();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings[0]
            .text
            .starts_with("This repeats in a way my-mail can't work out.")
    );
    assert!(
        warnings[1].text == "Overlaps with Lunch",
        "{}",
        warnings[1].text
    );
}

#[test]
fn how_far_it_is_is_said_within_the_hour() {
    let now = |minutes: i64| Timestamp::from_unix_millis(NOW + minutes * 60_000);
    let left = |minutes, phase| countdown(timed(17, 11, 1), phase, now(minutes));
    assert_eq!(left(0, EventPhase::Ahead), None);
    assert_eq!(left(1, EventPhase::Ahead), Some(Countdown::StartsIn(59)));
    assert_eq!(left(59, EventPhase::Ahead), Some(Countdown::StartsIn(1)));
    assert_eq!(left(75, EventPhase::Now), Some(Countdown::EndsIn(45)));
    assert_eq!(left(200, EventPhase::Past), None);
    assert_eq!(countdown(all_day(17, 18), EventPhase::Now, now(0)), None);
}

#[test]
fn categories_have_the_colours_of_their_account() {
    let mut details = own();
    let red = CategoryName::new("Travel").expect("a name");
    details.event.categories = vec![red.clone(), CategoryName::new("Other").expect("a name")];
    let logic = looking_at(details);
    let whose = Whose {
        colours: HashMap::from([(red, "red")]),
        ..Whose::default()
    };
    let face = logic.face(&calendar(NOW), &wall(), &whose);
    assert_eq!(
        face.categories,
        [("Travel".to_owned(), "red"), ("Other".to_owned(), "")]
    );
}

#[test]
fn a_late_answer_shows_nothing_of_another_event() {
    let mut logic = looking_at(own());
    logic.look(Key::Draft(8));
    assert!(matches!(
        logic.take_effects().as_slice(),
        [Effect::Send(CalendarCommand::LookAt {
            key: Some(Key::Draft(8)),
            ..
        })]
    ));
    let state = |logic: &EventLogic| logic.face(&calendar(NOW), &wall(), &Whose::default()).state;
    assert_eq!(state(&logic), "none");
    logic.act("delete");
    assert!(!logic.apply(&looked(Looked::At(Box::new(own())))));
    assert_eq!((state(&logic), logic.take_effects()), ("none", Vec::new()));
    logic.apply(&looked(Looked::NotReadYet));
    assert_eq!(state(&logic), "none");
    logic.apply(&looked(Looked::Gone));
    assert_eq!(state(&logic), "gone");
    assert!(logic.take_effects().contains(&Effect::Finished));
    logic.close();
    assert_eq!(state(&logic), "none");
    assert!(!logic.apply(&looked(Looked::Gone)) || logic.take_effects().len() == 1);
    logic.close();
}

#[test]
#[allow(clippy::too_many_lines)] // One list of notices.
fn a_change_that_stopped_has_a_notice_and_its_ways_out() {
    let of = |deed, stands| WaitingChange {
        id: ItemChangeId::from_raw(9).expect("a change"),
        step: 40,
        account: AccountId::random(),
        key: Some(KEY),
        title: "Design review".to_owned(),
        deed,
        stands,
        guests: 0,
        needed_by: Vec::new(),
        told: ToldGuests::default(),
        told_before: ToldGuests::default(),
        moved: None,
    };
    let change = |stands| of(Deed::Change, stands);
    let shows = |deed, stands| {
        let mut logic = looking_at(own());
        logic.apply(&CalendarEvent::Changes(vec![of(deed, stands)]));
        logic
            .face(&calendar(NOW), &wall(), &Whose::default())
            .notice
    };
    let said = |stands| {
        let notice = shows(Deed::Change, stands);
        (notice.text.clone(), ids(&notice.actions).join(" "))
    };
    for (stands, why, buttons) in [
        (
            Stands::Asks(Asks::ChangedElsewhere),
            " Somebody else changed it meanwhile.",
            "let-go keep",
        ),
        (
            Stands::Asks(Asks::WouldTell),
            " The server may tell the others.",
            "keep let-go",
        ),
        (
            Stands::Asks(Asks::LosesSomething),
            " Something of it would be lost.",
            "keep let-go",
        ),
        (
            Stands::Asks(Asks::WasItDone),
            " Nobody can say whether it was saved.",
            "again let-go",
        ),
        (
            Stands::Failed(WhyNot::Refused),
            " The server refused it.",
            "again let-go",
        ),
        (
            Stands::Failed(WhyNot::NoAnswer),
            " The server didn't answer.",
            "again let-go",
        ),
        (
            Stands::Failed(WhyNot::ProposalPassed),
            " The time you proposed is over by now.",
            "let-go",
        ),
        (
            Stands::Asks(Asks::MailedInstead),
            " Your answer goes out by mail.",
            "let-go",
        ),
        (
            Stands::Asks(Asks::Unknown),
            " A newer my-mail stopped it and knows why.",
            "let-go",
        ),
    ] {
        let words = format!("Couldn't save “Design review”.{why}");
        assert_eq!(said(stands), (words, buttons.to_owned()));
    }
    // What the button does is said for what was wished: a cancellation is not saved, and an answer is sent.
    let would_tell = Stands::Asks(Asks::WouldTell);
    for (deed, words, button) in [
        (
            Deed::Delete,
            "Couldn't cancel “Design review”. It is still in the calendar. The server may tell the others.",
            "Cancel and tell them",
        ),
        (
            Deed::DeleteLater,
            "Couldn't cancel “Design review”. It is still in the calendar. The server may tell the others.",
            "Cancel and tell them",
        ),
        (
            Deed::Answer,
            "Couldn't save “Design review”. The server may tell the others.",
            "Send my answer",
        ),
        (
            Deed::Move,
            "Couldn't move “Design review”. The server may tell the others.",
            "Move and tell them",
        ),
    ] {
        let notice = shows(deed, would_tell);
        assert_eq!(
            (notice.text.as_str(), notice.actions[0].text),
            (words, button)
        );
    }
    let unsure = shows(Deed::Delete, Stands::Asks(Asks::WasItDone));
    assert_eq!(
        unsure.text,
        "Nobody can say whether “Design review” was cancelled."
    );
    let unseen = shows(Deed::DeleteLater, Stands::Failed(WhyNot::NotSeen));
    assert_eq!(
        unseen.text,
        "Nobody can say whether “Design review” was cancelled. my-mail couldn't check it, so it may be there all the same."
    );
    let on_its_way = Stands::OnItsWay {
        undo_until: None,
        retry_at: None,
    };
    assert_eq!(said(on_its_way), (String::new(), String::new()));

    let mut logic = looking_at(own());
    let stopped = change(Stands::Failed(WhyNot::Refused));
    logic.apply(&CalendarEvent::Changes(vec![stopped.clone()]));
    for (id, how) in [("again", Resolve::GoOn), ("let-go", Resolve::LetGo)] {
        logic.act(id);
        assert_eq!(
            logic.take_effects(),
            [
                Effect::Resolve(Box::new(stopped.clone()), how),
                Effect::Finished
            ]
        );
    }
}

/// The event on its way to another calendar, as the core tells of it.
fn moving(stands: Stands) -> WaitingChange {
    WaitingChange {
        id: ItemChangeId::from_raw(9).expect("a change"),
        step: 40,
        account: AccountId::random(),
        key: Some(KEY),
        title: "Design review".to_owned(),
        deed: Deed::Move,
        stands,
        guests: 2,
        needed_by: Vec::new(),
        told: ToldGuests {
            invited: true,
            called_off: true,
        },
        told_before: ToldGuests::default(),
        moved: Some(Moving {
            events: Vec::new(),
            is_series: false,
            from: None,
            to: None,
            come_back: Vec::new(),
            has_begun: true,
            is_late: false,
            is_said: false,
            begins_anew: true,
        }),
    }
}

const GOES: Stands = Stands::OnItsWay {
    undo_until: None,
    retry_at: None,
};

#[test]
fn an_event_on_its_way_to_another_calendar_says_so() {
    let mut logic = looking_at(own());
    let mut change = moving(GOES);
    logic.apply(&CalendarEvent::Changes(vec![change.clone()]));
    let notice = |logic: &EventLogic| {
        logic
            .face(&calendar(NOW), &wall(), &Whose::default())
            .notice
    };
    let said = notice(&logic);
    assert!(said.text.starts_with("Still being moved. Other devices"));
    assert_eq!((said.title, said.actions), ("", Vec::new()));
    // Nothing is known of by "Got it" yet.
    logic.act("got-it");
    assert_eq!(logic.take_effects(), []);
    if let Some(moved) = &mut change.moved {
        moved.is_late = true;
    }
    logic.apply(&CalendarEvent::Changes(vec![change.clone()]));
    let said = notice(&logic);
    assert_eq!(said.title, "Not moved completely");
    assert_eq!(ids(&said.actions), ["got-it"]);
    logic.act("got-it");
    let seen = CalendarCommand::SeenLate { id: change.id };
    assert_eq!(logic.take_effects(), [Effect::Send(seen)]);
}

/// What is shown of any meeting of the series says it, also of one that differs from it.
#[test]
fn a_move_is_said_at_every_meeting_of_the_series() {
    let event = |raw| EventId::from_raw(raw).expect("an event");
    let mut change = moving(GOES);
    if let Some(moved) = &mut change.moved {
        moved.events = vec![event(3), event(5)];
    }
    let monday = my_mail_core::calendar::OccurrenceKey::Day(day(21));
    for (number, is_said) in [(3, true), (5, true), (4, false)] {
        let key = Key::Stored {
            event: event(number),
            occurrence: Some(monday),
        };
        let mut logic = looking_at(Details { key, ..own() });
        logic.apply(&CalendarEvent::Changes(vec![change.clone()]));
        let face = logic.face(&calendar(NOW), &wall(), &Whose::default());
        assert_eq!(!face.notice.text.is_empty(), is_said, "{number}");
        assert_eq!(logic.moved().is_some(), is_said, "{number}");
    }
}

#[test]
fn a_move_that_stopped_stays_over_the_event_until_the_user_knows() {
    for (stands, alone, with_guests) in [
        (
            Stands::Failed(WhyNot::Refused),
            vec!["again", "got-it"],
            vec!["again", "mail-everyone", "got-it"],
        ),
        (
            Stands::Asks(Asks::ChangedElsewhere),
            vec!["again", "got-it"],
            vec!["again", "mail-everyone", "got-it"],
        ),
        (
            Stands::Asks(Asks::WouldComeBack),
            vec!["got-it"],
            vec!["mail-everyone", "got-it"],
        ),
    ] {
        for (details, expected) in [(own(), alone), (invitation(), with_guests)] {
            let mut logic = looking_at(details);
            let change = moving(stands);
            logic.apply(&CalendarEvent::Changes(vec![change.clone()]));
            let face = logic.face(&calendar(NOW), &wall(), &Whose::default());
            assert_eq!(face.notice.title, "This event wasn't moved");
            assert_eq!(ids(&face.notice.actions), expected);
            logic.act("got-it");
            let over = Effect::Resolve(Box::new(change), Resolve::LetGo);
            assert_eq!(logic.take_effects(), [over, Effect::Finished]);
        }
    }
    // What has a question of its own keeps its words.
    let mut logic = looking_at(own());
    let asks = moving(Stands::Asks(Asks::LosesSomething));
    logic.apply(&CalendarEvent::Changes(vec![asks]));
    let face = logic.face(&calendar(NOW), &wall(), &Whose::default());
    assert_eq!(ids(&face.notice.actions), ["keep", "let-go"]);
}

#[test]
fn it_can_be_moved_where_that_is_allowed() {
    let mut logic = looking_at(own());
    logic.move_to_calendar();
    let calendar = CalendarId::from_raw(1).expect("a calendar");
    assert_eq!(
        logic.take_effects(),
        [Effect::ChooseCalendar(KEY, calendar, false)]
    );
    let mut logic = looking_at(invitation());
    logic.move_to_calendar();
    assert_eq!(logic.take_effects(), []);
    // One's own part of it can be changed.
    let menu: Vec<_> = logic.menu().iter().map(|line| line.id).collect();
    assert_eq!(menu, ["edit"]);
}

/// An event of which the last change may not have reached the others.
fn doubted(mut details: Details, work: EventWork, can_mail: bool) -> Details {
    details.event.title = Subject::new("Offsite");
    details.told_unknown = true;
    details.after = vec![After {
        id: 3,
        account: details.account,
        event: None,
        call: ItemCall::Event(EventCall {
            calendar: "1".parse().expect("an id"),
            work,
            telling: Telling::People,
            at: Timestamp::from_unix_millis(NOW),
        }),
        told: my_mail_core::calendar::Told::Unknown,
        told_there: my_mail_core::calendar::Told::Nobody,
        is_as_wished: true,
        since: CutSince::Nothing,
        cut: None,
        at: Timestamp::from_unix_millis(NOW),
        can_mail,
        title: "Offsite".to_owned(),
        key: Some((KEY, day(17))),
        guests: 2,
        not_reached: 0,
        no_address: 0,
        held: None,
    }];
    details
}

fn seen_event() -> EventSeen {
    EventSeen {
        id: "1".parse().expect("an id"),
        occurrence: None,
    }
}

// ----- In a window of its own -----

/// So many windows were opened before: the number is not the quick look's.
const WINDOW: u64 = 4;

fn window_of(details: Details) -> EventLogic {
    let mut logic = EventLogic::in_window(WINDOW, details.key.clone(), Vec::new());
    assert_eq!(
        logic.take_effects(),
        [
            Effect::Send(CalendarCommand::LookAt {
                look: WINDOW,
                key: Some(KEY),
            }),
            files(FileAct::List),
        ]
    );
    assert!(logic.apply(&seen(Looked::At(Box::new(details)))));
    assert_eq!(logic.take_effects(), [Effect::Replaced]);
    logic
}

const fn files(act: FileAct) -> Effect {
    Effect::Send(CalendarCommand::Files { look: WINDOW, act })
}

const fn seen(looked: Looked) -> CalendarEvent {
    CalendarEvent::Looked {
        look: WINDOW,
        looked,
    }
}

fn work() -> Whose {
    Whose {
        name: "Work".to_owned(),
        address: "Alex@Example.com".to_owned(),
        colours: HashMap::new(),
        route: super::super::calendar_change_text::Route::default(),
    }
}

fn whole(details: Details) -> Face {
    window_of(details).face(&calendar(NOW), &wall(), &work())
}

/// What is asked for in a window: the act, and what the question about it needs.
fn asked(logic: &mut EventLogic) -> (Act, About) {
    match logic.take_effects().as_slice() {
        [Effect::Ask(act, about, time)] => {
            assert_eq!(*time, timed(17, 11, 1));
            assert_eq!(
                (about.title.as_str(), about.calendar, about.row),
                ("Design review", CalendarId::from_raw(1), -1)
            );
            (act.clone(), (**about).clone())
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_quick_look_opens_the_window_and_goes() {
    let mut logic = looking_at(own());
    let face = logic.face(&calendar(NOW), &wall(), &work());
    let button = face.foot.iter().find(|one| one.id == "window");
    let button = button.expect("the button");
    assert_eq!(
        (button.text, button.keys, button.kind),
        (
            "Open in its own window",
            place_key(KeyPlace::Calendar, "open-window"),
            "icon"
        )
    );
    // What only a window shows isn't in it.
    assert_eq!(
        (face.description, face.people_text, face.people, face.remind),
        (String::new(), String::new(), Vec::new(), "")
    );
    assert_eq!(face.settings, []);
    logic.act("window");
    assert_eq!(
        logic.take_effects(),
        [Effect::Finished, Effect::Window(KEY)]
    );
    let mut logic = window_of(own());
    logic.act("window");
    assert_eq!(logic.take_effects(), []);
}

#[test]
fn two_looks_know_nothing_of_each_other() {
    let mut quick = looking_at(own());
    let mut window = window_of(own());
    assert!(!quick.apply(&seen(Looked::Gone)));
    assert!(!window.apply(&looked(Looked::Gone)));
    let state = |logic: &EventLogic| logic.face(&calendar(NOW), &wall(), &work()).state;
    assert_eq!((state(&quick), state(&window)), ("event", "event"));
    window.close();
    assert_eq!(
        window.take_effects(),
        [Effect::Send(CalendarCommand::LookAt {
            look: WINDOW,
            key: None,
        })]
    );
    assert_eq!(quick.take_effects(), []);
}

#[test]
fn a_window_shows_all_of_ones_own_meeting() {
    let mut details = invitation();
    let event = &mut details.event;
    event.is_own = true;
    event.answer = None;
    event.organizer = Some(who("Alex Morgan", "alex@example.com"));
    event.people[1].note = " On holiday that week. ".to_owned();
    event
        .people
        .push(guest("", "", Answer::Tentative, AttendeeKind::Required));
    event.reminders = Reminders::Own(vec![EventReminder {
        at: ReminderAt::BeforeStart(15),
        by_mail: false,
    }]);
    details.allowed.answers = false;
    details.allowed.edits = Edits::All;
    details.allowed.deletes = Deletes::Cancel { with_message: true };
    let words = format!(" {}\n\nEnd ", "Bring the drawings. ".repeat(40));
    details.words = Some(words.clone());
    let face = whole(details);
    assert_eq!(face.description, words.trim());
    assert_eq!(face.people_text, "You invited 4 people · 2 accepted");
    let rows: Vec<_> = face
        .people
        .iter()
        .map(|one| (one.name.as_str(), one.answer, one.spoken.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("You", "organiser", "You, Organiser"),
            ("Priya Raman", "accepted", "Priya Raman, Accepted"),
            (
                "Lena Fischer",
                "accepted",
                "Lena Fischer, Accepted. On holiday that week."
            ),
            ("Sam Lee", "none", "Sam Lee, No answer yet, optional"),
            ("(Unknown)", "tentative", "(Unknown), Maybe"),
        ]
    );
    assert_eq!(face.people[2].words, "“On holiday that week.”");
    assert!(face.people[3].optional && !face.people[1].optional);
    assert_eq!(
        (
            face.people[0].address.as_str(),
            face.people[1].address.as_str()
        ),
        ("", "priya@example.org")
    );
    assert_eq!(face.remind, "Remind those who haven't answered");
    // The people and the reminder have rows of their own.
    assert!(
        face.facts
            .iter()
            .all(|one| one.icon != "people" && one.icon != "bell")
    );
    let settings: Vec<_> = face
        .settings
        .iter()
        .map(|one| (one.label, one.value.as_str()))
        .collect();
    assert_eq!(
        settings,
        [
            ("Calendar", "Work · Calendar"),
            ("Shows as", "Busy"),
            ("Reminder", "15 minutes before"),
        ]
    );
    assert_eq!(face.settings[0].shape, "square");
    assert_ne!(face.settings[0].colour, "");
    assert_eq!(ids(&face.foot), ["edit", "mail-everyone", "cancel-meeting"]);
    assert_eq!(face.foot[2].text, "Cancel the meeting");
}

#[test]
fn a_window_shows_who_invited_and_ones_own_answer() {
    let mut details = invitation();
    details.event.people.push(guest(
        "Alex Morgan",
        "alex@example.com",
        Answer::None,
        AttendeeKind::Required,
    ));
    details.event.answer = Some(Answer::Accepted);
    let face = whole(details.clone());
    assert_eq!(face.people_text, "Priya Raman invited 3 people");
    let rows: Vec<_> = face
        .people
        .iter()
        .map(|one| (one.name.as_str(), one.answer_text))
        .collect();
    assert_eq!(
        rows,
        [
            ("Priya Raman", "Organiser"),
            ("Lena Fischer", "Accepted"),
            ("Sam Lee", "No answer yet"),
            ("You", "Accepted"),
        ]
    );
    assert_eq!(face.remind, "", "it is not the user's to ask");
    details.event.organizer = None;
    assert_eq!(whole(details.clone()).people_text, "4 people are invited");
    details.event.people.truncate(1);
    assert_eq!(whole(details).people_text, "1 person is invited");
    let alone = whole(own());
    assert_eq!((alone.people_text.as_str(), alone.people), ("", Vec::new()));
}

#[test]
fn people_without_a_row_are_counted() {
    let mut details = invitation();
    details.event.unread_people = 2;
    let rows = whole(details.clone()).people;
    let last = rows.last().expect("a row");
    assert_eq!((last.name.as_str(), last.answer), ("2 more", ""));
    details.event.people = (0..120)
        .map(|at| {
            let address = format!("guest{at}@example.org");
            guest("Guest", &address, Answer::None, AttendeeKind::Required)
        })
        .collect();
    let rows = whole(details).people;
    assert_eq!(rows.len(), MOST_PEOPLE + 1);
    // The organiser is one of the hundred.
    assert_eq!(rows[MOST_PEOPLE].name, "23 more");
}

#[test]
fn only_what_is_known_stands_among_the_settings() {
    let labels = |details: Details| -> Vec<(&'static str, String)> {
        let settings = whole(details).settings;
        settings
            .into_iter()
            .map(|one| (one.label, one.value))
            .collect()
    };
    let last = |details| labels(details).pop().expect("a line");
    assert_eq!(last(own()), ("Reminder", "No reminder".to_owned()));
    let mut usual = own();
    usual.event.reminders = Reminders::Usual;
    usual.event.show_as = ShowAs::Away;
    assert_eq!(last(usual.clone()), ("Shows as", "Away".to_owned()));
    // It is reminded of, only not on the screen.
    usual.event.reminders = Reminders::Own(vec![EventReminder {
        at: ReminderAt::BeforeStart(15),
        by_mail: true,
    }]);
    assert_eq!(last(usual).0, "Shows as");
    let named = |names: &[&str]| {
        let mut details = own();
        details.event.categories = names
            .iter()
            .map(|name| CategoryName::new(name).expect("a name"))
            .collect();
        let whose = Whose {
            colours: HashMap::from([(CategoryName::new("Travel").expect("a name"), "red")]),
            ..work()
        };
        let mut face = window_of(details).face(&calendar(NOW), &wall(), &whose);
        let last = face.settings.pop().expect("a line");
        (last.label, last.value, last.dot)
    };
    assert_eq!(named(&["Travel"]), ("Category", "Travel".to_owned(), "red"));
    assert_eq!(
        named(&["Travel", "Other"]),
        ("Category", "Travel, Other".to_owned(), "")
    );
}

#[test]
fn what_is_done_in_a_window_is_asked_about_there_and_it_stays() {
    let mut logic = window_of(own());
    logic.act("delete");
    let (act, about) = asked(&mut logic);
    assert_eq!(
        (act, about.doing),
        (
            Act::Delete {
                key: KEY,
                note: String::new(),
            },
            Doing::Delete
        )
    );
    let mut logic = window_of(invitation());
    logic.act("accept");
    let (act, about) = asked(&mut logic);
    assert!(matches!(act, Act::Answer { .. }));
    assert_eq!(
        about.doing,
        Doing::Answer(Answer::Accepted, "Priya Raman".to_owned())
    );
    logic.act("reply");
    assert!(matches!(
        logic.take_effects().as_slice(),
        [Effect::Write { .. }]
    ));
    let mut logic = window_of(own());
    logic.act("edit");
    assert!(matches!(logic.take_effects().as_slice(), [Effect::Form(_)]));
    let to = CalendarId::from_raw(5).expect("a calendar");
    logic.move_to(to, "Personal · Calendar");
    let (act, about) = asked(&mut logic);
    assert_eq!(act, Act::Move { key: KEY, to });
    let doing = Doing::Move {
        to: "Personal · Calendar".to_owned(),
        series: true,
    };
    assert_eq!(about.doing, doing);
}

#[test]
fn calling_off_is_offered_only_where_it_is_allowed() {
    let mut fixed = own();
    fixed.allowed.deletes = Deletes::Nothing;
    let mut logic = window_of(fixed);
    let face = logic.face(&calendar(NOW), &wall(), &work());
    assert_eq!(ids(&face.foot), ["edit", "more"]);
    for id in ["delete", "remove", "cancel-meeting"] {
        logic.act(id);
        assert_eq!(logic.take_effects(), [], "{id}");
    }
    let mut meeting = own();
    meeting.allowed.deletes = Deletes::Cancel {
        with_message: false,
    };
    let mut logic = window_of(meeting);
    logic.act("cancel-meeting");
    assert!(matches!(asked(&mut logic).0, Act::Delete { .. }));
}

#[test]
fn a_window_goes_only_with_what_the_user_took_away() {
    let gone = |before: &dyn Fn(&mut EventLogic)| {
        let mut logic = window_of(own());
        before(&mut logic);
        logic.take_effects();
        logic.apply(&seen(Looked::Gone));
        let state = logic.face(&calendar(NOW), &wall(), &work()).state;
        (state, logic.take_effects())
    };
    let words = Effect::Announce("This meeting isn't in your calendar any more.");
    assert_eq!(gone(&|_| {}), ("gone", vec![words.clone()]));
    assert_eq!(
        gone(&|logic| logic.act("delete")),
        ("gone", vec![Effect::Finished])
    );
    let to = CalendarId::from_raw(5).expect("a calendar");
    assert_eq!(
        gone(&|logic| logic.move_to(to, "Personal · Calendar")).1,
        [Effect::Finished]
    );
    // The question was answered with "Keep it", and somebody else took it away later.
    let kept = gone(&|logic| {
        logic.act("delete");
        logic.stays();
    });
    assert_eq!(kept.1, [words]);
}

#[test]
fn those_who_havent_answered_are_written_to_and_nobody_else() {
    let mut details = invitation();
    details.event.is_own = true;
    details.event.answer = None;
    details.allowed.answers = false;
    let mut logic = window_of(details.clone());
    logic.act("remind");
    match logic.take_effects().as_slice() {
        [Effect::Write { to, subject, .. }] => {
            let to: Vec<_> = to.iter().map(|one| one.address().as_str()).collect();
            assert_eq!(
                (to, subject.as_str()),
                (vec!["sam@example.org"], "Design review")
            );
        }
        other => panic!("{other:?}"),
    }
    let silent = |change: &dyn Fn(&mut Details)| {
        let mut details = details.clone();
        change(&mut details);
        let mut logic = window_of(details);
        logic.act("remind");
        assert_eq!(logic.take_effects(), []);
        logic.face(&calendar(NOW), &wall(), &work()).remind
    };
    assert_eq!(silent(&|one| one.phase = EventPhase::Past), "");
    assert_eq!(silent(&|one| one.meaning = Meaning::Cancelled), "");
    assert_eq!(silent(&|one| one.event.is_own = false), "");
    assert_eq!(
        silent(&|one| one.event.people[2].answer = Answer::Declined),
        ""
    );
}

#[test]
fn a_window_that_opens_later_knows_what_stopped() {
    let stopped = WaitingChange {
        id: ItemChangeId::from_raw(9).expect("a change"),
        step: 40,
        account: AccountId::random(),
        key: Some(KEY),
        title: "Design review".to_owned(),
        deed: Deed::Change,
        stands: Stands::Failed(WhyNot::Refused),
        guests: 0,
        needed_by: Vec::new(),
        told: ToldGuests::default(),
        told_before: ToldGuests::default(),
        moved: None,
    };
    let mut logic = EventLogic::in_window(WINDOW, KEY, vec![stopped.clone()]);
    logic.apply(&seen(Looked::At(Box::new(own()))));
    logic.take_effects();
    let notice = logic.face(&calendar(NOW), &wall(), &work()).notice;
    assert_eq!(
        notice.text,
        "Couldn't save “Design review”. The server refused it."
    );
    logic.act("again");
    assert_eq!(
        logic.take_effects(),
        [Effect::Resolve(Box::new(stopped), Resolve::GoOn)]
    );
}

// ----- Beside the results of a search -----

#[test]
fn the_page_beside_a_search_shows_the_whole_event_and_acts_by_itself() {
    let mut details = invitation();
    details.words = Some("Bring the drawings.".to_owned());
    details.event.reminders = Reminders::Own(vec![EventReminder {
        at: ReminderAt::BeforeStart(15),
        by_mail: false,
    }]);
    let mut logic = EventLogic::default();
    logic.look_in_full(KEY);
    logic.apply(&looked(Looked::At(Box::new(details))));
    logic.take_effects();
    let face = logic.face(&calendar(NOW), &wall(), &work());
    assert_eq!(face.description, "Bring the drawings.");
    assert_eq!(face.people.len(), 3);
    // There are no rows for the settings there, so the reminder stays among the facts.
    let icons: Vec<_> = face.facts.iter().map(|one| one.icon).collect();
    assert!(
        icons.contains(&"bell") && !icons.contains(&"people"),
        "{icons:?}"
    );
    assert_eq!(ids(&face.foot), ["reply", "window", "delete", "more"]);
    // The calendar may show other days, where the event is not.
    logic.act("accept");
    let (act, _) = asked(&mut logic);
    assert!(matches!(act, Act::Answer { .. }));
    logic.act("window");
    assert_eq!(logic.take_effects(), [Effect::Window(KEY)]);
    logic.act("move");
    let calendar_id = CalendarId::from_raw(1).expect("a calendar");
    assert_eq!(
        logic.take_effects(),
        [Effect::ChooseCalendar(KEY, calendar_id, true)]
    );
    // The quick look at the same event is one again.
    logic.look(KEY);
    let face = logic.face(&calendar(NOW), &wall(), &work());
    assert_eq!((face.people.len(), face.description.as_str()), (0, ""));
}

fn file(id: &str, name: &str) -> EventFile {
    EventFile {
        id: id.parse().expect("an id"),
        name: SafeFileName::new(name),
        size: Some(12 * 1024 * 1024),
        at: FileAt::There,
    }
}

fn cards(logic: &EventLogic) -> Vec<FileCard> {
    logic.face(&calendar(NOW), &wall(), &work()).files
}

#[test]
fn the_files_are_shown_where_the_whole_event_is() {
    let told = |look| CalendarEvent::Files {
        look,
        files: vec![file("a", "drawings.pdf")],
    };
    let mut window = window_of(own());
    assert!(!window.apply(&told(WINDOW + 1)));
    assert_eq!(cards(&window), []);
    assert!(window.apply(&told(WINDOW)));
    assert_eq!(cards(&window)[0].name, "drawings.pdf");
    // Nobody asks for them in the quick look.
    let mut quick = looking_at(own());
    quick.look(KEY);
    assert_eq!(quick.take_effects().len(), 1);
    quick.apply(&told(QUICK));
    assert_eq!(cards(&quick), []);
    // The page beside a search does.
    quick.look_in_full(KEY);
    let asks = Effect::Send(CalendarCommand::Files {
        look: QUICK,
        act: FileAct::List,
    });
    assert_eq!(quick.take_effects().last(), Some(&asks));
    assert_eq!(cards(&quick).len(), 1);
    // Another event has files of its own, and those of this one can come late.
    quick.look_in_full(Key::Draft(8));
    assert!(!quick.apply(&told(QUICK)));
    let mut other = own();
    other.key = Key::Draft(8);
    quick.apply(&looked(Looked::At(Box::new(other))));
    assert_eq!(cards(&quick), []);
}

#[test]
fn a_file_is_opened_saved_and_tried_again() {
    let mut logic = window_of(own());
    logic.apply(&CalendarEvent::Files {
        look: WINDOW,
        files: vec![file("a", "drawings.pdf")],
    });
    let id = file("a", "").id;
    let window = ParentWindow::none();
    logic.open_file(0, window.clone());
    logic.open_file(1, window.clone());
    let opens = files(FileAct::Open {
        file: id.clone(),
        window: window.clone(),
    });
    assert_eq!(logic.take_effects(), std::slice::from_ref(&opens));
    let failed = CalendarEvent::File {
        look: WINDOW,
        file: id.clone(),
        state: FileState::Failed(FileProblem::NoApplication),
    };
    assert!(logic.apply(&failed));
    assert_eq!(
        logic.take_effects(),
        [Effect::Say(
            "drawings.pdf: No application opened it.".to_owned()
        )]
    );
    assert_eq!(cards(&logic)[0].status, "failed");
    logic.retry_file(0, window.clone());
    assert_eq!(logic.take_effects(), [opens]);

    logic.save_file(0);
    let effects = logic.take_effects();
    let [Effect::Choose(request, FileChoice::SaveAs(name))] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(name.as_str(), "drawings.pdf");
    let to = std::path::PathBuf::from("/tmp/drawings.pdf");
    // An answer to somebody else's question.
    logic.chosen(request + 1, &Chosen::Path(to.clone()));
    assert_eq!(logic.take_effects(), []);
    logic.chosen(*request, &Chosen::Path(to.clone()));
    let saves = files(FileAct::Save { file: id, to });
    assert_eq!(logic.take_effects(), [saves]);
    logic.save_file(0);
    let effects = logic.take_effects();
    let [Effect::Choose(request, _)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    logic.chosen(*request, &Chosen::Failed);
    let notice = Notice::error("Couldn't open the file chooser.".to_owned());
    assert_eq!(logic.take_effects(), [Effect::Tell(notice)]);
}

#[test]
fn a_time_that_is_only_busy_has_no_window() {
    let mut details = own();
    details.is_only_busy = true;
    let mut logic = looking_at(details);
    let face = logic.face(&calendar(NOW), &wall(), &work());
    assert!(!ids(&face.foot).contains(&"window"), "{:?}", face.foot);
    logic.act("window");
    assert_eq!(logic.take_effects(), []);
}

#[test]
fn whether_the_others_were_told_is_asked_over_the_event() {
    let mut mine = invitation();
    mine.event.is_own = true;
    mine.event.organizer = Some(who("Alex", "alex@example.com"));
    mine.event.people.remove(0);
    let change = EventWork::Change {
        seen: seen_event(),
        wish: Box::default(),
        loses: Box::default(),
    };
    let made = EventWork::Create {
        key: NewItemKey::random(Timestamp::from_unix_millis(NOW)),
        draft: Box::new(EventDraft {
            time: mine.event.time.clone(),
            says: EventWish::default(),
        }),
    };
    let saved = "“Offsite” is saved, but the server's answer was lost. It may have told the 2 people already, or not.";
    let shown = face(doubted(mine.clone(), change.clone(), true)).notice;
    assert_eq!(
        (shown.title, shown.text.as_str()),
        ("Were the others told?", saved)
    );
    assert_eq!(ids(&shown.actions), ["send-by-mail", "leave-it"]);
    assert!(shown.actions.iter().all(|one| one.kind == "secondary"));
    assert_eq!(shown.actions[0].note, "They may get it twice.");
    assert_eq!(
        shown.actions[1].note,
        "If the server didn't tell them, they don't know."
    );
    let shown = face(doubted(mine.clone(), made, true)).notice;
    assert_eq!(
        shown.text,
        format!("{saved} If one of them has answered, it has.")
    );
    // One's own answer goes to whoever holds the meeting.
    let answer = EventWork::Answer {
        seen: seen_event(),
        reply: Reply::new(Answer::Accepted),
    };
    let shown = face(doubted(invitation(), answer, false)).notice;
    assert_eq!(
        shown.text,
        "Your answer is saved, but the server's answer was lost. Priya Raman may have it already, or not."
    );
    // At a server that is no such one my-mail can't write to them.
    assert_eq!(ids(&shown.actions), ["leave-it"]);

    let mut logic = looking_at(doubted(mine.clone(), change, true));
    logic.act("send-by-mail");
    logic.act("leave-it");
    assert_eq!(
        logic.take_effects(),
        [
            Effect::Mail(CalendarCommand::TellByMail { id: 3 }),
            Effect::Send(CalendarCommand::Seen { id: 3 })
        ]
    );

    // Nobody knows what the change was, as the change itself was lost.
    let event = EventId::from_raw(8).expect("an event");
    mine.key = Key::Stored {
        event,
        occurrence: None,
    };
    mine.told_unknown = true;
    let mut logic = looking_at(mine);
    let shown = logic
        .face(&calendar(NOW), &wall(), &Whose::default())
        .notice;
    assert_eq!(ids(&shown.actions), ["leave-it"]);
    logic.act("send-by-mail");
    logic.act("leave-it");
    assert_eq!(
        logic.take_effects(),
        [Effect::Send(CalendarCommand::LeaveUntold { event })]
    );
}

/// Sam, whom the user always encrypts to.
fn sam() -> Marked {
    Marked {
        people: vec![Mailbox {
            name: DisplayName::new("Sam Weber"),
            address: ClaimedAddress::new("sam@example.org"),
        }],
        is_certain: true,
    }
}

#[test]
fn whoever_a_mail_was_held_back_from_is_named_at_the_event() {
    let changed = || EventWork::Change {
        seen: seen_event(),
        wish: Box::default(),
        loses: Box::default(),
    };
    let mut details = doubted(own(), changed(), true);
    let doubt = details.after[0].clone();
    details.after = vec![After {
        id: 5,
        told: my_mail_core::calendar::Told::Nobody,
        held: Some(sam()),
        ..doubt.clone()
    }];
    details.told_unknown = false;
    let mut logic = looking_at(details.clone());
    let shown = logic
        .face(&calendar(NOW), &wall(), &Whose::default())
        .notice;
    assert_eq!(
        shown.text,
        "Sam Weber wasn't told of “Offsite”. You always encrypt to them, and mails about meetings can't be encrypted."
    );
    assert_eq!(ids(&shown.actions), ["send-anyway", "leave-untold"]);
    // There is no doubt that could be answered here.
    logic.act("send-by-mail");
    logic.act("leave-it");
    assert_eq!(logic.take_effects(), []);
    logic.act("send-anyway");
    logic.act("leave-untold");
    assert_eq!(
        logic.take_effects(),
        [
            Effect::Mail(CalendarCommand::TellReadably {
                id: 5,
                agreed: sam()
            }),
            Effect::Send(CalendarCommand::Seen { id: 5 }),
        ]
    );

    // Whether the others were told is asked first; it is another notice.
    details.after.push(doubt);
    details.told_unknown = true;
    let mut logic = looking_at(details);
    let shown = logic
        .face(&calendar(NOW), &wall(), &Whose::default())
        .notice;
    assert_eq!(ids(&shown.actions), ["send-by-mail", "leave-it"]);
    logic.act("leave-it");
    assert_eq!(
        logic.take_effects(),
        [Effect::Send(CalendarCommand::Seen { id: 3 })]
    );
}

#[test]
fn an_event_whose_people_were_told_has_no_notice() {
    let mut logic = looking_at(invitation());
    let shown = logic
        .face(&calendar(NOW), &wall(), &Whose::default())
        .notice;
    assert_eq!(shown, Said::default());
    logic.act("send-by-mail");
    logic.act("leave-it");
    assert_eq!(logic.take_effects(), []);
}
