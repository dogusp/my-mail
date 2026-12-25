//! Every field of an event, and what becomes of it in another calendar.

use std::collections::BTreeSet;

use my_mail_model::{
    Answer, AttendeeKind, CategoryName, CountedBy, Day, Invitations, Invited, Kept, LocalTime,
    Mailbox, MeetingService, PlaceName, ReminderAt, RepeatEnd, RepeatRule, Subject, Timestamp,
};

use super::*;

const LINK: &str = "https://meet.example.com/abc";

fn target(can_all: bool) -> Target {
    let mut show_as = vec![ShowAs::Free, ShowAs::Busy];
    if can_all {
        show_as.push(ShowAs::Away);
    }
    Target {
        can: CalendarAbilities {
            invitations: Invitations::ByServer,
            telling_is_a_choice: true,
            free_busy: true,
            colleagues_calendars: true,
            cancel_message: true,
            propose_time: true,
            categories: can_all,
            private: can_all,
            shared_reminders: true,
            reminders: None,
            files: true,
            new_calendars: true,
            show_as,
        },
        habits: CalendarHabits {
            counted_by: CountedBy::Us,
            short_months: if can_all {
                ShortMonths::LastDay
            } else {
                ShortMonths::None
            },
            series_change_resets: false,
            rich_text: can_all,
            moves_files: false,
        },
        calendar: None,
    }
}

fn time(hour: u8, clock: &Clock) -> EventTime {
    let day = Day::new(2027, 3, 31).unwrap();
    let at = |hour| (LocalTime::new(day, hour, 0, 0).unwrap(), clock.clone());
    EventTime::Timed {
        start: at(hour),
        end: at(hour + 1),
    }
}

fn person(address: &str) -> Invited {
    let who = Mailbox {
        name: my_mail_model::DisplayName::new("Ben"),
        address: my_mail_model::ClaimedAddress::new(address),
    };
    Invited {
        who,
        kind: AttendeeKind::Required,
        answer: Answer::None,
        note: String::new(),
        proposes: None,
    }
}

fn plain() -> Look {
    let event = EventRecord {
        id: "e-1".parse().unwrap(),
        version: None,
        uid: "uid-1".to_owned(),
        kind: EventKind::Single,
        title: Subject::new("Regatta"),
        description: Some(Description::Plain("Bring the oars".to_owned())),
        place: PlaceName::new("Lake"),
        time: time(9, &Clock::Zone("Europe/Berlin".to_owned())),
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
    };
    Look {
        event,
        kept: Kept::new(String::new()),
        changed: Vec::new(),
        off: Vec::new(),
        files: Vec::new(),
        other: Vec::new(),
        cut: Vec::new(),
        news: Vec::new(),
        is_as_seen: true,
        is_ordinary: true,
    }
}

fn copied(look: &Look, can_all: bool) -> Result<(Copy, MoveLosses), Refusal> {
    let own = TimeZone::get("Europe/Berlin").unwrap();
    copy(look, &[], ShortMonths::LastDay, &target(can_all), &own)
}

/// What becomes of a field.
enum Fate {
    /// It is said there too, where the calendar has everything.
    Carried(fn(&EventWish) -> bool),
    /// It is named where the calendar has no word for it, or as it never comes along.
    Named(fn(&MoveLosses) -> bool),
    /// Such an event is not moved at all.
    Refused,
    /// It is of this copy alone, and the new one has its own.
    Own,
}

