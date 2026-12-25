//! The card and the reminders: pure, from events as the store gives them, at any time.

use std::collections::HashSet;

use my_mail_model::{AccountId, Answer, OccurrenceTime, RemoteId, ShowAs, Timestamp};
use my_mail_provider::calendar::{DueReminder, DueReminders};
use my_mail_store::{EventName, ViewRow};
use proptest::prelude::*;

use super::super::ahead::{
    Card, CardContent, Coming, Mark, Marks, Reminding, Ring, SnoozeBy, ToMark, card, next_change,
    once, reminds, ringing, until,
};
use super::super::days::tests::day;
use super::super::shown::{Here, Listed, stored_row};
use super::super::*;
use super::local;
use super::shown::{calendar, here, row, timed};
use crate::agenda::{Countdown, Phase};

const MINUTE: i64 = 60_000;

/// An event of the first account's main calendar, with this number and title.
fn event(number: i64, title: &str, time: OccurrenceTime) -> Coming {
    changed(number, title, time, |_| {})
}

fn changed(
    number: i64,
    title: &str,
    time: OccurrenceTime,
    change: impl FnOnce(&mut ViewRow),
) -> Coming {
    let account = "00000000-0000-4000-8000-000000000001".parse().unwrap();
    let (listed, _) = Listed::of(&[calendar(1, account, None)]);
    let mut stored = row(number, time);
    stored.title = my_mail_model::Subject::new(title);
    (stored.signs.is_own, stored.reminder) = (false, Some(15));
    change(&mut stored);
    let shown = stored_row(&stored, &[], &listed, &here("2026-12-22T00:00")).unwrap();
    let name = EventName {
        uid: None,
        remote: Some(remote(number)),
        calendar: None,
        is_series: false,
        reminders: Vec::new(),
    };
    Coming::stored(&stored, shown, Some(&name), true, true)
}

fn remote(number: i64) -> RemoteId {
    format!("event-{number}").parse().unwrap()
}

/// From one local time to another, on the day of the tests unless the day is given.
fn on(from: &str, until: &str) -> OccurrenceTime {
    let full = |time: &str| {
        if time.contains('T') {
            time.to_owned()
        } else {
            format!("2026-12-22T{time}")
        }
    };
    timed(&full(from), &full(until))
}

fn meeting(number: i64, title: &str, from: &str, until: &str) -> Coming {
    event(number, title, on(from, until))
}

fn whole_days(number: i64, title: &str, first: u8, days: i32) -> Coming {
    let first = day(2026, 12, first);
    event(
        number,
        title,
        OccurrenceTime::AllDay(first, first.plus(days)),
    )
}

fn at(time: &str) -> Here {
    here(&format!("2026-12-22T{time}"))
}

/// What the card says at a time, in short.
fn says(events: &[Coming], time: &str) -> String {
    match card(events, &at(time)).0 {
        CardContent::Meeting(meeting) => {
            let overlaps = meeting.overlaps.as_deref().unwrap_or("-");
            format!("{} {:?} {overlaps}", meeting.title, meeting.countdown)
        }
        CardContent::AllDay { title, more, .. } => format!("all day {title} +{more}"),
        CardContent::NothingToday { tomorrow } => {
            let first = tomorrow.map(|first| (first.title, first.countdown));
            format!("nothing today {first:?}")
        }
        other => format!("{other:?}"),
    }
}

#[test]
fn the_card_goes_through_the_day() {
    let events = [
        meeting(1, "Stand-up", "09:30", "10:00"),
        meeting(2, "Planning", "11:00", "12:30"),
        meeting(3, "Supplier", "12:00", "13:00"),
        meeting(4, "Night", "2026-12-23T00:20", "2026-12-23T01:00"),
    ];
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
        assert_eq!(says(&events, time), expected, "{time}");
    }
}

#[test]
fn a_long_running_meeting_does_not_hide_the_one_that_began_later() {
    let events = [
        meeting(1, "Focus time", "08:00", "17:00"),
        meeting(2, "Call", "10:00", "10:30"),
    ];
    assert_eq!(says(&events, "09:50"), "Focus time EndsAt Call");
    assert_eq!(says(&events, "10:10"), "Call EndsIn(20) Focus time");
    assert_eq!(says(&events, "10:30"), "Focus time EndsAt -");
}

