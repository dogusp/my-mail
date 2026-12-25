//! Cutting, leaving out and changing single ones of a series: what the reviewer's random files found, each made as small as it
//! goes (`target/agents/review-ical-repro/random-explained.md`), and what is refused rather than done wrong.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::berlin;
use my_mail_ical::{Calendar, CalendarTime, CannotCut, InstanceId, Series, Window};

/// The events are divided by a line with `--`.
fn series(events: &str) -> Series {
    let events = events.replace("\n--\n", "\nEND:VEVENT\nBEGIN:VEVENT\nUID:1\n");
    let text = format!(
        "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VEVENT\nUID:1\n{events}\nEND:VEVENT\nEND:VCALENDAR"
    );
    Calendar::read(text.as_bytes()).unwrap().series.remove(0)
}

/// When it takes place on Berlin's clock, with the minutes it lasts, up to a day.
fn times(series: &Series, until: &str) -> Vec<String> {
    let window = Window {
        from: "2025-12-31T23:00:00Z".parse().unwrap(),
        until: format!("{until}T00:00:00Z").parse().unwrap(),
        zone: berlin(),
        most: 1_000,
    };
    let expansion = series.expand(&window);
    assert!(!expansion.is_cut);
    let instances = expansion.instances.iter().map(|one| {
        let (start, end) = one.time.moments(&berlin()).unwrap();
        let minutes = end.duration_since(start).as_mins();
        format!(
            "{}+{minutes}",
            berlin().to_datetime(start).strftime("%m-%d %H:%M")
        )
    });
    instances.collect()
}

fn id(text: &str) -> InstanceId {
    text.parse().unwrap()
}

fn cut(series: &Series, at: &str) -> Result<(Series, Series), CannotCut> {
    let now = "2026-12-01T00:00:00Z".parse().unwrap();
    let (before, after) = series.try_split_at(id(at), "2", now, &berlin())?;
    // As they are read again.
    let again = |part: &Series| {
        let text = part.to_calendar().to_text();
        Calendar::read(text.as_bytes()).unwrap().series.remove(0)
    };
    Ok((again(&before), again(&after)))
}

/// The two parts take place when the whole did. Gives the rules of the second.
fn cut_is_whole(events: &str, at: &str, until: &str) -> Vec<String> {
    let whole = series(events);
    let (before, after) = cut(&whole, at).unwrap_or_else(|why| panic!("{why}: {events}"));
    let (first, second) = (times(&before, until), times(&after, until));
    assert!(!first.is_empty() && !second.is_empty(), "{events}");
    let sorted = |mut times: Vec<String>| {
        times.sort_unstable();
        times
    };
    assert_eq!(
        sorted([first, second].concat()),
        sorted(times(&whole, until)),
        "{events}\ncut at {at}"
    );
    // Ending it there leaves the same first part.
    let mut ended = whole.clone();
    ended.try_end_before(id(at), &berlin()).unwrap();
    assert_eq!(times(&ended, until), times(&before, until));
    let rules = &after.master().unwrap().repeats().rules;
    rules.iter().map(ToString::to_string).collect()
}

