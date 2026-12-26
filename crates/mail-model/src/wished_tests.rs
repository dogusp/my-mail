use super::*;
use crate::{AccountId, CategoryName, Day, Description, LocalTime, RepeatEnd, RepeatOn, Telling};

fn id(text: &str) -> RemoteId {
    text.parse().unwrap()
}

fn at(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms)
}

fn key() -> NewItemKey {
    NewItemKey::from_stored("00000000000000000000000000000007", at(7)).unwrap()
}

fn hour(hour: u8, clock: &Clock) -> EventTime {
    let day = Day::new(2026, 12, 15).unwrap();
    let time = |hour| (LocalTime::new(day, hour, 0, 0).unwrap(), clock.clone());
    EventTime::Timed {
        start: time(hour),
        end: time(hour + 1),
    }
}

fn guest(name: &str, kind: AttendeeKind) -> Invitee {
    Invitee {
        address: format!("{name}@example.com").parse().unwrap(),
        name: name.to_owned(),
        kind,
    }
}

fn event(says: EventWish) -> EventRecord {
    let draft = EventDraft {
        time: hour(9, &Clock::Utc),
        says,
    };
    EventRecord::of_draft(id("e"), &draft, &[])
}

#[test]
fn a_wish_changes_what_it_names_and_nothing_else() {
    let before = event(EventWish {
        title: Some("Review".to_owned()),
        people: Some(vec![
            guest("ben", AttendeeKind::Required),
            guest("ann", AttendeeKind::Required),
        ]),
        ..EventWish::default()
    });
    assert_eq!(before.with(&EventWish::default(), &[]), before);
    let mut answered = before.clone();
    answered.people[0].answer = Answer::Accepted;
    answered.organizer = Some(answered.people[1].who.clone());
    let berlin = Clock::Zone("Europe/Berlin".to_owned());
    let rule = RepeatRule {
        every: 1,
        on: RepeatOn::Days,
        ends: RepeatEnd::Never,
    };
    let wish = EventWish {
        title: Some("Long\nreview".to_owned()),
        description: Some(Description::Plain("Bring it".to_owned())),
        place: Some("Room 4".to_owned()),
        time: Some(hour(11, &berlin)),
        repeats: Some(Some(rule)),
        people: Some(vec![
            guest("BEN", AttendeeKind::Optional),
            guest("cem", AttendeeKind::Resource),
        ]),
        show_as: Some(ShowAs::Free),
        privacy: Some(Privacy::Private),
        categories: Some(vec![CategoryName::new("Red").unwrap()]),
        reminder: None,
        online: Some(true),
        files: None,
    };
    let after = answered.with(&wish, &[]);
    assert_eq!(after.title.as_str(), "Long review");
    assert_eq!(after.description, wish.description);
    assert_eq!(after.place.as_str(), "Room 4");
    assert_eq!(
        (after.time.clone(), after.moments),
        (hour(11, &berlin), None)
    );
    assert_eq!(after.kind, EventKind::Series(Repeats::By(rule)));
    assert_eq!(
        (after.show_as, after.privacy),
        (ShowAs::Free, Privacy::Private)
    );
    assert_eq!(after.categories, [CategoryName::new("Red").unwrap()]);
    assert_eq!(after.online, Online::Pending);
    // Whoever holds it stays, who is asked again keeps their answer, and who is new has none.
    let people: Vec<_> = after
        .people
        .iter()
        .map(|one| (one.who.address.key(), one.kind, one.answer))
        .collect();
    assert_eq!(
        people,
        [
            (
                "ann@example.com".to_owned(),
                AttendeeKind::Required,
                Answer::None
            ),
            (
                "ben@example.com".to_owned(),
                AttendeeKind::Optional,
                Answer::Accepted
            ),
            (
                "cem@example.com".to_owned(),
                AttendeeKind::Resource,
                Answer::None
            ),
        ]
    );
    let once = EventWish {
        repeats: Some(None),
        online: Some(false),
        ..EventWish::default()
    };
    let after = after.with(&once, &[]);
    assert_eq!((after.kind, after.online), (EventKind::Single, Online::No));
}