#[test]
fn a_day_without_meetings_says_what_there_is() {
    let tomorrow = meeting(1, "Budget", "2026-12-23T09:30", "2026-12-23T10:00");
    let later = meeting(2, "Later", "2026-12-24T09:30", "2026-12-24T10:00");
    assert_eq!(
        says(&[tomorrow.clone(), later.clone()], "10:00"),
        "nothing today Some((\"Budget\", StartsAt))"
    );
    assert_eq!(says(&[later], "10:00"), "nothing today None");
    let free = changed(3, "Free", on("10:00", "11:00"), |row| {
        row.show_as = ShowAs::Free;
    });
    assert_eq!(says(&[free], "10:10"), "nothing today None");
    let release = [
        whole_days(4, "Release week", 21, 5),
        whole_days(5, "Birthday", 22, 1),
        meeting(6, "Morning", "09:00", "10:00"),
        tomorrow,
    ];
    assert_eq!(says(&release, "08:00"), "Morning StartsAt -");
    assert_eq!(says(&release, "10:00"), "all day Release week +1");
}

#[test]
fn a_hidden_calendar_is_not_on_the_card_and_still_reminds() {
    let mut hidden = meeting(1, "Walk", "10:00", "11:00");
    hidden.is_on_card = false;
    let events = [hidden];
    assert_eq!(says(&events, "09:00"), "nothing today None");
    let mut bench = Bench::begun(&events, "09:00");
    assert_eq!(bench.rings("09:45"), ["Walk"]);
}

#[test]
fn only_the_users_own_calendars_remind() {
    let mut one = calendar(2, AccountId::random(), None);
    assert!(reminds(&one));
    // Whoever has every right in a calendar may still have it from somebody else.
    assert!(one.record.calendar.rights.rename);
    one.record.calendar.is_own = false;
    assert!(!reminds(&one), "shared, or subscribed to");
    one.record.calendar.is_own = true;
    one.is_opened = true;
    assert!(!reminds(&one), "a colleague's");
}

#[test]
fn one_can_join_shortly_before_and_only_with_a_link() {
    let joins = |event: &Coming, time: &str| match card(std::slice::from_ref(event), &at(time)).0 {
        CardContent::Meeting(meeting) => (meeting.is_online, meeting.joins),
        other => panic!("{other:?}"),
    };
    let online = changed(1, "Call", on("10:00", "10:30"), |row| {
        (row.signs.is_online, row.signs.can_join) = (true, true);
    });
    assert_eq!(joins(&online, "09:44"), (true, false));
    assert_eq!(joins(&online, "09:45"), (true, true));
    let pending = changed(1, "Call", on("10:00", "10:30"), |row| {
        row.signs.is_online = true;
    });
    assert_eq!(joins(&pending, "09:50"), (true, false));
}

/// The same meeting in two accounts.
#[test]
fn a_meeting_in_two_accounts_counts_once() {
    let mut first = changed(1, "Mine", on("10:00", "11:00"), |row| {
        row.answer = Some(Answer::None);
        row.reminder = None;
    });
    let mut second = changed(2, "Same", on("10:00", "11:00"), |row| {
        row.answer = Some(Answer::Accepted);
    });
    second.is_on_card = false;
    (first.uid, second.uid) = (Some([7; 32]), Some([7; 32]));
    for all in [
        vec![first.clone(), second.clone()],
        vec![second.clone(), first.clone()],
    ] {
        let one = once(all);
        assert_eq!(one.len(), 1);
        // The one that was answered, and what either of them says of the card and the reminder.
        assert_eq!(one[0].title, "Same");
        assert!(one[0].is_on_card && one[0].reminders == [15]);
        assert!(one[0].is(&first.key) && one[0].is(&second.key));
    }
    // Each time that either of them reminds.
    second.reminders = vec![60, 15];
    let mut third = first.clone();
    third.reminders = vec![30, 15, 5];
    assert_eq!(
        once(vec![third, second.clone()])[0].reminders,
        [60, 30, 15, 5]
    );
    // Another time is another meeting, and what nobody has a name for is itself.
    second.time = on("11:00", "12:00");
    assert_eq!(once(vec![first.clone(), second]).len(), 2);
    first.uid = None;
    assert_eq!(once(vec![first.clone(), first.clone()]).len(), 2);
    first.meaning = Meaning::Cancelled;
    assert!(once(vec![first]).is_empty());
}

/// The reminders of some events, while time goes by.
struct Bench {
    reminding: Reminding,
    events: Vec<Coming>,
    marks: Marks,
}

impl Bench {
    /// my-mail starts at `time`.
    fn begun(events: &[Coming], time: &str) -> Self {
        let mut bench = Self {
            reminding: Reminding::default(),
            events: events.to_vec(),
            marks: Marks::new(),
        };
        assert_eq!(
            bench.look(&at(time), true),
            [],
            "nothing rings at the start"
        );
        bench
    }

    fn look(&mut self, here: &Here, is_wanted: bool) -> Vec<Ring> {
        self.reminding
            .look(&self.events, &self.marks, here, is_wanted)
    }

    fn mark(&mut self, key: &Key, mark: Mark) {
        let Key::Stored { event, occurrence } = key else {
            panic!("{key:?}");
        };
        self.marks.insert((*event, *occurrence), mark);
    }