#[test]
fn a_rule_says_after_a_cut_what_it_left_to_the_start() {
    for (events, at, rules) in [
        // The day of the month matters only where a rule counts months: this lost all but one in two months.
        (
            "DTSTART:20261215T023000\nRRULE:FREQ=WEEKLY;SKIP=FORWARD",
            "20261222T023000",
            vec!["RSCALE=GREGORIAN;FREQ=WEEKLY;SKIP=FORWARD"],
        ),
        (
            "DTSTART;VALUE=DATE:20261216\nRRULE:FREQ=DAILY;INTERVAL=2;SKIP=FORWARD",
            "20261218",
            vec!["RSCALE=GREGORIAN;FREQ=DAILY;INTERVAL=2;SKIP=FORWARD"],
        ),
        // And this came every month.
        (
            "DTSTART:20250328T013000\nRRULE:FREQ=YEARLY;SKIP=BACKWARD\nRDATE:20260105T013000",
            "20260328T013000",
            vec!["RSCALE=GREGORIAN;FREQ=YEARLY;SKIP=BACKWARD"],
        ),
        // A second rule had another start: the 15th was gone,
        (
            "DTSTART:20261215T000000\nRRULE:FREQ=MONTHLY;BYMONTHDAY=31\nRRULE:FREQ=MONTHLY",
            "20261231T000000",
            vec!["FREQ=MONTHLY;BYMONTHDAY=31", "FREQ=MONTHLY;BYMONTHDAY=15"],
        ),
        // the Tuesday became the Thursday,
        (
            "DTSTART:20261215T023000Z\nRRULE:FREQ=WEEKLY\nRRULE:FREQ=YEARLY;BYMONTHDAY=-1",
            "20261231T023000Z",
            vec!["FREQ=WEEKLY;BYDAY=TU", "FREQ=YEARLY;BYMONTHDAY=-1"],
        ),
        // the 1st of January the 31st of December,
        (
            "DTSTART:20260101T235959Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=31\nRRULE:FREQ=YEARLY",
            "20261231T235959Z",
            vec![
                "FREQ=MONTHLY;BYMONTHDAY=31",
                "FREQ=YEARLY;BYMONTH=1;BYMONTHDAY=1",
            ],
        ),
        // and 2:30 was 3:30.
        (
            "DTSTART:20261201T023000\nRRULE:FREQ=WEEKLY\nRRULE:FREQ=WEEKLY;BYHOUR=3;BYDAY=WE",
            "20261202T033000",
            vec![
                "FREQ=WEEKLY;BYDAY=TU;BYHOUR=2",
                "FREQ=WEEKLY;BYDAY=WE;BYHOUR=3",
            ],
        ),
        // The start of a second part counts as one: the last was missing.
        (
            "DTSTART:20261201T100000\nRRULE:FREQ=WEEKLY;COUNT=5\nRRULE:FREQ=WEEKLY;BYDAY=WE;COUNT=5",
            "20261209T100000",
            vec![
                "FREQ=WEEKLY;COUNT=4;BYDAY=TU",
                "FREQ=WEEKLY;COUNT=3;BYDAY=WE",
            ],
        ),
    ] {
        assert_eq!(cut_is_whole(events, at, "2028-12-31"), rules, "{events}");
    }
}

#[test]
fn what_a_rule_takes_out_stays_out_after_a_cut() {
    // It takes out 2:30, and began to take out 23:59 when that was the start.
    let events = "DTSTART:20260328T023000Z\nRDATE:20260401T023000Z,20260410T235900Z,20260411T080000Z\nEXRULE:FREQ=DAILY";
    let whole = series(events);
    let (_, after) = cut(&whole, "20260411T080000Z").unwrap();
    assert_eq!(times(&after, "2027-01-01"), ["04-11 10:00+0"]);
    // Its count is that of the whole series.
    cut_is_whole(
        "DTSTART:20260401T100000\nRRULE:FREQ=DAILY;COUNT=20\nEXRULE:FREQ=WEEKLY;COUNT=2",
        "20260403T100000",
        "2027-01-01",
    );
}

