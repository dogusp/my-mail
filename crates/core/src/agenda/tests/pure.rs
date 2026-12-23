//! Days, countdowns, the card and the details, at any time and in any time zone.

use my_mail_model::{AccountId, ClaimedAddress, Day, DisplayName, Mailbox};
use my_mail_store::{
    CalendarAnswer, CalendarEntry, CalendarFacts, CalendarPerson, CalendarTime, KeptAgenda,
};
use proptest::prelude::*;

use super::super::card::card;
use super::super::days::{
    Here, Item, MAX_OVERLAPS, Span, countdown, days, details, items, next_change,
};
use super::super::view::{
    AgendaRow, CardContent, Countdown, EventKey, MonthDay, Phase, RepeatPattern, Repeats,
};
use super::super::{MeetingService, map};
use super::*;

const TEAMS: &str = "https://teams.microsoft.com/meet/1";

fn account(n: u8) -> AccountId {
    format!("00000000-0000-4000-8000-0000000000{n:02}")
        .parse()
        .unwrap()
}

fn event(title: &str, time: CalendarTime) -> CalendarEntry {
    CalendarEntry {
        server_id: format!("id-{title}").replace(' ', "-").parse().unwrap(),
        series: None,
        uid: None,
        title: title.to_owned(),
        time,
        location: String::new(),
        join_link: None,
        web_link: None,
        preview: String::new(),
        organiser: None,
        people: Vec::new(),
        answer: CalendarAnswer::Accepted,
        facts: CalendarFacts {
            busy: true,
            ..CalendarFacts::default()
        },
    }
}

/// From one local time to another, on the day of the tests unless the day is given.
fn meeting(title: &str, start: &str, end: &str) -> CalendarEntry {
    let at = |time: &str| {
        if time.contains('T') {
            local(&berlin(), time)
        } else {
            local(&berlin(), &format!("2026-12-22T{time}"))
        }
    };
    event(
        title,
        CalendarTime::Timed {
            start: at(start),
            end: at(end),
        },
    )
}

fn whole_days(title: &str, first: (u16, u8, u8), days: i32) -> CalendarEntry {
    let first = Day::new(first.0, first.1, first.2).unwrap();
    event(
        title,
        CalendarTime::AllDay {
            first,
            until: first.plus(days),
        },
    )
}

fn agenda(n: u8, entries: Vec<CalendarEntry>) -> KeptAgenda {
    let zero = Timestamp::from_unix_millis(0);
    KeptAgenda {
        account: account(n),
        from: zero,
        until: zero,
        read_at: zero,
        entries,
    }
}

fn of(entries: Vec<CalendarEntry>) -> Vec<Item> {
    items(&[agenda(1, entries)])
}

fn titles(rows: &[AgendaRow]) -> Vec<&str> {
    rows.iter().map(|row| row.title.as_str()).collect()
}

/// The card at a local time of 2026-12-22.
fn card_at(items: &[Item], time: &str) -> CardContent {
    let zone = berlin();
    let now = local(&zone, &format!("2026-12-22T{time}"));
    card(items, &Here::new(now, &zone)).0
}

/// What the card says, in short.
fn says(content: &CardContent) -> String {
    match content {
        CardContent::Meeting(meeting) => {
            let overlaps = meeting.overlaps.as_deref().unwrap_or("-");
            format!("{} {:?} {overlaps}", meeting.title, meeting.countdown)
        }
        CardContent::AllDay { title, more, .. } => format!("all day {title} +{more}"),
        CardContent::NothingToday { tomorrow } => {
            let first = tomorrow
                .as_ref()
                .map(|first| (&first.title, first.countdown));
            format!("nothing today {first:?}")
        }
        other => format!("{other:?}"),
    }
}

