//! Changing series: one occurrence, one and all later ones, all of them.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, berlin, calendar, series, times};
use my_mail_ical::{CalendarTime, InstanceId, Series, Source, Trigger};

fn local(text: &str) -> CalendarTime {
    CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
}

fn id(series: &Series, text: &str) -> InstanceId {
    series.id_of(&local(text), &berlin()).unwrap()
}

const WEEKLY: &str = "SUMMARY:Choir\nDTSTAMP:20261101T000000Z\nDTSTART;TZID=Europe/Berlin:20261201T180000\n\
    DTEND;TZID=Europe/Berlin:20261201T190000\nRRULE:FREQ=WEEKLY;COUNT=6\nEXDATE;TZID=Europe/Berlin:20261208T180000\n\
    X-OTHER:1";

/// Written and read once more, as it comes back from the server.
fn again(series: &Series) -> Series {
    let text = series.to_calendar().to_text();
    let mut calendar = my_mail_ical::Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(calendar.series.len(), 1);
    calendar.series.remove(0)
}

fn winter(series: &Series) -> Vec<String> {
    times(&again(series), "2026-11-01", "2027-03-01")
}

#[test]
fn one_is_changed_and_changed_back() {
    let mut series = series(WEEKLY);
    let before = winter(&series);
    assert_eq!(before.len(), 5);
    let one = id(&series, "20261215T180000");
    let event = series.change(one, &berlin()).unwrap();
    assert_eq!(
        (event.summary(), event.start()),
        ("Choir".to_owned(), Some(local("20261215T180000")))
    );
    assert!(
        event.component().property("RRULE").is_none()
            && event.component().property("EXDATE").is_none()
    );
    event.set_summary("Dress rehearsal");
    event.set_time(&local("20261216T200000"), &local("20261216T213000"));
    assert_eq!(
        winter(&series),
        [
            "12-01 18:00-19:00",
            "12-16 20:00-21:30",
            "12-22 18:00-19:00",
            "12-29 18:00-19:00",
            "01-05 18:00-19:00"
        ]
    );
    // It is still the one of the 15th.
    let kept = again(&series);
    let instance = kept.instance(one, &berlin()).unwrap();
    assert_eq!(
        kept.event_of(instance.source).unwrap().summary(),
        "Dress rehearsal"
    );
    assert!(series.revert(one, &berlin()) && !series.revert(one, &berlin()));
    assert_eq!(winter(&series), before);

    assert!(
        series
            .change(id(&series, "20261208T180000"), &berlin())
            .is_none(),
        "it was left out"
    );
    assert!(
        series
            .change(id(&series, "20261215T170000"), &berlin())
            .is_none(),
        "there never was one"
    );
}

#[test]
fn ones_are_left_out() {
    let mut series = series(WEEKLY);
    let one = id(&series, "20261215T180000");
    series
        .change(one, &berlin())
        .unwrap()
        .set_summary("Changed");
    assert!(series.leave_out(one, &berlin()));
    assert!(!series.leave_out(one, &berlin()));
    assert_eq!(series.changed().len(), 0);
    assert!(
        series.leave_out(id(&series, "20261201T180000"), &berlin()),
        "also the first"
    );
    assert_eq!(
        winter(&series),
        [
            "12-22 18:00-19:00",
            "12-29 18:00-19:00",
            "01-05 18:00-19:00"
        ]
    );
}