#[test]
fn a_single_meeting_of_a_series_never_becomes_one() {
    let kind = EventKind::Occurrence {
        series: id("s"),
        key: "20261215".parse().unwrap(),
        differs: true,
    };
    let one = EventRecord {
        kind: kind.clone(),
        ..event(EventWish::default())
    };
    let wish = EventWish {
        repeats: Some(None),
        ..EventWish::default()
    };
    assert_eq!(one.with(&wish, &[]).kind, kind);
}

#[test]
fn a_time_on_utc_is_known_at_once_and_whole_days_have_no_moment() {
    let before = event(EventWish::default());
    let nine = at(1_797_325_200_000);
    assert_eq!(
        before.moments,
        Some((nine, at(nine.unix_millis() + 3_600_000)))
    );
    let first = Day::new(2026, 12, 15).unwrap();
    let days = EventTime::AllDay {
        first,
        until: first.plus(1),
    };
    let wish = EventWish {
        time: Some(days.clone()),
        ..EventWish::default()
    };
    let after = before.with(&wish, &[]);
    assert_eq!((after.time, after.moments), (days, None));
    // The same time again leaves what the server said of it.
    let mut said = before.clone();
    said.moments = Some((at(1), at(2)));
    let wish = EventWish {
        time: Some(said.time.clone()),
        ..EventWish::default()
    };
    assert_eq!(said.with(&wish, &[]).moments, said.moments);
}

#[test]
fn the_reminder_that_is_shown_is_the_one_that_changes() {
    let before = |minutes| ReminderAt::BeforeStart(minutes);
    let one = |at, by_mail| Reminder { at, by_mail };
    let usual = [one(before(10), false), one(before(60), true)];
    let event = event(EventWish::default());
    assert_eq!(event.reminders, Reminders::Usual);
    let wish = |reminder| EventWish {
        reminder: Some(reminder),
        ..EventWish::default()
    };
    let after = event.with(&wish(Some(15)), &usual).reminders;
    let expected = vec![one(before(15), false), one(before(60), true)];
    assert_eq!(after, Reminders::Own(expected));
    let after = event.with(&wish(None), &usual).reminders;
    assert_eq!(after, Reminders::Own(vec![one(before(60), true)]));
    let after = event.with(&wish(Some(5)), &[]).reminders;
    assert_eq!(after, Reminders::Own(vec![one(before(5), false)]));
}

#[test]
fn an_answer_is_shown_at_once() {
    let event = event(EventWish::default());
    let after = event.answered(&Reply::new(Answer::Declined));
    assert_eq!(after.answer, Some(Answer::Declined));
}

fn seen(event: &str) -> EventSeen {
    EventSeen {
        id: id(event),
        occurrence: Some("20261215".parse().unwrap()),
    }
}

#[test]
fn a_waiting_call_gets_the_new_name_wherever_it_has_the_old() {
    let new = key().as_id().unwrap();
    assert_eq!(new.as_str(), "new:00000000000000000000000000000007");
    let works = |event: &str| {
        vec![
            EventWork::Change {
                seen: seen(event),
                wish: Box::default(),
                loses: Box::default(),
            },
            EventWork::Answer {
                seen: seen(event),
                reply: Reply::new(Answer::Accepted),
            },
            EventWork::Delete {
                seen: seen(event),
                note: String::new(),
            },
            EventWork::Cut {
                seen: seen(event),
                wish: Box::default(),
                key: key(),
            },
            EventWork::End { seen: seen(event) },
        ]
    };
    let call = |calendar: &str, work| EventCall {
        calendar: id(calendar),
        work,
        telling: Telling::Nobody,
        at: at(1),
    };
    for (before, after) in works(new.as_str()).into_iter().zip(works("e-1")) {
        let renamed = call("c", before).renamed(&new, &id("e-1"));
        assert_eq!(renamed, call("c", after.clone()));
        // The calendar can be new as well.
        let renamed = call(new.as_str(), after.clone()).renamed(&new, &id("c"));
        assert_eq!(renamed, call("c", after.clone()));
        assert_eq!(
            call("c", after.clone()).renamed(&new, &id("x")),
            call("c", after)
        );
    }
    let made = |calendar: &str| {
        let draft = EventDraft {
            time: hour(9, &Clock::Utc),
            says: EventWish::default(),
        };
        let work = EventWork::Create {
            key: key(),
            draft: Box::new(draft),
        };
        call(calendar, work)
    };
    assert_eq!(made(new.as_str()).renamed(&new, &id("c")), made("c"));

    let account = AccountId::random();
    let moving = |from: &str, event: &str, to: &str| MoveCall {
        from: id(from),
        event: id(event),
        account: Some(account),
        to: id(to),
        key: key(),
        telling: Telling::Nobody,
        called_off: None,
        at: at(1),
    };
    for (before, after) in [
        (moving(new.as_str(), "e", "t"), moving("x", "e", "t")),
        (moving("f", new.as_str(), "t"), moving("f", "x", "t")),
        (moving("f", "e", new.as_str()), moving("f", "e", "x")),
    ] {
        assert_eq!(before.renamed(&new, &id("x")), after);
    }

    let calendar = |work| CalendarCall { work, at: at(1) };
    let change = |of: &str| CalendarWork::Change {
        calendar: id(of),
        name: Some("Club".to_owned()),
        colour: None,
    };
    let delete = |of: &str| CalendarWork::Delete { calendar: id(of) };
    for (before, after) in [
        (change(new.as_str()), change("c")),
        (delete(new.as_str()), delete("c")),
        (delete("b"), delete("b")),
    ] {
        assert_eq!(calendar(before).renamed(&new, &id("c")), calendar(after));
    }
}