#[test]
fn a_day_has_what_lasts_all_day_and_the_rest_in_order() {
    let zone = berlin();
    let mut call = meeting("Call", "10:00", "11:00");
    call.join_link = Some(TEAMS.to_owned());
    call.location = "Microsoft Teams Meeting".to_owned();
    let mut review = meeting("Review", "10:30", "11:30");
    review.join_link = Some(TEAMS.to_owned());
    review.location = "Room 4".to_owned();
    let mut free = meeting("Reminder", "10:45", "11:15");
    free.facts.busy = false;
    let items = of(vec![
        review,
        call,
        free,
        meeting("Stand-up", "09:00", "09:15"),
        whole_days("Release week", (2026, 12, 21), 5),
        meeting("Thursday", "2026-12-24T08:00", "2026-12-24T09:00"),
        meeting("Too far", "2026-12-30T08:00", "2026-12-30T09:00"),
        meeting("Yesterday", "2026-12-21T08:00", "2026-12-21T09:00"),
    ]);
    let here = Here::new(local(&zone, "2026-12-22T10:15"), &zone);
    let found = days(&items, &here);
    // Friday has only what lasts all day; the weekend after it nothing.
    let ahead: Vec<u8> = found.shown.iter().map(|day| day.ahead).collect();
    assert_eq!(ahead, [0, 1, 2, 3]);
    let today = &found.shown[0];
    assert_eq!(titles(&today.all_day), ["Release week"]);
    assert!(today.all_day[0].from_earlier && today.all_day[0].goes_on);
    assert_eq!(
        titles(&today.timed),
        ["Stand-up", "Call", "Review", "Reminder"]
    );
    let phases: Vec<Phase> = today.timed.iter().map(|row| row.phase).collect();
    assert_eq!(
        phases,
        [Phase::Past, Phase::Now, Phase::Ahead, Phase::Ahead]
    );
    assert_eq!((found.begun, found.meetings_today), (2, 3));
    // Overlaps are said on both; what is shown as free takes no time.
    assert_eq!(today.timed[1].overlaps, ["Review"]);
    assert_eq!(today.timed[2].overlaps, ["Call"]);
    assert_eq!(today.timed[3].overlaps, [""; 0]);
    // "Join" from a quarter of an hour before; a place that is only "online" is no room.
    assert!(today.timed[1].join && today.timed[2].join);
    assert!(!today.timed[0].join);
    assert_eq!(today.timed[1].place.room, "");
    assert_eq!(today.timed[1].place.online, Some(MeetingService::Teams));
    assert_eq!(today.timed[2].place.room, "Room 4");
    let upcoming = found.upcoming.unwrap();
    assert_eq!(
        (upcoming.id.event.as_str(), upcoming.ahead),
        ("id-Review", 0)
    );
    assert_eq!(titles(&found.shown[2].timed), ["Thursday"]);
    let shown = format!("{:?}", found.shown);
    assert!(
        !shown.contains("\"Review\"") && !shown.contains("Room 4"),
        "{shown}"
    );
}

#[test]
fn joining_begins_and_ends_on_time() {
    let zone = berlin();
    let mut call = meeting("Call", "10:00", "11:00");
    call.join_link = Some(TEAMS.to_owned());
    let mut elsewhere = call.clone();
    elsewhere.join_link = Some("https://meet.example.com/1".to_owned());
    for (time, join) in [
        ("09:44:59", false),
        ("09:45:00", true),
        ("10:59:59", true),
        ("11:00:00", false),
    ] {
        let now = local(&zone, &format!("2026-12-22T{time}"));
        let here = Here::new(now, &zone);
        let row =
            |entry: &CalendarEntry| days(&of(vec![entry.clone()]), &here).shown[0].timed[0].join;
        assert_eq!(row(&call), join, "{time}");
        assert!(
            !row(&elsewhere),
            "an address that is not known is never joined"
        );
    }
}

#[test]
fn an_empty_today_is_still_there_with_the_next_meeting() {
    let zone = berlin();
    let items = of(vec![meeting("A", "2026-12-23T09:30", "2026-12-23T10:00")]);
    let here = Here::new(local(&zone, "2026-12-22T10:00"), &zone);
    let found = days(&items, &here);
    assert_eq!(found.shown.len(), 2);
    assert!(found.shown[0].timed.is_empty() && found.shown[0].all_day.is_empty());
    assert_eq!(found.upcoming.unwrap().ahead, 1);
    let nothing = days(&[], &here);
    assert_eq!((nothing.shown.len(), nothing.upcoming), (1, None));
}