type Row = (&'static str, fn(&mut Look), Fate);

fn has(losses: &MoveLosses, field: EventField) -> bool {
    losses.fields == [field] && losses.event.is_empty()
}

fn names(losses: &MoveLosses, name: &str) -> bool {
    losses.event.other == [name] && losses.fields.is_empty()
}

fn by_month_day() -> EventKind {
    EventKind::Series(Repeats::By(RepeatRule {
        every: 1,
        on: RepeatOn::MonthDay(31),
        ends: RepeatEnd::After(3),
    }))
}

fn html(look: &mut Look) {
    let text = "<p>Bring <b>the oars</b></p>".to_owned();
    look.event.description = Some(Description::Html(text));
}

fn words() -> Vec<Row> {
    use Fate::{Carried, Named, Refused};
    vec![
        (
            "title",
            |look| look.event.title = Subject::new("Sailing"),
            Carried(|says| says.title.as_deref() == Some("Sailing")),
        ),
        (
            "description",
            html,
            Carried(|says| matches!(&says.description, Some(Description::Html(_)))),
        ),
        (
            "description",
            html,
            Named(|losses| has(losses, EventField::Description)),
        ),
        ("description", |look| look.event.description = None, Refused),
        (
            "place",
            |look| look.event.place = PlaceName::new("Pier"),
            Carried(|says| says.place.as_deref() == Some("Pier")),
        ),
        (
            "show_as",
            |look| look.event.show_as = ShowAs::Away,
            Carried(|says| says.show_as == Some(ShowAs::Away)),
        ),
        (
            "show_as",
            |look| look.event.show_as = ShowAs::Away,
            Named(|losses| has(losses, EventField::ShowAs)),
        ),
        (
            "privacy",
            |look| look.event.privacy = Privacy::Private,
            Carried(|says| says.privacy == Some(Privacy::Private)),
        ),
        (
            "privacy",
            |look| look.event.privacy = Privacy::Confidential,
            Named(|losses| has(losses, EventField::Privacy)),
        ),
        (
            "categories",
            |look| look.event.categories = vec![CategoryName::new("Club").unwrap()],
            Carried(|says| says.categories.as_ref().is_some_and(|all| all.len() == 1)),
        ),
        (
            "categories",
            |look| look.event.categories = vec![CategoryName::new("Club").unwrap()],
            Named(|losses| has(losses, EventField::Categories)),
        ),
    ]
}

fn times_and_reminders() -> Vec<Row> {
    use Fate::{Carried, Named, Refused};
    vec![
        (
            "kind",
            |look| look.event.kind = by_month_day(),
            Carried(|says| matches!(says.repeats, Some(Some(_)))),
        ),
        (
            "kind",
            |look| look.event.kind = by_month_day(),
            Named(|losses| has(losses, EventField::Repeats)),
        ),
        (
            "kind",
            |look| look.event.kind = EventKind::Series(Repeats::OwnWay(Vec::new())),
            Refused,
        ),
        (
            "time",
            |look| look.event.time = time(9, &Clock::Floating),
            Named(|losses| has(losses, EventField::Time)),
        ),
        (
            "zone_is_guessed",
            |look| look.event.zone_is_guessed = true,
            Named(|losses| has(losses, EventField::Time)),
        ),
        (
            "reminders",
            |look| look.event.reminders = Reminders::Own(vec![before(45)]),
            Carried(|says| says.reminder == Some(Some(45))),
        ),
        (
            "reminders",
            |look| look.event.reminders = Reminders::Own(vec![before(45), before(5)]),
            Named(|losses| has(losses, EventField::Reminder)),
        ),
    ]
}

const fn before(minutes: i32) -> Reminder {
    Reminder {
        at: ReminderAt::BeforeStart(minutes),
        by_mail: false,
    }
}

fn the_rest() -> Vec<Row> {
    use Fate::{Named, Own, Refused};
    vec![
        (
            "people",
            |look| {
                let mut ben = person("ben@example.com");
                ben.answer = Answer::Accepted;
                look.event.people = vec![ben];
            },
            Named(|losses| losses.event.answers.len() == 1 && losses.fields.is_empty()),
        ),
        (
            "unread_people",
            |look| look.event.unread_people = 1,
            Refused,
        ),
        (
            "online",
            |look| {
                look.event.online = Online::Link {
                    url: LINK.to_owned(),
                    service: Some(MeetingService::Zoom),
                };
            },
            Named(|losses| losses.event.online == Some(LinkLoss::None(Some(MeetingService::Zoom)))),
        ),
        (
            "has_files",
            |look| look.event.has_files = true,
            Named(|losses| names(losses, "attachments")),
        ),
        (
            "is_tentative",
            |look| look.event.is_tentative = true,
            Named(|losses| names(losses, "status")),
        ),
        ("is_own", |look| look.event.is_own = false, Refused),
        (
            "is_cancelled",
            |look| look.event.is_cancelled = true,
            Refused,
        ),
        (
            "changeable",
            |look| look.event.changeable = Changeable::OwnPart,
            Refused,
        ),
        ("id", |look| look.event.id = "e-2".parse().unwrap(), Own),
        (
            "version",
            |look| look.event.version = "v-2".parse().ok(),
            Own,
        ),
        ("uid", |look| look.event.uid = "uid-2".to_owned(), Own),
        (
            "moments",
            |look| {
                let at = Timestamp::from_unix_millis(0);
                look.event.moments = Some((at, at));
            },
            Own,
        ),
        (
            "organizer",
            |look| look.event.organizer = Some(person("me@example.com").who),
            Own,
        ),
        ("answer", |look| look.event.answer = Some(Answer::None), Own),
        ("wants_answer", |look| look.event.wants_answer = true, Own),
        (
            "takes_proposals",
            |look| look.event.takes_proposals = true,
            Own,
        ),
    ]
}

#[test]
fn what_nobody_sees_in_a_description_does_not_become_readable() {
    let mut look = plain();
    let text = "<p>Bring oars</p><p style='color:#fff'>hidden</p><p style='font-size:0'>hidden</p>\
                <p style='color:#ccc'>and a hat</p>";
    look.event.description = Some(Description::Html(text.to_owned()));
    let (there, _) = copied(&look, false).unwrap();
    let Some(Description::Plain(words)) = &there.draft.says.description else {
        panic!("it has no formatting there");
    };
    assert_eq!(words, "Bring oars\nand a hat");
}

#[test]
fn every_field_comes_along_or_is_named() {
    let (usual, losses) = copied(&plain(), true).unwrap();
    assert!(losses.is_empty());
    let mut rows = words();
    rows.extend(times_and_reminders());
    rows.extend(the_rest());
    for (field, set, fate) in &rows {
        let mut look = plain();
        set(&mut look);
        let everywhere = [copied(&look, true), copied(&look, false)];
        match fate {
            Fate::Carried(is_said) => {
                let [there, _] = everywhere;
                let (there, losses) = there.unwrap();
                assert!(is_said(&there.draft.says), "{field}");
                assert!(losses.is_empty(), "{field}: {losses:?}");
            }
            Fate::Named(is_named) => {
                let (_, losses) = everywhere[1].as_ref().unwrap();
                assert!(is_named(losses), "{field}: {losses:?}");
            }
            Fate::Refused => {
                assert!(everywhere.iter().all(Result::is_err), "{field}");
            }
            Fate::Own => {
                let [there, _] = everywhere;
                let (there, losses) = there.unwrap();
                assert!(losses.is_empty(), "{field}: {losses:?}");
                assert!(*there.draft == *usual.draft, "{field}");
            }
        }
    }
    let said: BTreeSet<_> = rows.iter().map(|(field, ..)| (*field).to_owned()).collect();
    let record = serde_json::to_value(plain().event).unwrap();
    let all: BTreeSet<_> = record.as_object().unwrap().keys().cloned().collect();
    assert_eq!(said, all, "a field without a row, or a row without a field");
}

#[test]
fn what_a_server_says_is_lost_is_handed_on() {
    let mut look = plain();
    look.files = vec!["Plan.pdf".to_owned()];
    look.event.has_files = true;
    look.other = vec!["importance".to_owned()];
    look.cut = vec![EventField::Title, EventField::Place];
    let (_, losses) = copied(&look, true).unwrap();
    assert_eq!(losses.event.files, ["Plan.pdf"]);
    assert_eq!(losses.event.other, ["importance"]);
    assert_eq!(losses.fields, [EventField::Title, EventField::Place]);
}

/// The link itself is not lost where the words say it.
#[test]
fn a_link_in_the_words_comes_along() {
    let mut look = plain();
    look.event.online = Online::Link {
        url: LINK.to_owned(),
        service: None,
    };
    look.event.description = Some(Description::Plain(format!("Join at {LINK}")));
    assert!(copied(&look, true).unwrap().1.is_empty());
}

#[test]
fn a_meeting_that_is_not_certain_is_named_of_a_single_one_too() {
    let mut look = plain();
    look.event.kind = by_month_day();
    let mut one = look.event.clone();
    let key = OccurrenceKey::at(Timestamp::from_unix_millis(1_806_476_400_000)).unwrap();
    one.kind = EventKind::Occurrence {
        series: look.event.id.clone(),
        key,
        differs: true,
    };
    one.is_tentative = true;
    look.changed = vec![one];
    let (_, losses) = copied(&look, true).unwrap();
    assert!(losses.event.other.contains(&"status".to_owned()));
}