#[test]
fn only_a_cut_gets_another_key_and_nothing_else_of_it_changes() {
    let call = |work| EventCall {
        calendar: id("c"),
        work,
        telling: Telling::People,
        at: at(1),
    };
    let cut = |key| {
        call(EventWork::Cut {
            seen: seen("e"),
            wish: Box::new(EventWish {
                title: Some("Later".to_owned()),
                ..EventWish::default()
            }),
            key,
        })
    };
    let other = NewItemKey::random(at(2));
    assert_eq!(cut(key()).cut_under(other), Some(cut(other)));
    assert_eq!(
        call(EventWork::End { seen: seen("e") }).cut_under(other),
        None
    );
    let draft = EventDraft {
        time: hour(9, &Clock::Utc),
        says: EventWish::default(),
    };
    let create = EventWork::Create {
        key: key(),
        draft: Box::new(draft),
    };
    assert_eq!(call(create).cut_under(other), None);
}

#[test]
fn only_what_touches_the_time_has_to_be_counted_again() {
    let change = |wish| EventWork::Change {
        seen: seen("e"),
        wish: Box::new(wish),
        loses: Box::default(),
    };
    assert!(!change(EventWish::default()).moves());
    assert!(
        change(EventWish {
            time: Some(hour(9, &Clock::Utc)),
            ..EventWish::default()
        })
        .moves()
    );
    assert!(
        change(EventWish {
            repeats: Some(None),
            ..EventWish::default()
        })
        .moves()
    );
    let end = EventWork::End { seen: seen("e") };
    assert!(end.moves());
    assert_eq!(end.ends_before(), seen("e").occurrence);
    assert_eq!(change(EventWish::default()).ends_before(), None);
    assert!(AttendeeKind::Optional.is_person() && !AttendeeKind::Resource.is_person());
}