#[test]
fn what_no_file_can_say_is_refused_and_nothing_is_done() {
    for (events, at) in [
        // Every second day is left out, and the second part begins on one that is not.
        (
            "DTSTART:20261231T000000\nRRULE:FREQ=DAILY\nEXRULE:FREQ=DAILY;INTERVAL=2",
            "20270103T000000",
        ),
        // Every third week from the first start, and there is one start.
        (
            "DTSTART;VALUE=DATE:20260130\nRRULE:FREQ=WEEKLY\nRRULE:FREQ=WEEKLY;INTERVAL=3",
            "20260206",
        ),
        // The one of June that is on the 1st of July.
        (
            "DTSTART:20260331T100000\nRRULE:FREQ=MONTHLY;INTERVAL=3;SKIP=FORWARD",
            "20260701T100000",
        ),
        // The day after the last of every month.
        (
            "DTSTART;VALUE=DATE:20260331\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1\n--\n\
             RECURRENCE-ID;RANGE=THISANDFUTURE;VALUE=DATE:20260531\nDTSTART;VALUE=DATE:20260601",
            "20260531",
        ),
    ] {
        let whole = series(events);
        assert_eq!(
            cut(&whole, at).unwrap_err(),
            CannotCut::CannotBeWritten,
            "{events}"
        );
        // It can be ended there: nothing has to be said of what comes after.
        let mut ended = whole.clone();
        assert!(ended.end_before(id(at), &berlin()), "{events}");
        assert_ne!(times(&ended, "2030-01-01"), [""; 0]);
    }
    for (events, at, why) in [
        (
            "DTSTART:20260101T100000Z\nRRULE:FREQ=DAILY",
            "20260102T110000Z",
            CannotCut::NoSuchOccurrence,
        ),
        (
            "DTSTART:20260101T100000Z",
            "20260101T100000Z",
            CannotCut::NoSuchOccurrence,
        ),
        (
            "DTSTART:20260101T100000Z\nRRULE:FREQ=DAILY",
            "20260101T100000Z",
            CannotCut::IsTheFirst,
        ),
        // The first was called off, so this one is.
        (
            "DTSTART:20260101T100000Z\nRRULE:FREQ=DAILY\nEXDATE:20260101T100000Z",
            "20260102T100000Z",
            CannotCut::IsTheFirst,
        ),
        (
            "DTSTART:20260101T100000Z\nRRULE:FREQ=DAILY\nRRULE:FREQ=OFTEN",
            "20260102T100000Z",
            CannotCut::NotUnderstood,
        ),
        (
            "DTSTART:19700101T100000Z\nRRULE:FREQ=MINUTELY;COUNT=99999999",
            "20260102T100000Z",
            CannotCut::TooLong,
        ),
    ] {
        let mut whole = series(events);
        assert_eq!(cut(&whole, at).unwrap_err(), why, "{events}");
        let before = whole.clone();
        assert_eq!(whole.try_end_before(id(at), &berlin()), Err(why));
        assert_eq!(whole, before);
    }
}

#[test]
fn a_day_in_a_series_of_times_is_at_the_time_of_its_start() {
    // An extra day was at midnight, and at another time after a cut.
    let events = "DTSTART:20261025T100000\nRRULE:FREQ=MONTHLY\nRDATE;VALUE=DATE:20261231";
    assert!(times(&series(events), "2027-01-01").contains(&"12-31 10:00+0".to_owned()));
    cut_is_whole(events, "20261125T100000", "2027-06-01");
    let events = "DTSTART:20261215T000000\nRRULE:FREQ=HOURLY;COUNT=3\nRDATE;VALUE=DATE:20261231";
    cut_is_whole(events, "20261215T010000", "2027-06-01");

    // One that was changed, said by its day: all later ones were ten hours late.
    let mut whole = series(
        "DTSTART:20260601T100000\nRRULE:FREQ=WEEKLY;COUNT=4\n--\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE;VALUE=DATE:20260608\nDTSTART:20260609T110000",
    );
    let all = [
        "06-01 10:00+0",
        "06-09 11:00+0",
        "06-16 11:00+0",
        "06-23 11:00+0",
    ];
    assert_eq!(times(&whole, "2027-01-01"), all);
    // Left out, the one it was before came back.
    assert!(whole.leave_out(id("20260608T100000"), &berlin()));
    assert_eq!(times(&whole, "2027-01-01"), [all[0], all[2], all[3]]);
    let mut whole = series(
        "DTSTART:20260328T235959Z\nRDATE:20260401T235959Z\n--\nRECURRENCE-ID;VALUE=DATE:20260328\nDTSTART:20260330T100000Z",
    );
    assert!(whole.leave_out(id("20260328T235959Z"), &berlin()));
    assert_eq!(times(&whole, "2027-01-01"), ["04-02 01:59+0"]);
}

#[test]
fn a_changed_day_is_the_first_of_it_where_none_is_at_the_time_of_the_start() {
    let events = "DTSTART:20260607T233000\nRRULE:FREQ=WEEKLY;BYDAY=MO;BYHOUR=9;BYMINUTE=30;COUNT=4\n--\n\
                  RECURRENCE-ID;RANGE=THISANDFUTURE;VALUE=DATE:20260608\nDTSTART:20260609T093000";
    let mut whole = series(events);
    let all = [
        "06-07 23:30+0",
        "06-09 09:30+0",
        "06-16 09:30+0",
        "06-23 09:30+0",
    ];
    assert_eq!(times(&whole, "2027-01-01"), all);
    cut_is_whole(events, "20260615T093000", "2027-01-01");
    assert!(
        whole.revert(id("20260608T093000"), &berlin())
            || whole.change(id("20260608T093000"), &berlin()).is_some()
    );
    assert_eq!(times(&whole, "2027-01-01"), all);
}