    /// Marks every copy of one, as the store does.
    fn marks(&mut self, one: &ToMark) {
        for key in &one.names {
            self.mark(key, one.mark);
        }
    }

    /// What begins to ring at a time.
    fn rings(&mut self, time: &str) -> Vec<String> {
        let rang = self.look(&at(time), true);
        let title = |ring: Ring| {
            let mut events = self.events.iter();
            let event = events.find(|event| ring.is_of(event)).unwrap();
            event.title.clone()
        };
        rang.into_iter().map(title).collect()
    }

    /// What is on the card, with its countdown.
    fn shown(&self, time: &str) -> Option<(String, Option<Countdown>)> {
        let shown = self.reminding.shown(&self.events, &at(time))?;
        Some((shown.title, shown.countdown))
    }

    fn ends(&mut self, number: usize, until: Option<Timestamp>) {
        let key = self.events[number].key.clone();
        let done = self.reminding.end(&key, until).unwrap();
        assert_eq!(done.mark.until, until);
        self.marks(&done);
    }

    fn missed(&self, time: &str) -> Vec<(String, Phase)> {
        let missed = self.reminding.missed(&self.events, &at(time));
        missed
            .into_iter()
            .map(|one| (one.title, one.phase))
            .collect()
    }
}

#[test]
fn a_reminder_rings_once_and_stays_until_the_user_is_done() {
    let mut bench = Bench::begun(&[meeting(1, "Stand-up", "10:00", "10:15")], "09:00");
    assert_eq!(bench.rings("09:44"), [] as [String; 0]);
    assert_eq!(bench.rings("09:45"), ["Stand-up"]);
    assert_eq!(bench.rings("09:46"), [] as [String; 0]);
    let says = |minutes| Some(("Stand-up".to_owned(), Some(minutes)));
    assert_eq!(bench.shown("09:46"), says(Countdown::StartsIn(14)));
    assert_eq!(bench.shown("10:06"), says(Countdown::EndsIn(9)));
    bench.ends(0, None);
    assert_eq!(bench.shown("09:47"), None);
    assert_eq!(bench.rings("09:47"), [] as [String; 0]);
    assert!(
        bench
            .reminding
            .end(&bench.events[0].key.clone(), None)
            .is_none()
    );
}

#[test]
fn it_is_over_with_the_event() {
    let mut bench = Bench::begun(&[meeting(1, "Stand-up", "10:00", "10:15")], "09:00");
    bench.rings("09:45");
    assert_eq!(bench.rings("10:15"), [] as [String; 0]);
    assert_eq!(bench.shown("10:15"), None);
    // A thing to remember has no length, and would be over when it rings.
    let mut call = meeting(2, "Call", "15:00", "15:00");
    call.reminders = vec![0];
    let mut bench = Bench::begun(&[call], "09:00");
    assert_eq!(bench.rings("15:00"), ["Call"]);
    assert!(bench.shown("15:01").is_some());
    bench.rings("15:15");
    assert_eq!(bench.shown("15:15"), None);
}