#[test]
fn an_occurrence_is_as_far_from_the_series_as_its_name_is() {
    let berlin = Clock::Zone("Europe/Berlin".to_owned());
    let mut series = event(EventWish::default());
    let rule = RepeatRule {
        every: 1,
        on: RepeatOn::Days,
        ends: RepeatEnd::Never,
    };
    series.kind = EventKind::Series(Repeats::By(rule));
    // At nine in Berlin, from 27 March on; the clocks go forward in the night after.
    let on = |day: u8| {
        let time = |hour| LocalTime::new(Day::new(2027, 3, day).unwrap(), hour, 0, 0).unwrap();
        (time(9), time(10), time(8), time(7))
    };
    let (start, end, in_utc, _) = on(27);
    series.time = EventTime::Timed {
        start: (start, berlin.clone()),
        end: (end, berlin.clone()),
    };
    let from = in_utc.as_utc();
    let hour = |at: Timestamp| at_later(at, 3_600_000);
    series.moments = Some((from, hour(from)));
    let (start, end, _, in_utc) = on(29);
    let key = OccurrenceKey::Utc(in_utc);
    let one = series.occurrence(key);
    let time = EventTime::Timed {
        start: (start, berlin.clone()),
        end: (end, berlin),
    };
    let from = in_utc.as_utc();
    assert_eq!((one.time, one.moments), (time, Some((from, hour(from)))));
    let kind = EventKind::Occurrence {
        series: series.id.clone(),
        key,
        differs: true,
    };
    assert_eq!(one.kind, kind);

    // Without a zone, on whole days, and where nobody knows the moment.
    series.moments = None;
    let (_, _, there, _) = on(29);
    let one = series.occurrence(OccurrenceKey::Floating(there));
    assert_eq!(one.time.first_day(), there.day());
    assert_eq!(one.moments, None);
    assert_eq!(series.occurrence(key).time, series.time);
    let first = Day::new(2027, 3, 27).unwrap();
    let days = |first: Day| EventTime::AllDay {
        first,
        until: first.plus(2),
    };
    series.time = days(first);
    let one = series.occurrence(OccurrenceKey::Day(first.plus(7)));
    assert_eq!((one.time, one.moments), (days(first.plus(7)), None));
    assert_eq!(series.time.moved(i64::MAX), None);
}

fn at_later(at: Timestamp, by: i64) -> Timestamp {
    Timestamp::from_unix_millis(at.unix_millis() + by)
}

#[test]
fn a_call_follows_the_occurrence_to_its_new_name() {
    let call = |work| EventCall {
        calendar: id("c"),
        work,
        telling: Telling::Nobody,
        at: at(1),
    };
    let new: OccurrenceKey = "20261216T090000Z".parse().unwrap();
    let end = |occurrence| {
        call(EventWork::End {
            seen: EventSeen {
                id: id("e"),
                occurrence,
            },
        })
    };
    let other = call(EventWork::End {
        seen: EventSeen {
            id: id("series"),
            occurrence: Some(new),
        },
    });
    // Its own id and its old name are nobody's any more.
    for before in [seen("e").occurrence, None] {
        assert_eq!(end(before).at_occurrence(&id("series"), new), other);
    }
}

#[test]
fn a_move_that_waits_follows_the_event_to_where_it_is() {
    let [one, two] = [1, 2].map(|number| {
        format!("00000000-0000-4000-8000-00000000000{number}")
            .parse::<AccountId>()
            .unwrap()
    });
    let call = |from: &str, account, to: &str| MoveCall {
        from: id(from),
        event: id("e"),
        account,
        to: id(to),
        key: NewItemKey::from_stored("00000000000000000000000000000007", at(7)).unwrap(),
        telling: Telling::Nobody,
        called_off: None,
        at: at(1),
    };
    // Wished in the account `one`: from "a" to "b", and to "b" of the account `two`.
    for (wished, from, now, is) in [
        (None, "c", one, Some(call("c", None, "b"))),
        (None, "b", one, None),
        (None, "b", two, Some(call("b", Some(one), "b"))),
        (Some(two), "c", one, Some(call("c", Some(two), "b"))),
        (Some(two), "c", two, Some(call("c", None, "b"))),
        (Some(two), "b", two, None),
        (Some(two), "b", one, Some(call("b", Some(two), "b"))),
    ] {
        let after = call("a", wished, "b").starting_from(&id(from), one, now);
        assert_eq!(after, is, "{from}");
    }
    // What was said of the calendar it leaves is of no use where it stays within the account.
    let said = |account| MoveCall {
        called_off: Some(Telling::People),
        ..call("c", account, "b")
    };
    let wished = said(Some(two));
    let away = wished.starting_from(&id("c"), one, one);
    assert_eq!(away, Some(said(Some(two))));
    let within = wished.starting_from(&id("c"), one, two);
    assert_eq!(within, Some(call("c", None, "b")));
}

fn contact_call(work: ContactWork) -> ContactCall {
    ContactCall {
        place: id("book"),
        work,
        at: at(1),
    }
}

fn member(place: &str, contact: &str, uid: Option<&str>) -> Member {
    Member {
        place: id(place),
        id: id(contact),
        uid: uid.map(str::to_owned),
    }
}