#[test]
fn a_day_that_is_left_out_stays_left_out() {
    // Two on a day; it is left out on both sides of a cut and after a move.
    let events = "DTSTART:20260601T090000\nRRULE:FREQ=DAILY;BYHOUR=9,15;COUNT=10\nEXDATE;VALUE=DATE:20260602\n--\n\
                  RECURRENCE-ID:20260602T150000\nDTSTART:20260602T160000";
    let whole = series(events);
    assert_eq!(times(&whole, "2027-01-01").len(), 9);
    cut_is_whole(events, "20260602T150000", "2027-01-01");
}

#[test]
fn what_was_called_off_stays_so_when_the_series_is_moved() {
    let to = |series: &mut Series, start: &str, end: &str| {
        let [start, end] =
            [start, end].map(|text| my_mail_ical::CalendarTime::parse(text, None).unwrap());
        series.move_to(&start, &end, &berlin());
    };
    // The rule says which days, so the first is moved alone: the Wednesday that was called off was back.
    let mut some = series(
        "DTSTART:20260601T100000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=6\nEXDATE:20260603T100000\n--\n\
         RECURRENCE-ID:20260608T100000\nDTSTART:20260608T180000",
    );
    to(&mut some, "20260602T110000", "20260602T120000");
    assert_eq!(
        times(&some, "2027-01-01"),
        [
            "06-02 11:00+60",
            "06-08 18:00+0",
            "06-10 11:00+60",
            "06-15 11:00+60",
            "06-17 11:00+60"
        ]
    );
    // And here which hours.
    let mut some = series(
        "DTSTART:20260601T090000\nRRULE:FREQ=DAILY;BYHOUR=9,15;COUNT=6\nEXDATE;VALUE=DATE:20260602",
    );
    to(&mut some, "20260601T100000", "20260601T103000");
    assert_eq!(
        times(&some, "2027-01-01"),
        [
            "06-01 10:00+30",
            "06-01 15:00+30",
            "06-03 09:00+30",
            "06-03 15:00+30"
        ]
    );
    // And here both.
    let mut some = series(
        "DTSTART:20260601T090000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;BYHOUR=9,15;COUNT=5\nEXDATE:20260603T150000",
    );
    to(&mut some, "20260602T100000", "20260602T103000");
    assert_eq!(
        times(&some, "2027-01-01"),
        [
            "06-02 10:00+30",
            "06-03 09:00+30",
            "06-08 09:00+30",
            "06-08 15:00+30"
        ]
    );
}

#[test]
fn a_rule_with_its_hour_moves_with_the_series() {
    let mut moved = series(
        "DTSTART:20260601T100000\nRRULE:FREQ=DAILY;BYHOUR=10;BYMINUTE=0;UNTIL=20260603\nEXRULE:FREQ=DAILY;INTERVAL=2;UNTIL=20260603",
    );
    let [start, end] = ["20260601T113000", "20260601T123000"]
        .map(|text| my_mail_ical::CalendarTime::parse(text, None).unwrap());
    moved.move_to(&start, &end, &berlin());
    assert_eq!(times(&moved, "2027-01-01"), ["06-02 11:30+60"]);
    // Another time of the same day is no other day: the rule stays, whatever it says.
    let mut moved = series("DTSTART:20260315T100000\nRRULE:FREQ=MONTHLY;BYDAY=2SU;COUNT=3");
    let [start, end] = ["20260315T110000", "20260315T120000"]
        .map(|text| my_mail_ical::CalendarTime::parse(text, None).unwrap());
    moved.move_to(&start, &end, &berlin());
    assert_eq!(
        times(&moved, "2027-01-01"),
        ["03-15 11:00+60", "04-12 11:00+60", "05-10 11:00+60"]
    );
}

#[test]
fn a_rule_that_ends_on_a_day_has_all_of_it() {
    let events = "DTSTART:20261228T023000\nRRULE:FREQ=DAILY;BYHOUR=2,3;UNTIL=20261231";
    assert_eq!(times(&series(events), "2027-01-02").len(), 8);
    cut_is_whole(events, "20261229T023000", "2027-01-02");
}