#[test]
fn it_can_be_put_off_as_long_as_that_is_of_use() {
    let event = meeting(1, "Stand-up", "10:00", "10:15");
    let mut bench = Bench::begun(std::slice::from_ref(&event), "09:00");
    bench.rings("09:45");
    let offered = |event: &Coming, time: &str| {
        let mut bench = Bench::begun(std::slice::from_ref(event), "00:00");
        bench.rings(time);
        let shown = bench.reminding.shown(&bench.events, &at(time)).unwrap();
        let all = shown.snoozes.into_iter();
        all.map(|one| (one.by, one.until)).collect::<Vec<_>>()
    };
    let five = (SnoozeBy::FiveMinutes, local("2026-12-22T09:50"));
    let ten = (SnoozeBy::TenMinutes, local("2026-12-22T09:55"));
    let start = (SnoozeBy::UntilStart, local("2026-12-22T10:00"));
    assert_eq!(offered(&event, "09:45"), [five, ten, start]);
    let last = |time: &str| {
        offered(&event, time)
            .into_iter()
            .map(|one| one.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(last("10:04"), [SnoozeBy::FiveMinutes, SnoozeBy::TenMinutes]);
    assert_eq!(last("10:07"), [SnoozeBy::FiveMinutes]);
    assert_eq!(last("10:12"), []);
    assert_eq!(until(&event, SnoozeBy::UntilStart, &at("10:00")), None);
    // Nobody wants to hear of a birthday at midnight.
    let birthday = whole_days(2, "Birthday", 23, 1);
    assert_eq!(until(&birthday, SnoozeBy::UntilStart, &at("23:50")), None);

    bench.ends(0, Some(five.1));
    assert_eq!(bench.shown("09:46"), None);
    assert_eq!(bench.rings("09:49"), [] as [String; 0]);
    assert_eq!(bench.rings("09:50"), ["Stand-up"]);
    bench.ends(0, Some(start.1));
    assert_eq!(bench.rings("10:00"), ["Stand-up"], "when it starts");
}

#[test]
fn of_several_the_last_to_ring_is_on_the_card() {
    let mut bench = Bench::begun(
        &[
            meeting(1, "First", "10:00", "11:00"),
            meeting(2, "Second", "10:05", "11:00"),
            meeting(3, "Third", "10:05", "12:00"),
        ],
        "09:00",
    );
    assert_eq!(bench.rings("09:45"), ["First"]);
    assert_eq!(bench.rings("09:50").len(), 2);
    let shown = bench.shown("09:50").unwrap().0;
    bench.ends(if shown == "Second" { 1 } else { 2 }, None);
    assert_ne!(bench.shown("09:50").unwrap().0, "First");
    let shown = bench.shown("09:50").unwrap().0;
    bench.ends(if shown == "Second" { 1 } else { 2 }, None);
    assert_eq!(bench.shown("09:50").unwrap().0, "First");
    // Of two that ring at once after a sleep, the earlier one comes first.
    let mut bench = Bench::begun(
        &[
            meeting(1, "Later", "10:30", "11:00"),
            meeting(2, "Sooner", "10:20", "11:00"),
        ],
        "09:00",
    );
    bench.rings("10:16");
    assert_eq!(bench.shown("10:16").unwrap().0, "Sooner");
}

#[test]
fn after_a_start_there_is_one_list() {
    let mut events = vec![
        meeting(1, "Goes on", "09:30", "10:15"),
        meeting(2, "Over", "08:00", "08:30"),
        whole_days(3, "Holidays", 21, 4),
        meeting(4, "Soon", "10:05", "10:30"),
        meeting(5, "Later", "11:00", "11:30"),
    ];
    events[0].can_join = true;
    let mut bench = Bench::begun(&events, "09:55");
    let going = |title: &str| (title.to_owned(), Phase::Now);
    let soon = ("Soon".to_owned(), Phase::Ahead);
    assert_eq!(
        bench.missed("09:55"),
        [going("Holidays"), going("Goes on"), soon.clone()]
    );
    assert_eq!(bench.shown("09:55"), None, "the card is a card");
    let list = bench.reminding.missed(&events, &at("09:55"));
    assert_eq!(
        list.iter().map(|one| one.joins).collect::<Vec<_>>(),
        [false, true, false]
    );
    assert!(!format!("{list:?}").contains("Holidays"));
    // What is over goes by itself, and what comes later rings.
    assert_eq!(bench.rings("10:15"), [] as [String; 0]);
    assert_eq!(
        bench.missed("10:15"),
        [going("Holidays"), ("Soon".to_owned(), Phase::Now)]
    );
    // Whoever joins one is done with that one.
    bench.ends(3, None);
    assert_eq!(bench.missed("10:16"), [going("Holidays")]);
    let done = bench.reminding.got_it();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].mark.until, None);
    bench.marks(&done[0]);
    assert_eq!(
        bench.missed("10:16"),
        [] as [(String, crate::agenda::Phase); 0]
    );
    assert_eq!(bench.rings("10:45"), ["Later"]);
    bench.ends(4, None);

    // The next start: what was marked doesn't come again, and what was put off does.
    let marks = bench.marks.clone();
    let mut again = Reminding::default();
    again.look(&events, &marks, &at("10:50"), true);
    let titles = |reminding: &Reminding| {
        let missed = reminding.missed(&events, &at("10:50"));
        missed.into_iter().map(|one| one.title).collect::<Vec<_>>()
    };
    assert_eq!(titles(&again), [] as [String; 0]);
    let put_off = Mark {
        minutes: 15,
        until: Some(local("2026-12-22T10:47")),
    };
    bench.mark(&events[4].key, put_off);
    let mut again = Reminding::default();
    again.look(&events, &bench.marks, &at("10:50"), true);
    assert_eq!(titles(&again), ["Later"]);
}

#[test]
fn what_comes_late_reminds_only_of_what_is_to_come() {
    let mut bench = Bench::begun(&[], "09:55");
    bench.events = vec![
        meeting(1, "Began", "09:30", "11:00"),
        meeting(2, "Soon", "10:00", "11:00"),
    ];
    // Somebody invited the user five minutes before.
    assert_eq!(bench.rings("09:55"), ["Soon"]);
    assert!(
        bench.rings("09:56").is_empty(),
        "and nobody hears of the other"
    );
    assert_eq!(
        bench.missed("09:56"),
        [] as [(String, crate::agenda::Phase); 0]
    );
}

#[test]
fn after_a_sleep_it_rings_at_once() {
    let mut bench = Bench::begun(&[meeting(1, "Stand-up", "10:00", "10:30")], "09:00");
    // The lid was closed over the reminder and the beginning.
    assert_eq!(bench.rings("10:05"), ["Stand-up"]);
}