fn members(group: GroupKey, join: Vec<Member>, leave: Vec<Member>) -> ContactCall {
    contact_call(ContactWork::ChangeMembers { group, join, leave })
}

/// Every call that is about the contact `of` by itself.
fn about(of: &str) -> [ContactCall; 3] {
    [
        contact_call(ContactWork::Change {
            id: id(of),
            wish: Box::default(),
        }),
        contact_call(ContactWork::Delete { id: id(of) }),
        contact_call(ContactWork::Favourite {
            id: id(of),
            is_favourite: true,
        }),
    ]
}

/// Every call that names people of a group.
fn of_group(group: &GroupKey, people: &[Member]) -> [ContactCall; 3] {
    [
        contact_call(ContactWork::RenameGroup {
            group: group.clone(),
            from: "Board".to_owned(),
            to: "The board".to_owned(),
            members: people.to_vec(),
        }),
        contact_call(ContactWork::DeleteGroup {
            group: group.clone(),
            members: people.to_vec(),
        }),
        members(group.clone(), people.to_vec(), Vec::new()),
    ]
}

fn create(groups: Vec<GroupKey>) -> ContactCall {
    contact_call(ContactWork::Create {
        key: key(),
        card: Box::default(),
        groups,
    })
}

fn create_group(people: Vec<Member>) -> ContactCall {
    contact_call(ContactWork::CreateGroup {
        key: key(),
        name: "Board".to_owned(),
        members: people,
    })
}

#[test]
fn a_waiting_call_about_people_gets_their_new_id_wherever_it_has_the_old() {
    let group = GroupKey::Item(id("g"));
    let new = |call: &ContactCall| call.renamed(&id("a"), &id("b"), Some("u"));
    assert_eq!(about("a").each_ref().map(new), about("b"));
    // Somebody else's stay as they are.
    assert_eq!(about("c").each_ref().map(new), about("c"));
    let before = [member("book", "a", None), member("book", "c", None)];
    let after = [member("book", "b", Some("u")), member("book", "c", None)];
    assert_eq!(
        of_group(&group, &before).each_ref().map(new),
        of_group(&group, &after)
    );
    assert_eq!(
        new(&create_group(before.to_vec())),
        create_group(after.to_vec())
    );
    let leaves = |people: &[Member]| members(group.clone(), Vec::new(), people.to_vec());
    assert_eq!(new(&leaves(&before)), leaves(&after));
    assert_eq!(new(&create(vec![group.clone()])), create(vec![group]));
}

#[test]
fn a_waiting_call_finds_somebody_in_the_book_they_are_in_now() {
    let there = |call: &ContactCall| call.in_place(&id("a"), &id("other"));
    let moved = about("a").map(|call| ContactCall {
        place: id("other"),
        ..call
    });
    assert_eq!(about("a").each_ref().map(there), moved);
    assert_eq!(about("c").each_ref().map(there), about("c"));
    // A group stays in its book; only the person in it is looked for elsewhere.
    let group = GroupKey::Item(id("g"));
    let before = [member("book", "a", None), member("book", "c", None)];
    let after = [member("other", "a", None), member("book", "c", None)];
    assert_eq!(
        of_group(&group, &before).each_ref().map(there),
        of_group(&group, &after)
    );
    assert_eq!(
        there(&create_group(before.to_vec())),
        create_group(after.to_vec())
    );
    assert_eq!(there(&create(Vec::new())), create(Vec::new()));
}

#[test]
fn a_waiting_call_follows_a_group_to_its_new_key() {
    let [old, new, else_] =
        ["Board", "The board", "Family"].map(|name| GroupKey::Name(name.into()));
    let now = |call: &ContactCall| call.regrouped(&old, &new);
    let people = [member("book", "a", None)];
    assert_eq!(
        of_group(&old, &people).each_ref().map(now),
        of_group(&new, &people)
    );
    assert_eq!(
        now(&create(vec![else_.clone(), old.clone()])),
        create(vec![else_.clone(), new.clone()])
    );
    for other in of_group(&else_, &people).into_iter().chain(about("a")) {
        assert_eq!(now(&other), other);
    }
}