#[test]
fn a_zone_nobody_knows_is_the_users_at_the_end_of_a_rule_too() {
    // The end is in UTC: read as if it were the clock, the last meeting was missing.
    let events = "DTSTART;TZID=Nobody:20261230T233000\nRRULE:FREQ=DAILY;UNTIL=20270101T223000Z";
    assert_eq!(times(&series(events), "2027-02-01").len(), 3);
    // Written in UTC, the 2:30 before the cut was missing.
    cut_is_whole(
        "DTSTART;TZID=Nobody:20261231T023000\nRRULE:FREQ=WEEKLY;BYHOUR=2,3",
        "20270107T033000",
        "2027-02-01",
    );
}

#[test]
fn an_extra_time_keeps_its_length() {
    cut_is_whole(
        "DTSTART;VALUE=DATE:20261215\nDURATION:P5D\nRDATE;VALUE=PERIOD:20261220T000000/P1D,20270101T000000/P2D",
        "20261220",
        "2027-02-01",
    );
    // The same time twice, once without.
    let events = "DTSTART:20260228T000000\nRDATE;VALUE=PERIOD:20261215T000000/PT1H\nRDATE;VALUE=DATE:20261215";
    assert_eq!(times(&series(events), "2027-01-01")[1], "12-15 00:00+60");
}

#[test]
fn a_length_in_days_stays_one_after_a_cut_and_a_move() {
    // Over the change of the clocks a day has 25 hours.
    let events =
        "DTSTART;TZID=Europe/Berlin:20261010T100000\nDURATION:P1D\nRRULE:FREQ=WEEKLY;COUNT=4";
    assert_eq!(times(&series(events), "2027-01-01")[2], "10-24 10:00+1500");
    cut_is_whole(events, "20261017T080000Z", "2027-01-01");
}

#[test]
fn an_end_that_the_clock_shows_twice_is_kept_as_a_length() {
    let mut whole = series(
        "DTSTART:20261215T023000Z\nDTEND:20261215T033000Z\nRDATE;VALUE=PERIOD:20261025T000000Z/PT1H",
    );
    let before = times(&whole, "2027-01-01");
    assert!(whole.change(id("20261025T000000Z"), &berlin()).is_some());
    assert_eq!(times(&whole, "2027-01-01"), before);
    let mut floating =
        series("DTSTART:20261020T010000\nDTEND:20261020T030000\nRRULE:FREQ=DAILY;COUNT=8");
    let before = times(&floating, "2027-01-01");
    let changed = floating.change(id("20261025T010000"), &berlin()).unwrap();
    changed.set_summary("Longer than it looks");
    assert_eq!(times(&floating, "2027-01-01"), before);
}

#[test]
fn this_and_all_later_ones() {
    // Alone, without the series: it could be neither changed nor left out.
    let alone = "RECURRENCE-ID;RANGE=THISANDFUTURE:20260328T100000\nDTSTART:20260330T100000";
    for events in [alone.to_owned(), format!("SUMMARY:no time\n--\n{alone}")] {
        let mut some = series(&events);
        some.change(id("20260328T100000"), &berlin())
            .unwrap()
            .set_summary("x");
        assert_eq!(times(&some, "2027-01-01").len(), 1);
        assert!(some.leave_out(id("20260328T100000"), &berlin()));
        assert_eq!(times(&some, "2027-01-01"), [""; 0]);
    }
    // The first of them is left out: it was still there.
    let events = "DTSTART:20260601T100000\nRRULE:FREQ=DAILY;COUNT=6\n--\n\
                  RECURRENCE-ID;RANGE=THISANDFUTURE:20260603T100000\nDTSTART:20260603T120000\n--\n\
                  RECURRENCE-ID;RANGE=THISANDFUTURE:20260604T100000\nDTSTART:20260604T150000";
    let mut some = series(events);
    let all = [
        "06-01 10:00+0",
        "06-02 10:00+0",
        "06-03 12:00+0",
        "06-04 15:00+0",
        "06-05 15:00+0",
        "06-06 15:00+0",
    ];
    assert_eq!(times(&some, "2027-01-01"), all);
    // The later ones stay what the second change says.
    assert!(some.leave_out(id("20260603T100000"), &berlin()));
    assert_eq!(times(&some, "2027-01-01"), [&all[..2], &all[3..]].concat());
    assert!(some.leave_out(id("20260604T100000"), &berlin()));
    assert_eq!(times(&some, "2027-01-01"), [&all[..2], &all[4..]].concat());

    // One of them is changed by itself too: the change of the later ones was forgotten.
    let events = format!("{events}\n--\nRECURRENCE-ID:20260604T100000\nDTSTART:20260604T180000");
    let mut one = all;
    one[3] = "06-04 18:00+0";
    assert_eq!(times(&series(&events), "2027-01-01"), one);
    cut_is_whole(&events, "20260604T100000", "2027-01-01");

    // It is moved by a day: the rule for two days goes with it.
    let rules = cut_is_whole(
        "DTSTART:20260601T100000\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=SU,MO;WKST=SU\n--\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20260614T100000\nDTSTART:20260615T120000",
        "20260615T100000",
        "2027-01-01",
    );
    assert_eq!(rules, ["FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TU"]);

    // It is about one the series never had: that was lost in a cut.
    cut_is_whole(
        "DTSTART:20260601T100000\nRRULE:FREQ=WEEKLY\n--\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20260610T100000\nDTSTART:20260610T120000",
        "20260610T100000",
        "2027-01-01",
    );
}