#[test]
fn an_event_that_is_moved_reminds_anew() {
    let mut bench = Bench::begun(&[meeting(1, "Stand-up", "10:00", "10:30")], "09:00");
    bench.rings("09:45");
    bench.events = vec![meeting(1, "Stand-up", "11:00", "11:30")];
    assert_eq!(bench.rings("09:46"), [] as [String; 0]);
    assert_eq!(bench.shown("09:46"), None);
    assert_eq!(bench.rings("10:45"), ["Stand-up"]);
    bench.events.clear();
    bench.rings("10:46");
    assert_eq!(bench.shown("10:46"), None, "it was deleted");
}

#[test]
fn nobody_is_reminded_who_does_not_want_it() {
    let mut bench = Bench::begun(&[meeting(1, "Stand-up", "10:00", "10:30")], "09:00");
    assert_eq!(bench.look(&at("09:45"), false), []);
    // Wanted again before it begins, it comes.
    assert_eq!(bench.rings("09:50"), ["Stand-up"]);
    assert_eq!(bench.look(&at("09:51"), false), []);
    assert_eq!(bench.shown("09:51"), None);
    let mut none = meeting(2, "Quiet", "10:00", "10:30");
    none.reminders.clear();
    assert_eq!(
        Bench::begun(&[none], "09:00").rings("09:59"),
        [] as [String; 0]
    );
}

/// Alarms before whole days go by midnight.
#[test]
fn whole_days_and_long_before() {
    let mut birthday = whole_days(1, "Birthday", 23, 1);
    birthday.reminders = vec![9 * 60];
    let mut bench = Bench::begun(&[birthday], "14:00");
    assert_eq!(bench.rings("15:00"), ["Birthday"]);
    assert_eq!(bench.shown("15:00"), Some(("Birthday".to_owned(), None)));
    let note = ringing(&bench.events[0], &at("15:00"));
    assert_eq!(
        (note.days_ahead, note.minutes, note.countdown),
        (1, None, None)
    );
    let note = ringing(&meeting(2, "Call", "10:00", "10:15"), &at("09:45"));
    assert_eq!(note.minutes, Some((600, 615)));
    assert_eq!(note.countdown, Some(Countdown::StartsIn(15)));
    assert!(!format!("{note:?}").contains("Call"));
}

/// "One day before" is the same time of the clock, and not 24 hours, where the clocks change in between.
#[test]
fn a_day_before_whole_days_is_a_day_when_the_clocks_change() {
    // In Berlin they change on 28 March and on 31 October 2027.
    for (month, date, last) in [(3, 29, 28), (11, 1, 31)] {
        let first = day(2027, month, date);
        let mut trip = event(1, "Trip", OccurrenceTime::AllDay(first, first.plus(1)));
        // A day before at nine, and half past eleven in the evening two days before.
        trip.reminders = vec![24 * 60 + 30, 15 * 60];
        let eve = if month == 3 { month } else { 10 };
        let on = |date: u8, time: &str| here(&format!("2027-{eve:02}-{date:02}T{time}"));
        let mut bench = Bench {
            reminding: Reminding::default(),
            events: vec![trip],
            marks: Marks::new(),
        };
        assert_eq!(bench.look(&on(last - 2, "12:00"), true), []);
        assert_eq!(bench.look(&on(last - 1, "23:29"), true), []);
        let early = bench.look(&on(last - 1, "23:30"), true);
        assert_eq!(early.len(), 1, "{month}");
        assert_eq!(bench.look(&on(last, "08:59"), true), []);
        let next = next_change(&bench.events, &bench.marks, None, &on(last, "08:59"));
        assert_eq!(next, on(last, "09:00").now);
        let late = bench.look(&on(last, "09:00"), true);
        assert_eq!((early[0].minutes, late[0].minutes), (24 * 60 + 30, 15 * 60));
    }
}

/// What rang and was not dealt with is no secret after the next start.
#[test]
fn what_rang_and_was_left_alone_is_in_the_list_after_a_start() {
    let events = [meeting(1, "Stand-up", "10:00", "10:30")];
    let mut bench = Bench::begun(&events, "09:00");
    assert_eq!(bench.rings("09:45"), ["Stand-up"]);
    assert!(bench.marks.is_empty(), "only the user's word is kept");
    bench.reminding = Reminding::default();
    assert_eq!(bench.look(&at("09:50"), true), []);
    assert_eq!(
        bench.missed("09:50"),
        [("Stand-up".to_owned(), Phase::Ahead)]
    );
}