#[test]
fn of_somebody_who_was_never_made_nothing_is_left() {
    let left = |call: &ContactCall| call.without(&id("a"));
    let group = GroupKey::Item(id("g"));
    assert_eq!(about("a").each_ref().map(left), [None, None, None]);
    assert_eq!(about("c").each_ref().map(left), about("c").map(Some));
    let [a, c] = ["a", "c"].map(|name| member("book", name, None));
    assert_eq!(
        of_group(&group, &[a.clone(), c.clone()])
            .each_ref()
            .map(left),
        of_group(&group, std::slice::from_ref(&c)).map(Some)
    );
    // With nobody left a group is still renamed, deleted or made; only a change of who is in it is nothing any more.
    let [rename, delete, _] = of_group(&group, &[]).map(Some);
    assert_eq!(
        of_group(&group, std::slice::from_ref(&a))
            .each_ref()
            .map(left),
        [rename, delete, None]
    );
    assert_eq!(
        left(&create_group(vec![a.clone()])),
        Some(create_group(Vec::new()))
    );
    assert_eq!(
        left(&members(group.clone(), vec![a], vec![c.clone()])),
        Some(members(group, Vec::new(), vec![c]))
    );
}

#[test]
fn of_a_group_that_was_never_made_only_its_people_are_left() {
    let [gone, other] = ["g", "h"].map(|group| GroupKey::Item(id(group)));
    let left = |call: &ContactCall| call.without_group(&gone);
    assert_eq!(
        left(&create(vec![gone.clone(), other.clone()])),
        Some(create(vec![other.clone()]))
    );
    assert_eq!(
        of_group(&gone, &[]).each_ref().map(left),
        [None, None, None]
    );
    assert_eq!(
        of_group(&other, &[]).each_ref().map(left),
        of_group(&other, &[]).map(Some)
    );
    assert_eq!(about("a").each_ref().map(left), about("a").map(Some));
}

#[test]
fn only_a_call_that_makes_something_has_a_key() {
    assert_eq!(create(Vec::new()).key(), Some(&key()));
    assert_eq!(create_group(Vec::new()).key(), Some(&key()));
    for call in about("a")
        .into_iter()
        .chain(of_group(&GroupKey::Item(id("g")), &[]))
    {
        assert_eq!(call.key(), None);
    }
}

#[test]
fn an_event_shows_that_it_has_files_as_soon_as_one_is_on_its_way() {
    let wish = |add, remove| EventWish {
        files: Some(crate::FilesWish {
            add,
            remove,
            ..crate::FilesWish::default()
        }),
        ..EventWish::default()
    };
    let file = crate::NewEventFile {
        copy: "file-1".to_owned(),
        name: "Plan.pdf".to_owned(),
        size: 7,
        sha256: [0; 32],
    };
    let bare = event(EventWish::default());
    assert!(!bare.has_files);
    let filed = bare.with(&wish(vec![file], Vec::new()), &[]);
    assert!(filed.has_files);
    // Whether that was the last one, nobody here knows.
    assert!(filed.with(&wish(Vec::new(), vec![id("f")]), &[]).has_files);
    assert!(!bare.with(&wish(Vec::new(), vec![id("f")]), &[]).has_files);
}