#[test]
fn a_series_is_moved_with_all_that_belongs_to_it() {
    let mut series = series(&WEEKLY.replace("COUNT=6", "BYDAY=TU;UNTIL=20270105T170000Z"));
    series
        .change(id(&series, "20261215T180000"), &berlin())
        .unwrap()
        .set_summary("Changed");
    series.move_to(
        &local("20261202T193000"),
        &local("20261202T203000"),
        &berlin(),
    );
    assert_eq!(
        winter(&series),
        [
            "12-02 19:30-20:30",
            // This one was changed and has its own time.
            "12-15 18:00-19:00",
            "12-23 19:30-20:30",
            "12-30 19:30-20:30",
            "01-06 19:30-20:30"
        ]
    );
    assert_eq!(series.changed().len(), 1);

    let mut whole = common::series(
        "DTSTART;TZID=Europe/Berlin:20261201T180000\nRRULE:FREQ=DAILY;COUNT=3\nEXDATE;TZID=Europe/Berlin:20261202T180000",
    );
    let day = |text: &str| CalendarTime::Day(text.parse().unwrap());
    whole.move_to(&day("2026-12-24"), &day("2026-12-25"), &berlin());
    assert_eq!(
        times(&again(&whole), "2026-12-01", "2027-01-01"),
        ["12-24..12-24", "12-26..12-26"]
    );
}

#[test]
fn a_series_ends_before_one() {
    let mut series = series(WEEKLY);
    assert!(
        !series.end_before(id(&series, "20261201T180000"), &berlin()),
        "nothing would be left"
    );
    assert!(series.end_before(id(&series, "20261222T180000"), &berlin()));
    assert_eq!(winter(&series), ["12-01 18:00-19:00", "12-15 18:00-19:00"]);
}

#[test]
fn a_series_is_cut_in_two() {
    let mut series = series(WEEKLY);
    let all = winter(&series);
    series
        .change(id(&series, "20261229T180000"), &berlin())
        .unwrap()
        .set_summary("Party");
    let cut = id(&series, "20261222T180000");
    let (before, after) = series
        .split_at(cut, "two", at("2026-12-20T00:00:00Z"), &berlin())
        .unwrap();
    assert_eq!(
        (before.uid(), after.uid()),
        ("one".to_owned(), "two".to_owned())
    );
    assert_eq!((before.changed().len(), after.changed().len()), (0, 1));
    assert_eq!(after.changed()[0].uid(), "two");
    assert_eq!(
        after
            .master()
            .unwrap()
            .component()
            .property("X-OTHER")
            .unwrap()
            .value(),
        "1"
    );
    let (first, second) = (winter(&before), winter(&after));
    assert_eq!([&first[..], &second[..]].concat(), all);
    assert_eq!((first.len(), second.len()), (2, 3));
    assert!(
        series
            .split_at(
                id(&series, "20261201T180000"),
                "x",
                at("2026-12-20T00:00:00Z"),
                &berlin()
            )
            .is_none()
    );
}

/// "This and all following", as Exchange and Apple can write it.
#[test]
fn one_and_all_later_ones() {
    let text = format!(
        "{WEEKLY}\nEND:VEVENT\nBEGIN:VEVENT\nUID:one\nSUMMARY:Later\nRECURRENCE-ID;RANGE=THISANDFUTURE;TZID=Europe/Berlin:20261222T180000\n\
         DTSTART;TZID=Europe/Berlin:20261222T193000\nDTEND;TZID=Europe/Berlin:20261222T200000\n\
         END:VEVENT\nBEGIN:VEVENT\nUID:one\nSUMMARY:Single\nRECURRENCE-ID:20261229T170000Z\nDTSTART:20261229T080000Z\nDTEND:20261229T090000Z"
    );
    let mut series = series(&text);
    assert_eq!(
        winter(&series),
        [
            "12-01 18:00-19:00",
            "12-15 18:00-19:00",
            "12-22 19:30-20:00",
            "12-29 09:00-10:00",
            "01-05 19:30-20:00"
        ]
    );
    let last = id(&series, "20270105T180000");
    let source = series.instance(last, &berlin()).unwrap().source;
    assert_eq!(series.event_of(source).unwrap().summary(), "Later");
    assert_ne!(source, Source::Master);
    // Changing one of the later ones changes only that one.
    series.change(last, &berlin()).unwrap().set_summary("Last");
    let all = winter(&series);
    assert_eq!(all[4], "01-05 19:30-20:00");
    assert_eq!(series.changed().len(), 3);
}