#[test]
fn a_meeting_over_days_is_on_each_of_them() {
    let zone = berlin();
    let items = of(vec![meeting("Trip", "22:00", "2026-12-24T03:00")]);
    let here = Here::new(local(&zone, "2026-12-22T23:00"), &zone);
    let found = days(&items, &here);
    let flags = |row: &AgendaRow| (row.from_earlier, row.goes_on, row.phase);
    assert_eq!(flags(&found.shown[0].timed[0]), (false, true, Phase::Now));
    assert_eq!(flags(&found.shown[1].all_day[0]), (true, true, Phase::Now));
    assert_eq!(flags(&found.shown[2].timed[0]), (true, false, Phase::Now));
    // Until midnight belongs to one day only, and a moment to the day it is on.
    let items = of(vec![
        meeting("Late", "23:00", "2026-12-23T00:00"),
        meeting("Moment", "2026-12-23T00:00", "2026-12-23T00:00"),
    ]);
    let found = days(&items, &here);
    assert_eq!(titles(&found.shown[0].timed), ["Late"]);
    assert!(!found.shown[0].timed[0].goes_on);
    assert_eq!(titles(&found.shown[1].timed), ["Moment"]);
}

#[test]
fn days_have_23_and_25_hours_when_the_clocks_change() {
    let zone = berlin();
    for (day, hours) in [
        ((2026, 3, 29), 23),
        ((2026, 10, 25), 25),
        ((2026, 12, 22), 24),
    ] {
        let day = Day::new(day.0, day.1, day.2).unwrap();
        let now = local(&zone, &format!("{day}T12:00"));
        let here = Here::new(now, &zone);
        assert_eq!(here.today(), day);
        let length = here.start_of(day.plus(1)).unix_millis() - here.start_of(day).unix_millis();
        assert_eq!(length, hours * 3_600_000);
        // The whole day, whatever its length, is a day.
        let whole = event(
            "Whole",
            CalendarTime::Timed {
                start: here.start_of(day),
                end: here.start_of(day.plus(1)),
            },
        );
        let (year, month, of_month) = day.date();
        let found = days(
            &of(vec![
                whole,
                whole_days("All day", (year, month, of_month), 1),
            ]),
            &here,
        );
        assert_eq!(found.shown.len(), 1);
        assert_eq!(found.shown[0].all_day.len(), 2);
        assert!(!found.shown[0].all_day[0].goes_on);
    }
}

#[test]
fn a_day_can_begin_at_one() {
    // The clocks go from midnight to one o'clock on the last Sunday of March.
    let zone = TimeZone::posix("AAA0BBB,M3.5.0/0,M10.5.0/0").unwrap();
    let day = Day::new(2026, 3, 29).unwrap();
    let here = Here::new(local(&zone, "2026-03-28T23:30"), &zone);
    assert_eq!(here.start_of(day), local(&zone, "2026-03-29T01:00"));
    let next = next_change(&[], [], &here);
    assert_eq!(Here::new(next, &zone).today(), day);
}

#[test]
fn another_time_zone_moves_meetings_and_not_whole_days() {
    let items = of(vec![
        meeting("Late", "20:00", "21:00"),
        whole_days("Holiday", (2026, 12, 23), 1),
    ]);
    let now = local(&berlin(), "2026-12-22T12:00");
    let berlin = berlin();
    let found = days(&items, &Here::new(now, &berlin));
    assert_eq!(titles(&found.shown[0].timed), ["Late"]);
    assert_eq!(titles(&found.shown[1].all_day), ["Holiday"]);
    let tokyo = tokyo();
    let found = days(&items, &Here::new(now, &tokyo));
    assert_eq!(found.shown[0].timed.len(), 0);
    assert_eq!(titles(&found.shown[1].timed), ["Late"]);
    assert_eq!(titles(&found.shown[1].all_day), ["Holiday"]);
}

#[test]
fn a_clock_beyond_all_calendars_still_shows_something() {
    let zone = TimeZone::UTC;
    for now in [i64::MIN, i64::MAX, 253_402_300_800_000] {
        let here = Here::new(Timestamp::from_unix_millis(now), &zone);
        assert_eq!(
            days(&of(vec![meeting("A", "10:00", "11:00")]), &here)
                .shown
                .len(),
            1
        );
        let _ = next_change(&[], [], &here);
    }
}