#[test]
fn rules_for_a_month_or_a_year_move_with_all_later_ones() {
    // They have words for the day after too: the second Monday, the last Friday, days of a month and of a year.
    for (rule, first, at, to, written) in [
        (
            "MONTHLY;BYDAY=2MO",
            "20260608",
            "20260713",
            "20260714",
            "FREQ=MONTHLY;BYMONTHDAY=9,10,11,12,13,14,15;BYDAY=TU",
        ),
        (
            "MONTHLY;BYDAY=2MO",
            "20260608",
            "20260713",
            "20260720",
            "FREQ=MONTHLY;BYDAY=3MO",
        ),
        (
            "MONTHLY;BYDAY=-1FR",
            "20260626",
            "20260731",
            "20260730",
            "FREQ=MONTHLY;BYMONTHDAY=-8,-7,-6,-5,-4,-3,-2;BYDAY=TH",
        ),
        (
            "MONTHLY;BYMONTHDAY=-1",
            "20260630",
            "20260731",
            "20260730",
            "FREQ=MONTHLY;BYMONTHDAY=-2",
        ),
        (
            "MONTHLY;BYMONTHDAY=13,20",
            "20260613",
            "20260713",
            "20260715",
            "FREQ=MONTHLY;BYMONTHDAY=15,22",
        ),
        (
            "MONTHLY;BYMONTHDAY=13;BYDAY=FR",
            "20260313",
            "20261113",
            "20261114",
            "FREQ=MONTHLY;BYMONTHDAY=14;BYDAY=SA",
        ),
        (
            "YEARLY;BYMONTH=6;BYDAY=1SU",
            "20260607",
            "20270606",
            "20270607",
            "FREQ=YEARLY;BYMONTH=6;BYMONTHDAY=2,3,4,5,6,7,8;BYDAY=MO",
        ),
        (
            "YEARLY;BYYEARDAY=100,-1",
            "20260410",
            "20261231",
            "20261230",
            "FREQ=YEARLY;BYYEARDAY=-2,99",
        ),
    ] {
        let events = format!(
            "DTSTART:{first}T100000\nRRULE:FREQ={rule}\n--\n\
             RECURRENCE-ID;RANGE=THISANDFUTURE:{at}T100000\nDTSTART:{to}T113000"
        );
        assert_eq!(
            cut_is_whole(&events, &format!("{at}T100000"), "2030-12-31"),
            [written]
        );
    }
    // And for hours, all of them.
    let rules = cut_is_whole(
        "DTSTART:20260601T023000\nRRULE:FREQ=DAILY;BYHOUR=2,10\nRRULE:FREQ=MONTHLY;BYHOUR=20\n--\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20260603T103000\nDTSTART:20260603T113000",
        "20260603T103000",
        "2027-01-01",
    );
    assert_eq!(rules[0], "FREQ=DAILY;BYHOUR=3,11");
    // It begins after the cut, at which there is only an extra time: all became an hour later.
    cut_is_whole(
        "DTSTART:20260331T023000\nRRULE:FREQ=MONTHLY\nRDATE:20261111T023000\n--\n\
         RECURRENCE-ID;RANGE=THISANDFUTURE:20261231T023000\nDTSTART:20261231T033000",
        "20261111T023000",
        "2028-01-01",
    );
}