#[test]
fn a_changed_one_of_a_series_without_a_name() {
    let mut calendar = my_mail_ical::Calendar::read(
        b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261201T100000Z\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT\nEND:VCALENDAR",
    )
    .unwrap();
    let mut series = calendar.series.remove(0);
    let one = "20261202T100000Z".parse().unwrap();
    series
        .change(one, &berlin())
        .unwrap()
        .set_summary("Changed");
    let series = again(&series);
    let source = series.instance(one, &berlin()).unwrap().source;
    assert_eq!(series.event_of(source).unwrap().summary(), "Changed");
}

#[test]
fn an_occurrence_of_a_series_nobody_has() {
    let series = series(
        "RECURRENCE-ID;TZID=Europe/Berlin:20261222T180000\nDTSTART;TZID=Europe/Berlin:20261222T193000\nDURATION:PT1H",
    );
    assert!(series.master().is_none() && series.any().is_some());
    assert_eq!(winter(&series), ["12-22 19:30-20:30"]);
    let mut gone = series.clone();
    assert!(gone.leave_out(id(&series, "20261222T180000"), &berlin()));
    assert!(gone.any().is_none());
}

#[test]
fn where_a_series_begins_and_ends() {
    let bounds = |series: &Series| {
        let (start, end) = series.bounds(&berlin()).unwrap();
        (start.to_string(), end.map(|end| end.to_string()))
    };
    let is = |start: &str, end: &str| (start.to_owned(), Some(end.to_owned()));
    assert_eq!(
        bounds(&series(WEEKLY)),
        is("2026-12-01T17:00:00Z", "2027-01-05T18:00:00Z")
    );
    assert_eq!(
        bounds(&series("DTSTART;VALUE=DATE:20261201")),
        is("2026-11-30T23:00:00Z", "2026-12-01T23:00:00Z")
    );
    let endless = series("DTSTART:20261201T100000Z\nRRULE:FREQ=DAILY");
    assert_eq!(bounds(&endless), ("2026-12-01T10:00:00Z".to_owned(), None));
    assert!(series("SUMMARY:x").bounds(&berlin()).is_none());
}

#[test]
fn a_long_event_is_in_the_window_it_reaches_into() {
    let series =
        series("DTSTART;VALUE=DATE:20261001\nDTEND;VALUE=DATE:20270201\nRRULE:FREQ=YEARLY");
    assert_eq!(times(&series, "2027-01-10", "2027-01-11"), ["10-01..01-31"]);
    assert_eq!(times(&series, "2027-02-01", "2027-10-01"), [""; 0]);
}

#[test]
fn whole_days_are_those_where_the_user_is() {
    let series = series("DTSTART;VALUE=DATE:20261224\nRRULE:FREQ=DAILY;COUNT=2");
    let day = InstanceId::Day("2026-12-25".parse().unwrap());
    assert_eq!(day.to_string().parse(), Ok(day));
    let instance = series.instance(day, &berlin()).unwrap();
    assert_eq!(
        instance.time.moments(&berlin()).unwrap().0,
        at("2026-12-24T23:00:00Z")
    );
    let tokyo = my_mail_ical::zone_named("Asia/Tokyo").unwrap();
    assert_eq!(
        instance.time.moments(&tokyo).unwrap().0,
        at("2026-12-24T15:00:00Z")
    );
}

#[test]
fn reminders_ring_at_their_moment() {
    let calendar = calendar("clients/fastmail.ics");
    let series = &calendar.series[0];
    let instance = &series
        .expand(&common::window("2027-01-01", "2027-02-01"))
        .instances[0];
    let (start, end) = instance.time.moments(&berlin()).unwrap();
    let ring = |trigger: Trigger| trigger.moment(start, end).unwrap();
    let alarm = &series.master().unwrap().alarms()[0];
    assert_eq!(
        ring(alarm.trigger),
        at("2027-01-31T15:25:00Z"),
        "five minutes before the end"
    );
    assert_eq!(
        ring(Trigger::minutes_before(90)),
        at("2027-01-31T12:30:00Z")
    );
    assert_eq!(
        ring(Trigger::At(at("2027-01-01T00:00:00Z"))),
        at("2027-01-01T00:00:00Z")
    );
}