#[test]
fn cancelled_and_declined_ones_are_not_shown_and_shared_ones_once() {
    use CalendarAnswer::{Accepted, None, Organiser, Tentative};
    let mut cancelled = meeting("Cancelled", "10:00", "11:00");
    cancelled.facts.cancelled = true;
    let mut declined = meeting("Declined", "10:00", "11:00");
    declined.answer = CalendarAnswer::Declined;
    assert_eq!(of(vec![cancelled, declined]).len(), 0);

    let shared = |answer, start| {
        let mut entry = meeting("Shared", start, "11:00");
        entry.uid = Some("uid".to_owned());
        entry.answer = answer;
        entry
    };
    for (first, second, winner) in [
        (None, None, 1),
        (None, Accepted, 2),
        (Accepted, Tentative, 1),
        (Tentative, Organiser, 2),
        // An answer in one account is not the other's: what is declined in one still stands.
        (CalendarAnswer::Declined, None, 2),
    ] {
        let both = items(&[
            agenda(1, vec![shared(first, "10:00")]),
            agenda(2, vec![shared(second, "10:00")]),
        ]);
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].id.account, account(winner));
    }
    // Other meetings of the series, and copies in one calendar, are meetings of their own.
    let both = items(&[
        agenda(1, vec![shared(None, "10:00"), shared(None, "10:00")]),
        agenda(2, vec![shared(None, "10:30")]),
    ]);
    assert_eq!(both.len(), 3);
}

#[test]
fn a_row_names_only_the_first_overlaps() {
    let zone = berlin();
    let many = (0..6)
        .map(|n| meeting(&format!("M{n}"), "10:00", "11:00"))
        .collect();
    let here = Here::new(local(&zone, "2026-12-22T08:00"), &zone);
    let found = days(&of(many), &here);
    assert_eq!(found.shown[0].timed[0].overlaps.len(), MAX_OVERLAPS);
}

#[test]
fn time_is_counted_in_begun_minutes_under_an_hour() {
    let zone = berlin();
    let span = Span {
        start: local(&zone, "2026-12-22T10:00"),
        end: local(&zone, "2026-12-22T12:00"),
    };
    for (time, expected) in [
        ("09:00:00", Countdown::StartsAt),
        ("09:00:59.999", Countdown::StartsAt),
        ("09:01:00", Countdown::StartsIn(59)),
        ("09:48:00", Countdown::StartsIn(12)),
        ("09:59:59.999", Countdown::StartsIn(1)),
        ("10:00:00", Countdown::EndsAt),
        ("11:51:00.001", Countdown::EndsIn(9)),
        ("11:59:59", Countdown::EndsIn(1)),
        ("12:00:00", Countdown::Over),
    ] {
        let now = local(&zone, &format!("2026-12-22T{time}"));
        assert_eq!(countdown(span, now), expected, "{time}");
    }
}

#[test]
fn the_card_goes_through_the_day() {
    let items = of(vec![
        meeting("Stand-up", "09:30", "10:00"),
        meeting("Planning", "11:00", "12:30"),
        meeting("Supplier", "12:00", "13:00"),
        meeting("Night", "2026-12-23T00:20", "2026-12-23T01:00"),
    ]);
    for (time, expected) in [
        ("08:00", "Stand-up StartsAt -"),
        ("09:18", "Stand-up StartsIn(12) -"),
        ("09:51", "Stand-up EndsIn(9) -"),
        ("10:00", "Planning StartsAt Supplier"),
        ("11:30", "Planning EndsAt Supplier"),
        // It stays until it ends, also while the next one is about to begin.
        ("11:55", "Planning EndsIn(35) Supplier"),
        ("12:15", "Supplier EndsIn(45) Planning"),
        ("12:45", "Supplier EndsIn(15) -"),
        ("13:00", "NothingElseToday"),
        // Under an hour away counts, midnight or not.
        ("23:21", "Night StartsIn(59) -"),
    ] {
        assert_eq!(says(&card_at(&items, time)), expected, "{time}");
    }
}