#[test]
fn what_is_taken_out_is_counted_however_long_the_rule_is() {
    // Used up by the rule, nothing was left to take out what was called off.
    let whole = series(
        "DTSTART:20260228T235959Z\nDTEND:20270101T013000Z\nRRULE:FREQ=MINUTELY\nEXRULE:FREQ=DAILY",
    );
    let window = Window {
        from: "2026-03-01T00:00:00Z".parse().unwrap(),
        until: "2027-03-01T00:00:00Z".parse().unwrap(),
        zone: berlin(),
        most: 40,
    };
    let expansion = whole.expand(&window);
    assert!(expansion.is_cut);
    assert_eq!(expansion.instances.len(), 40);
    for one in &expansion.instances {
        assert!(whole.instance(one.id, &berlin()).is_some(), "{}", one.id);
    }
}

#[test]
fn a_hundred_years_and_an_hour() {
    let mut whole = series("DTSTART:20261025T000000\nDURATION:P36600D");
    let length = |series: &Series| times(series, "2027-01-01");
    let before = length(&whole);
    let _ = whole.change(id("20261025T000000"), &berlin()).unwrap();
    assert_eq!(length(&whole), before);
}

/// Where a country skipped a whole day, what was planned for it is there the day after, and is found.
#[test]
fn a_day_that_never_was() {
    let apia = my_mail_ical::zone_named("Pacific/Apia").unwrap();
    let series = series(
        "DTSTART;TZID=Pacific/Apia:20111223T100000\nRRULE:FREQ=WEEKLY;UNTIL=20120114T000000Z",
    );
    let window = |from: &str| Window {
        from: from.parse().unwrap(),
        until: "2012-02-01T00:00:00Z".parse().unwrap(),
        zone: apia.clone(),
        most: 40,
    };
    let count = |series: &Series, from| series.expand(&window(from)).instances.len();
    let all = series.expand(&window("2011-12-01T00:00:00Z")).instances;
    assert_eq!(all.len(), 4);
    assert_eq!(all[1].id, id("20111230T200000Z"));
    for one in &all {
        assert_eq!(series.instance(one.id, &apia).as_ref(), Some(one));
        let mut without = series.clone();
        assert!(without.leave_out(one.id, &apia));
        assert_eq!(count(&without, "2011-12-01T00:00:00Z"), 3);
    }
    // Also at the start of what is looked at.
    assert_eq!(count(&series, "2011-12-30T19:00:00Z"), 3);
    let (before, after) = series
        .split_at(all[1].id, "n", all[0].time.moments(&apia).unwrap().0, &apia)
        .unwrap();
    assert_eq!(count(&before, "2011-12-01T00:00:00Z"), 1);
    assert_eq!(count(&after, "2011-12-01T00:00:00Z"), 3);
}

/// Changes to "all later ones" that move them by thousands of years: nobody writes them, and nothing may be lost.
#[test]
fn moved_by_thousands_of_years() {
    let own = my_mail_ical::zone_named("Europe/Berlin").unwrap();
    let window = Window {
        from: "2026-03-01T00:00:00Z".parse().unwrap(),
        until: "2027-03-01T00:00:00Z".parse().unwrap(),
        zone: own.clone(),
        most: 40,
    };
    for (rule, planned, start) in [
        (
            "DTSTART;TZID=America/Havana:19700329T000000\nRRULE:FREQ=MONTHLY",
            "99991216",
            "20260328T000000",
        ),
        (
            "DTSTART:00011231T235959Z\nRRULE:FREQ=MONTHLY",
            "99990228",
            "20260228T023000",
        ),
        (
            "DTSTART:19701216T023000Z\nRRULE:FREQ=DAILY;BYMONTHDAY=-1",
            "20271026T000000",
            "19701025T023000Z",
        ),
    ] {
        let text = format!(
            "{rule}\n--\nRECURRENCE-ID;RANGE=THISANDFUTURE:{planned}\nDTSTART;TZID=Europe/Berlin:{start}"
        );
        let series = series(&text);
        let all = series.expand(&window).instances;
        assert!(all.len() > 9);
        let times = |series: &Series| -> Vec<_> {
            let all = series.expand(&window).instances;
            all.iter()
                .map(|one| one.time.moments(&own).unwrap())
                .collect()
        };
        for one in all.iter().take(2) {
            let mut other = series.clone();
            if other.leave_out(one.id, &own) {
                assert_eq!(times(&other).len() + 1, all.len(), "{} of {text}", one.id);
            } else {
                assert_eq!(other, series);
            }
            let mut other = series.clone();
            if other.change(one.id, &own).is_some() {
                assert_eq!(times(&other), times(&series), "{} of {text}", one.id);
            } else {
                assert_eq!(other, series);
            }
            if let Some((before, after)) = series.split_at(one.id, "n", window.from, &own) {
                let mut both = times(&before);
                both.extend(times(&after));
                both.sort_unstable();
                assert_eq!(both, times(&series), "{} of {text}", one.id);
            }
        }
    }
}