#[test]
fn every_reminder_of_an_event_rings() {
    let mut trip = meeting(1, "Flight", "12:00", "14:00");
    trip.reminders = vec![120, 30, 5];
    let mut bench = Bench::begun(std::slice::from_ref(&trip), "09:00");
    let next = |bench: &Bench, time: &str| {
        let next = next_change(&bench.events, &bench.marks, None, &at(time));
        next.unix_millis() - at(time).now.unix_millis()
    };
    assert_eq!(next(&bench, "09:59"), MINUTE);
    assert_eq!(bench.rings("10:00"), ["Flight"]);
    let first = bench.reminding.shown(&bench.events, &at("10:00")).unwrap();
    bench.ends(0, None);
    assert_eq!(bench.rings("11:29"), [] as [String; 0]);
    assert_eq!(next(&bench, "11:29"), MINUTE);
    assert_eq!(bench.rings("11:30"), ["Flight"]);
    // The next one comes though nobody has dealt with this one, in its place.
    assert_eq!(bench.rings("11:55"), ["Flight"]);
    assert_eq!(bench.reminding.ringing().len(), 1);
    let last = bench.reminding.shown(&bench.events, &at("11:55")).unwrap();
    assert_eq!(last.ring, first.ring + 2);
    bench.ends(0, None);
    assert_eq!(bench.rings("11:56"), [] as [String; 0]);
    assert!(bench.shown("11:56").is_none());

    // Put off for ten minutes, another comes before that, and is all there is.
    let mut bench = Bench::begun(std::slice::from_ref(&trip), "09:00");
    bench.rings("11:47");
    bench.ends(0, Some(local("2026-12-22T11:57")));
    assert_eq!(bench.rings("11:55"), ["Flight"]);
    assert_eq!(bench.rings("11:57"), [] as [String; 0]);
    bench.ends(0, None);
    assert_eq!(bench.rings("11:58"), [] as [String; 0]);

    // Slept through all of them: one, not three. After a start it is in the list, and the later one leaves it there no longer.
    let mut bench = Bench::begun(std::slice::from_ref(&trip), "09:00");
    assert_eq!(bench.rings("11:58"), ["Flight"]);
    let mut bench = Bench::begun(std::slice::from_ref(&trip), "11:00");
    assert_eq!(bench.missed("11:00").len(), 1);
    assert_eq!(bench.rings("11:30"), ["Flight"]);
    assert_eq!(
        bench.missed("11:30"),
        [] as [(String, crate::agenda::Phase); 0]
    );
}

/// The same meeting in two accounts, each copy with a reminder of a quarter of an hour.
fn twice(of_first: Answer, of_second: Answer) -> Vec<Coming> {
    let copy = |number, answer| {
        let mut copy = changed(number, "Review", on("10:00", "11:00"), |row| {
            row.answer = Some(answer);
        });
        copy.uid = Some([7; 32]);
        if number == 2 {
            let other: AccountId = "00000000-0000-4000-8000-000000000002".parse().unwrap();
            (copy.account, copy.held[0].account) = (other, other);
        }
        copy
    };
    once(vec![copy(1, of_first), copy(2, of_second)])
}

#[test]
fn a_meeting_in_two_accounts_rings_once_whatever_is_answered() {
    let mut bench = Bench::begun(&twice(Answer::Accepted, Answer::None), "09:00");
    assert_eq!(bench.rings("09:45"), ["Review"]);
    let before = bench.reminding.shown(&bench.events, &at("09:46")).unwrap();
    // Now the other one weighs more.
    bench.events = twice(Answer::None, Answer::Accepted);
    assert_ne!(bench.events[0].key, before.key);
    assert_eq!(bench.rings("09:46"), [] as [String; 0]);
    let after = bench.reminding.shown(&bench.events, &at("09:46")).unwrap();
    assert_eq!(
        (after.ring, &after.key),
        (before.ring, &bench.events[0].key)
    );
    // The desktop still has the name it rang with.
    let event = bench.reminding.event(&before.key, &bench.events);
    assert_eq!(event.unwrap().key, after.key);
    let done = bench.reminding.end(&before.key, None).unwrap();
    assert_eq!(done.marks().count(), 2);
    bench.marks(&done);
    for events in [
        twice(Answer::None, Answer::Accepted),
        twice(Answer::Accepted, Answer::None),
    ] {
        bench.events = events;
        assert_eq!(bench.rings("09:47"), [] as [String; 0]);
    }
    // Also when one account goes, and after a start.
    bench.events[0].held.pop();
    bench.reminding = Reminding::default();
    assert!(bench.rings("09:48").is_empty() && bench.missed("09:48").is_empty());
}