/// A meeting takes what its series said and will say otherwise, field by field, and keeps what is its own.
#[test]
fn a_meeting_that_differs_takes_from_its_series_what_it_had_from_it() {
    let series = event(EventWish {
        title: Some("Stand-up".to_owned()),
        place: Some("Room 4".to_owned()),
        description: Some(Description::Plain("Bring it".to_owned())),
        reminder: Some(Some(10)),
        ..EventWish::default()
    });
    let wish = EventWish {
        title: Some("Daily".to_owned()),
        place: Some("Room 5".to_owned()),
        description: Some(Description::Plain("Bring nothing".to_owned())),
        reminder: Some(Some(30)),
        show_as: Some(ShowAs::Free),
        privacy: Some(Privacy::Private),
        categories: Some(vec![CategoryName::new("Red").unwrap()]),
        time: Some(hour(14, &Clock::Utc)),
        ..EventWish::default()
    };
    let moved = EventRecord {
        time: hour(11, &Clock::Utc),
        ..series.clone()
    };
    let now = moved.with_series_wish(&series, &wish, &[]);
    let whole = series.with(&wish, &[]);
    assert_eq!(now.time, moved.time, "its time is its own");
    assert_eq!(
        now,
        EventRecord {
            time: moved.time.clone(),
            moments: moved.moments,
            ..whole
        }
    );
    // Twice is once.
    let again = now.with_series_wish(&series, &wish, &[]);
    assert_eq!(again, now);

    let own = moved.with(
        &EventWish {
            title: Some("Long stand-up".to_owned()),
            place: Some("Garden".to_owned()),
            description: Some(Description::Plain("Bring all".to_owned())),
            reminder: Some(None),
            show_as: Some(ShowAs::Tentative),
            privacy: Some(Privacy::Confidential),
            categories: Some(vec![CategoryName::new("Blue").unwrap()]),
            ..EventWish::default()
        },
        &[],
    );
    assert_eq!(own.with_series_wish(&series, &wish, &[]), own);
    // Words nobody read are not known to be the same.
    let unread = EventRecord {
        description: None,
        ..series.clone()
    };
    let now = unread.with_series_wish(&unread, &wish, &[]);
    assert_eq!(now.description, None);
}

/// A link that is asked for is no wish for a meeting that has none, and one that goes takes along only itself.
#[test]
fn a_meeting_keeps_a_link_of_its_own() {
    let link = |url: &str| Online::Link {
        url: url.to_owned(),
        service: None,
    };
    let meeting = |online: Online| EventRecord {
        online,
        ..event(EventWish::default())
    };
    let wish = |online| EventWish {
        online: Some(online),
        ..EventWish::default()
    };
    let (ours, own) = (
        link("https://a.example.com/"),
        link("https://b.example.com/"),
    );
    let after = |event: &Online, is_wished| {
        let event = meeting(event.clone());
        event
            .with_series_wish(&meeting(ours.clone()), &wish(is_wished), &[])
            .online
    };
    assert_eq!(after(&ours, false), Online::No);
    assert_eq!(after(&own, false), own);
    let none = meeting(Online::No);
    let now = none.with_series_wish(&none, &wish(true), &[]);
    assert_eq!(now.online, Online::No);
}

#[test]
fn of_the_people_only_the_difference_goes_into_a_meeting() {
    use AttendeeKind::{Optional, Required};
    let (needed, asked) = (Some(Required), Some(Optional));
    for (was, is, will, expected) in [
        // Who joins, who leaves, and who is needed otherwise.
        (None, None, needed, needed),
        (needed, needed, None, None),
        (needed, needed, asked, asked),
        // What is this meeting's own stays.
        (needed, asked, needed, asked),
        (None, asked, None, asked),
        (None, asked, needed, asked),
        // Who was taken out of this one stays out.
        (needed, None, needed, None),
        (needed, None, None, None),
    ] {
        assert_eq!(
            carried_kind(was, is, will),
            expected,
            "{was:?} {is:?} {will:?}"
        );
    }

    let people = |names: &[(&str, AttendeeKind)]| EventWish {
        people: Some(
            names
                .iter()
                .map(|(name, kind)| guest(name, *kind))
                .collect(),
        ),
        ..EventWish::default()
    };
    let mut series = event(people(&[
        ("me", Required),
        ("ben", Required),
        ("ann", Required),
    ]));
    series.organizer = Some(series.people[0].who.clone());
    let mut one = series.with(
        &people(&[("ann", Required), ("ben", Required), ("sam", Optional)]),
        &[],
    );
    one.people[1].answer = Answer::Accepted;
    let wish = people(&[("ann", Optional), ("cem", Required)]);
    let now = one.with_series_wish(&series, &wish, &[]);
    let names: Vec<_> = now
        .people
        .iter()
        .map(|one| (one.who.name.as_str(), one.kind, one.answer))
        .collect();
    assert_eq!(
        names,
        [
            ("me", Required, Answer::None),
            ("ann", Optional, Answer::Accepted),
            ("sam", Optional, Answer::None),
            ("cem", Required, Answer::None),
        ],
        "who holds it stays, and an answer does too"
    );
    assert_eq!(now.with_series_wish(&series, &wish, &[]), now);
}