/// The first of those that were changed together can go also when the rule finds nothing, however long it is counted.
#[test]
fn the_first_of_all_later_ones_beside_a_rule_without_an_end() {
    let window = |series: &Series| times(series, "2026-06-01");
    for (events, is_done) in [
        (
            "DTSTART:20271216\nRRULE:FREQ=DAILY;BYDAY=MO;BYMONTHDAY=31;BYMONTH=2",
            true,
        ),
        ("DTSTART;VALUE=DATE:99991215", true),
        ("DTSTART:20260327T000000\nRRULE:FREQ=DAILY", true),
        // Two hundred thousand seconds later still nobody knows.
        (
            "DTSTART:20250329T000000Z\nRRULE:FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=31",
            false,
        ),
    ] {
        let named = if is_done {
            "20260320T000000"
        } else {
            "20260320T000000Z"
        };
        let mut one = series(&format!(
            "{events}\n--\nRECURRENCE-ID;RANGE=THISANDFUTURE:{named}\nDTSTART;TZID=Europe/Berlin:20260328T000000"
        ));
        let first = one.changed()[0].occurrence().unwrap().original;
        let first = one.id_of(&first, &berlin()).unwrap();
        let before = one.clone();
        let count = window(&one).len();
        assert!(count > 0);
        assert_eq!(one.leave_out(first, &berlin()), is_done, "{events}");
        if is_done {
            assert_eq!(window(&one).len(), count - 1, "{events}");
        } else {
            assert_eq!(one, before);
        }
    }
}

/// A rule nobody here can read says of no time whether it is one of its own; it is left out for whoever can.
#[test]
fn a_time_is_left_out_of_a_rule_that_cannot_be_read() {
    let time = CalendarTime::Zoned(
        "2026-03-27T10:00".parse().unwrap(),
        "Europe/Berlin".to_owned(),
    );
    let mut odd = series("DTSTART;TZID=Europe/Berlin:20260320T100000\nRRULE:FREQ=WEEKLY;BYDAY=XX");
    let before = odd.clone();
    assert!(!odd.leave_out(id("20260327T090000Z"), &berlin()));
    assert_eq!(odd, before);
    for _ in 0..2 {
        assert!(odd.leave_out_time(&time));
        let repeats = odd.master().unwrap().repeats();
        assert_eq!(repeats.except, std::slice::from_ref(&time), "once");
    }
    assert!(odd.to_calendar().to_text().contains("BYDAY=XX"));
    let mut alone =
        series("RECURRENCE-ID:20260327T090000Z\nDTSTART:20260327T100000Z\nSUMMARY:Alone");
    let before = alone.clone();
    assert!(!alone.leave_out_time(&time));
    assert_eq!(alone, before);
}

#[test]
fn a_series_that_stops_repeating_is_its_first_meeting_alone() {
    let mut weekly = series(
        "DTSTART:20270315T090000Z\nDTEND:20270315T100000Z\nRRULE:FREQ=WEEKLY\nRDATE:20270317T090000Z\n\
         EXDATE:20270322T090000Z\nSUMMARY:Stand-up\n--\nRECURRENCE-ID:20270329T090000Z\n\
         DTSTART:20270329T110000Z\nDTEND:20270329T120000Z\nSUMMARY:Later",
    );
    assert!(weekly.repeats());
    assert!(weekly.stop_repeating());
    assert!(!weekly.repeats());
    assert_eq!(weekly.events().count(), 1);
    let text = weekly.to_calendar().to_text();
    for gone in ["RRULE", "RDATE", "EXDATE", "Later"] {
        assert!(!text.contains(gone), "{gone}");
    }
    assert!(text.contains("DTSTART:20270315T090000Z") && text.contains("Stand-up"));
}