/// A mark that only one copy has holds for the other, and the ringing goes on when the copy it began with goes.
#[test]
fn any_copy_speaks_for_all() {
    let events = twice(Answer::Accepted, Answer::None);
    let (first, second) = (events[0].held[0].key.clone(), events[0].held[1].key.clone());
    let done = Mark {
        minutes: 15,
        until: None,
    };
    for key in [&first, &second] {
        let mut bench = Bench::begun(&events, "09:00");
        bench.mark(key, done);
        assert_eq!(bench.rings("09:45"), [] as [String; 0]);
    }
    let mut bench = Bench::begun(&events, "09:00");
    bench.rings("09:45");
    let held = bench.events[0].held.remove(1);
    bench.events[0].key = held.key.clone();
    bench.events[0].held = vec![held];
    assert_eq!(bench.rings("09:46"), [] as [String; 0]);
    assert!(bench.shown("09:46").is_some());
}

fn there(due: &[(i64, &str)], unreadable: usize) -> DueReminders {
    let all = due.iter().map(|(number, at)| DueReminder {
        event: remote(*number),
        at: local(&format!("2026-12-22T{at}")),
    });
    DueReminders {
        all: all.collect(),
        unreadable,
    }
}

impl Bench {
    /// The server says these; what is to be marked.
    fn hears(
        &mut self,
        there: &DueReminders,
        seen: &mut HashSet<RemoteId>,
        time: &str,
    ) -> Vec<(i64, Option<Timestamp>)> {
        let account = self.events[0].account;
        let changed =
            self.reminding
                .elsewhere(account, there, seen, &self.events, &self.marks, &at(time));
        let mut found = Vec::new();
        for one in changed {
            self.marks(&one);
            let number = one.marks().next().unwrap().event.raw();
            found.push((number, one.mark.until));
        }
        found
    }
}

#[test]
fn what_another_device_did_holds_here() {
    let mut seen = HashSet::new();
    let events = [
        meeting(1, "Stand-up", "10:00", "10:30"),
        meeting(2, "Later", "16:00", "16:30"),
    ];
    let mut bench = Bench::begun(&events, "09:00");
    // Nothing is open: what a server leaves out says nothing of what is to come.
    assert_eq!(bench.hears(&there(&[], 0), &mut seen, "09:30"), []);
    bench.rings("09:45");
    let due = there(&[(1, "09:45"), (2, "15:45")], 0);
    assert_eq!(bench.hears(&due, &mut seen, "09:46"), []);
    // The phone put it off, and my-mail does so too.
    let later = local("2026-12-22T09:55");
    let put_off = there(&[(1, "09:55"), (2, "15:45")], 0);
    assert_eq!(
        bench.hears(&put_off, &mut seen, "09:47"),
        [(1, Some(later))]
    );
    assert_eq!(bench.shown("09:47"), None);
    assert_eq!(bench.hears(&put_off, &mut seen, "09:48"), [], "it is known");
    assert_eq!(bench.rings("09:55"), ["Stand-up"]);
    // Something that could not be read may be this one.
    let in_part = there(&[(2, "15:45")], 1);
    assert_eq!(bench.hears(&in_part, &mut seen, "09:56"), []);
    // The phone is done with it.
    let done = there(&[(2, "15:45")], 0);
    assert_eq!(bench.hears(&done, &mut seen, "09:56"), [(1, None)]);
    assert_eq!(bench.shown("09:56"), None);
    assert_eq!(bench.rings("15:45"), ["Later"]);
}

/// A server that only speaks of the main calendar doesn't silence the others.
#[test]
fn a_reminder_the_server_never_named_stays() {
    let mut seen = HashSet::new();
    let mut other = meeting(1, "Choir", "10:00", "10:30");
    other.held[0].is_in_main = false;
    let mut bench = Bench::begun(&[other], "09:00");
    bench.rings("09:45");
    assert_eq!(bench.hears(&there(&[], 0), &mut seen, "09:46"), []);
    assert!(bench.shown("09:46").is_some());
    bench.hears(&there(&[(1, "09:45")], 0), &mut seen, "09:47");
    assert_eq!(bench.hears(&there(&[], 0), &mut seen, "09:48"), [(1, None)]);
}

/// The server of one account says nothing of the other's reminder: neither when it has none itself, nor when its own comes later.
#[test]
fn a_server_speaks_only_of_its_own_reminder() {
    let mut seen = HashSet::new();
    for theirs in [None, Some(5)] {
        let mut events = twice(Answer::Accepted, Answer::None);
        events[0].held[1].reminder = theirs;
        events[0].account = events[0].held[1].account;
        events[0].reminders = [Some(15), theirs].into_iter().flatten().collect();
        let mut bench = Bench::begun(&events, "09:00");
        bench.rings("09:45");
        assert_eq!(bench.hears(&there(&[], 0), &mut seen, "09:46"), []);
        let later = there(&[(2, "09:55")], 0);
        assert_eq!(bench.hears(&later, &mut seen, "09:47"), []);
        assert!(bench.shown("09:47").is_some());
        assert_eq!(bench.rings("09:55").len(), usize::from(theirs.is_some()));
    }
}