#[test]
fn a_long_running_meeting_does_not_hide_the_one_that_began_later() {
    let items = of(vec![
        meeting("Focus time", "08:00", "17:00"),
        meeting("Call", "10:00", "10:30"),
    ]);
    assert_eq!(says(&card_at(&items, "09:50")), "Focus time EndsAt Call");
    assert_eq!(
        says(&card_at(&items, "10:10")),
        "Call EndsIn(20) Focus time"
    );
    assert_eq!(says(&card_at(&items, "10:30")), "Focus time EndsAt -");
}

#[test]
fn a_day_without_meetings_says_what_there_is() {
    let tomorrow = || meeting("Budget check", "2026-12-23T09:30", "2026-12-23T10:00");
    let later = meeting("Later", "2026-12-24T09:30", "2026-12-24T10:00");
    assert_eq!(
        says(&card_at(&of(vec![tomorrow(), later.clone()]), "10:00")),
        "nothing today Some((\"Budget check\", StartsAt))"
    );
    assert_eq!(
        says(&card_at(&of(vec![later]), "10:00")),
        "nothing today None"
    );
    let mut free = meeting("Free", "10:00", "11:00");
    free.facts.busy = false;
    assert_eq!(
        says(&card_at(&of(vec![free]), "10:10")),
        "nothing today None"
    );
    let release = of(vec![
        whole_days("Release week", (2026, 12, 21), 5),
        whole_days("Birthday", (2026, 12, 22), 1),
        meeting("Morning", "09:00", "10:00"),
        tomorrow(),
    ]);
    assert_eq!(says(&card_at(&release, "08:00")), "Morning StartsAt -");
    assert_eq!(says(&card_at(&release, "10:00")), "all day Release week +1");
}

fn person(name: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(&format!("{name}@example.com")),
    }
}

#[test]
fn details_say_who_comes_and_what_is_not_known() {
    use CalendarAnswer::{Accepted, None as NoAnswer, Organiser};
    let invited = |name: &str, answer| CalendarPerson {
        mailbox: person(name),
        answer,
        optional: name == "lena",
    };
    let mut entry = meeting("Review", "10:00", "11:00");
    entry.organiser = Some(person("mara"));
    entry.people = vec![
        invited("jonas", CalendarAnswer::None),
        invited("mara", CalendarAnswer::None),
        invited("me", CalendarAnswer::None),
        invited("lena", CalendarAnswer::None),
    ];
    entry.join_link = Some(TEAMS.to_owned());
    let own = "ME@example.com".parse().unwrap();
    let id = || EventKey {
        account: account(1),
        event: "x".parse().unwrap(),
    };
    let now = local(&berlin(), "2026-12-22T09:50");
    let show = |entry: &CalendarEntry| details(id(), entry, Some(&own), Repeats::No, now);
    let who = |entry: &CalendarEntry| -> Vec<(String, bool, Option<CalendarAnswer>)> {
        show(entry)
            .people
            .iter()
            .map(|person| (person.mailbox.label().to_owned(), person.you, person.answer))
            .collect()
    };
    let row = |name: &str, you, answer| (name.to_owned(), you, answer);
    // Nobody else's answer is known: that is not "no answer yet".
    assert_eq!(
        who(&entry),
        [
            row("mara", false, Some(Organiser)),
            row("me", true, Some(Accepted)),
            row("jonas", false, None),
            row("lena", false, None),
        ]
    );
    entry.people[3].answer = Accepted;
    assert_eq!(
        who(&entry)[2..],
        [
            row("jonas", false, Some(NoAnswer)),
            row("lena", false, Some(Accepted)),
        ]
    );
    assert!(show(&entry).people[3].optional);
    let shown = show(&entry);
    assert_eq!(shown.countdown, Some(Countdown::StartsIn(10)));
    assert_eq!(shown.join_link.unwrap().0, TEAMS);
    assert!(!format!("{:?}", show(&entry)).contains("mara"));

    // The user's own meeting knows all answers; an appointment has nobody.
    entry.people[3].answer = NoAnswer;
    entry.organiser = Some(person("me"));
    entry.answer = Organiser;
    assert_eq!(who(&entry)[0], row("me", true, Some(Organiser)));
    assert_eq!(who(&entry)[1], row("jonas", false, Some(NoAnswer)));
    entry.people.clear();
    assert_eq!(who(&entry), []);
    // People are left out where the organiser hid them.
    entry.answer = Accepted;
    entry.organiser = Some(person("mara"));
    assert_eq!(who(&entry), [row("mara", false, Some(Organiser))]);
    let all_day = whole_days("Holiday", (2026, 12, 22), 1);
    assert_eq!(show(&all_day).countdown, None);
}

#[test]
fn how_a_series_repeats_is_read_and_kept() {
    use my_mail_graph::{RecurrencePattern as Pattern, WeekOfMonth, Weekday};
    let days = vec![Weekday::Sunday, Weekday::Friday, Weekday::Monday];
    let on = |week| MonthDay::Weekday {
        week,
        days: vec![0, 4, 6],
    };
    let weeks = [
        (WeekOfMonth::First, 1),
        (WeekOfMonth::Second, 2),
        (WeekOfMonth::Third, 3),
        (WeekOfMonth::Fourth, 4),
        (WeekOfMonth::Last, 5),
    ];
    let mut cases = vec![
        (Pattern::Daily, RepeatPattern::Daily { every: 2 }),
        (
            Pattern::Weekly { days: days.clone() },
            RepeatPattern::Weekly {
                every: 2,
                days: vec![0, 4, 6],
            },
        ),
        (
            Pattern::MonthlyOnDay { day: 31 },
            RepeatPattern::Monthly {
                every: 2,
                on: MonthDay::Number(31),
            },
        ),
        (
            Pattern::YearlyOnDay { month: 12, day: 22 },
            RepeatPattern::Yearly {
                every: 2,
                month: 12,
                on: MonthDay::Number(22),
            },
        ),
    ];
    for (week, number) in weeks {
        cases.push((
            Pattern::MonthlyOnWeekday {
                week,
                days: days.clone(),
            },
            RepeatPattern::Monthly {
                every: 2,
                on: on(number),
            },
        ));
        cases.push((
            Pattern::YearlyOnWeekday {
                month: 3,
                week,
                days: days.clone(),
            },
            RepeatPattern::Yearly {
                every: 2,
                month: 3,
                on: on(number),
            },
        ));
    }
    for (graph, expected) in cases {
        let read = map::repeats(&graph, 2);
        assert_eq!(read, expected);
        let text = serde_json::to_string(&read).unwrap();
        assert_eq!(serde_json::from_str::<RepeatPattern>(&text).unwrap(), read);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Between now and the time it says, nothing the agenda or the card shows changes by itself.
    #[test]
    fn nothing_changes_before_the_time_it_says(
        meetings in proptest::collection::vec((0_i64..2_880, 0_i64..400, any::<[bool; 3]>()), 0..7),
        now in 0_i64..2_880 * 60_000,
        part in 0.0_f64..1.0,
    ) {
        let zone = berlin();
        let base = local(&zone, "2026-12-21T12:00").unix_millis();
        let at = |minutes: i64| Timestamp::from_unix_millis(base + minutes * 60_000);
        let entries = meetings
            .iter()
            .enumerate()
            .map(|(n, (start, length, on))| {
                let time = CalendarTime::Timed { start: at(*start), end: at(start + length) };
                let mut entry = event(&n.to_string(), time);
                entry.facts.busy = on[0] || on[1];
                entry.join_link = on[2].then(|| TEAMS.to_owned());
                entry
            })
            .collect();
        let items = of(entries);
        let look = |now: i64| {
            let here = Here::new(Timestamp::from_unix_millis(now), &zone);
            let found = days(&items, &here);
            let (card, counted) = card(&items, &here);
            let next = next_change(&items, counted, &here).unix_millis();
            let shown = (found.shown, found.begun, found.meetings_today, found.upcoming, card);
            (shown, next)
        };
        let now = base + now;
        let (shown, next) = look(now);
        prop_assert!(next > now);
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let between = now + ((next - 1 - now) as f64 * part) as i64;
        for later in [between, next - 1] {
            prop_assert_eq!(&look(later).0, &shown);
        }
    }
}