#[test]
fn what_was_missed_can_have_been_dealt_with_elsewhere() {
    let mut bench = Bench::begun(&[meeting(1, "Stand-up", "10:00", "10:30")], "09:50");
    let account = bench.events[0].account;
    assert!(
        bench
            .reminding
            .is_open_in(account, &bench.events, &bench.marks)
    );
    assert!(
        !bench
            .reminding
            .is_open_in(AccountId::random(), &bench.events, &bench.marks)
    );
    assert_eq!(
        bench.hears(&there(&[], 0), &mut HashSet::new(), "09:51"),
        [(1, None)]
    );
    assert_eq!(
        bench.missed("09:51"),
        [] as [(String, crate::agenda::Phase); 0]
    );
    assert!(
        !bench
            .reminding
            .is_open_in(account, &bench.events, &bench.marks)
    );
    let later = local("2026-12-22T09:58");
    let key = bench.events[0].key.clone();
    let put_off = Mark {
        minutes: 15,
        until: Some(later),
    };
    bench.mark(&key, put_off);
    assert!(
        bench
            .reminding
            .is_open_in(account, &bench.events, &bench.marks)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Between now and the time it says, the card says the same and nothing begins to ring.
    #[test]
    fn nothing_changes_before_the_time_it_says(
        meetings in proptest::collection::vec((0_i64..2_880, 0_i64..400, any::<[bool; 2]>(), 0_u32..90), 0..7),
        now in 0_i64..2_880 * MINUTE,
        part in 0.0_f64..1.0,
    ) {
        let base = local("2026-12-21T12:00").unix_millis();
        let moment = |millis: i64| Timestamp::from_unix_millis(base + millis);
        let events: Vec<Coming> = (1..).zip(&meetings).map(|(number, (start, length, on, reminder))| {
            let time = OccurrenceTime::Timed(moment(start * MINUTE), moment((start + length) * MINUTE));
            changed(number, &number.to_string(), time, |row| {
                row.show_as = if on[0] { ShowAs::Busy } else { ShowAs::Free };
                row.signs.can_join = on[1];
                row.reminder = Some(*reminder);
            })
        }).collect();
        let look = |now: i64| {
            let here = Here { now: moment(now), ..here("2026-12-21T12:00") };
            let (content, counted) = card(&events, &here);
            let mut reminding = Reminding::default();
            reminding.look(&events, &Marks::new(), &here, true);
            let due = reminding.missed(&events, &here);
            let next = next_change(&events, &Marks::new(), counted, &here).unix_millis() - base;
            ((Card { content, as_of: None }, due), next)
        };
        let (shown, next) = look(now);
        prop_assert!(next > now);
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let between = now + ((next - 1 - now) as f64 * part) as i64;
        for later in [between, next - 1] {
            prop_assert_eq!(&look(later).0, &shown);
        }
    }
}

/// What is opened together leaves the card. Its later reminder rings as any other, what is over goes, and the rest is dealt with at once.
#[test]
fn some_that_ring_are_put_in_a_list() {
    let mut bench = Bench::begun(
        &[
            meeting(1, "First", "10:00", "10:30"),
            meeting(2, "Second", "10:05", "10:10"),
            meeting(3, "Third", "10:10", "11:00"),
        ],
        "09:00",
    );
    assert_eq!(bench.rings("09:55").len(), 3);
    let more = |bench: &Bench, time: &str| {
        let more = bench.reminding.more(&bench.events, &at(time));
        more.into_iter().map(|one| one.title).collect::<Vec<_>>()
    };
    assert_eq!(more(&bench, "09:55"), [] as [String; 0]);
    let numbers: Vec<_> = bench
        .reminding
        .ringing()
        .iter()
        .map(|ring| ring.number)
        .collect();
    // The last one begins first.
    bench.reminding.open_more(&numbers[..2]);
    assert_eq!(more(&bench, "09:55"), ["Second", "Third"]);
    let left = bench.reminding.ringing();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].key, bench.events[0].key);
    assert_eq!(
        bench.missed("09:56"),
        [] as [(String, crate::agenda::Phase); 0]
    );
    assert!(bench.rings("09:56").is_empty(), "nothing rings again");
    // One is over by itself, and "Got it" of the other list ends none of them.
    assert_eq!(bench.rings("10:11"), [] as [String; 0]);
    assert_eq!(more(&bench, "10:11"), ["Third"]);
    assert_eq!(
        bench.reminding.got_it(),
        [] as [crate::calendar::ahead::ToMark; 0]
    );
    let done = bench.reminding.got_more();
    assert_eq!(done.len(), 1);
    assert_eq!((done[0].mark.minutes, done[0].mark.until), (15, None));
    assert_eq!(more(&bench, "10:11"), [] as [String; 0]);
    assert_eq!(bench.reminding.ringing().len(), 1);
}
