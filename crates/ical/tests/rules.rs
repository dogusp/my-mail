//! Which days a rule means: every example of RFC 5545 (3.8.5.3) and RFC 7529, and the corners they leave out. A second,
//! independent calculation is in `oracle.rs`.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::series;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use my_mail_ical::{InstanceTime, Rule, RuleError, Series, Window, zone_named};

fn found(series: &Series, most: usize) -> (Vec<String>, bool) {
    let zone = zone_named("America/New_York").unwrap();
    let window = Window {
        from: "1900-01-01T00:00:00Z".parse().unwrap(),
        until: "2200-01-01T00:00:00Z".parse().unwrap(),
        zone: zone.clone(),
        most,
    };
    let expansion = series.expand(&window);
    let show = |time: InstanceTime| match time {
        InstanceTime::AllDay { first, .. } => first.strftime("%Y-%m-%d").to_string(),
        InstanceTime::Timed { start, .. } => zone
            .to_datetime(start)
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
    };
    let times = expansion
        .instances
        .iter()
        .map(|one| show(one.time))
        .collect();
    (times, expansion.is_cut)
}

/// "1997: 9/2-4,7 10/1; 1998: 1/1" as days, all at nine o'clock.
fn days(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    for year in text.split(';') {
        let (year, months) = year.split_once(':').unwrap();
        for month in months.split_whitespace() {
            let (month, days) = month.split_once('/').unwrap();
            for day in days.split(',') {
                let (first, last) = day.split_once('-').unwrap_or((day, day));
                for day in first.parse::<u8>().unwrap()..=last.parse().unwrap() {
                    let year = year.trim();
                    all.push(format!(
                        "{year}-{:02}-{day:02} 09:00",
                        month.parse::<u8>().unwrap()
                    ));
                }
            }
        }
    }
    all
}

/// The first week of 2025 begins in 2024: whoever looks at December sees it.
#[test]
fn a_year_whose_first_week_begins_before_it() {
    let series = series("DTSTART:20240101T090000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;BYDAY=MO");
    let expansion = series.expand(&Window {
        from: "2024-12-01T00:00:00Z".parse().unwrap(),
        until: "2024-12-31T00:00:00Z".parse().unwrap(),
        zone: TimeZone::UTC,
        most: 10,
    });
    let first: Timestamp = "2024-12-30T09:00:00Z".parse().unwrap();
    let there: Vec<_> = expansion.instances.iter().map(|one| one.time).collect();
    assert!(
        matches!(there[..], [InstanceTime::Timed { start, .. }] if start == first),
        "{there:?}"
    );
}

/// The start, the rule, the days, and whether it goes on after them.
const EXAMPLES: &[(&str, &str, &str, bool)] = &[
    ("19970902", "FREQ=DAILY;COUNT=10", "1997: 9/2-11", false),
    (
        "19970902",
        "FREQ=DAILY;UNTIL=19971224T000000Z",
        "1997: 9/2-30 10/1-31 11/1-30 12/1-23",
        false,
    ),
    (
        "19970902",
        "FREQ=DAILY;INTERVAL=2",
        "1997: 9/2,4,6,8,10,12,14,16,18,20,22,24,26,28,30 10/2,4",
        true,
    ),
    (
        "19970902",
        "FREQ=DAILY;INTERVAL=10;COUNT=5",
        "1997: 9/2,12,22 10/2,12",
        false,
    ),
    (
        "19980101",
        "FREQ=YEARLY;UNTIL=20000131T140000Z;BYMONTH=1;BYDAY=SU,MO,TU,WE,TH,FR,SA",
        "1998: 1/1-31; 1999: 1/1-31; 2000: 1/1-31",
        false,
    ),
    (
        "19980101",
        "FREQ=DAILY;UNTIL=20000131T140000Z;BYMONTH=1",
        "1998: 1/1-31; 1999: 1/1-31; 2000: 1/1-31",
        false,
    ),
    (
        "19970902",
        "FREQ=WEEKLY;COUNT=10",
        "1997: 9/2,9,16,23,30 10/7,14,21,28 11/4",
        false,
    ),
    (
        "19970902",
        "FREQ=WEEKLY;UNTIL=19971224T000000Z",
        "1997: 9/2,9,16,23,30 10/7,14,21,28 11/4,11,18,25 12/2,9,16,23",
        false,
    ),
    (
        "19970902",
        "FREQ=WEEKLY;INTERVAL=2;WKST=SU",
        "1997: 9/2,16,30 10/14,28 11/11,25 12/9,23; 1998: 1/6,20 2/3,17",
        true,
    ),
    (
        "19970902",
        "FREQ=WEEKLY;UNTIL=19971007T000000Z;WKST=SU;BYDAY=TU,TH",
        "1997: 9/2,4,9,11,16,18,23,25,30 10/2",
        false,
    ),
    (
        "19970902",
        "FREQ=WEEKLY;COUNT=10;WKST=SU;BYDAY=TU,TH",
        "1997: 9/2,4,9,11,16,18,23,25,30 10/2",
        false,
    ),
    (
        "19970901",
        "FREQ=WEEKLY;INTERVAL=2;UNTIL=19971224T000000Z;WKST=SU;BYDAY=MO,WE,FR",
        "1997: 9/1,3,5,15,17,19,29 10/1,3,13,15,17,27,29,31 11/10,12,14,24,26,28 12/8,10,12,22",
        false,
    ),
    (
        "19970902",
        "FREQ=WEEKLY;INTERVAL=2;COUNT=8;WKST=SU;BYDAY=TU,TH",
        "1997: 9/2,4,16,18,30 10/2,14,16",
        false,
    ),
    (
        "19970905",
        "FREQ=MONTHLY;COUNT=10;BYDAY=1FR",
        "1997: 9/5 10/3 11/7 12/5; 1998: 1/2 2/6 3/6 4/3 5/1 6/5",
        false,
    ),
    (
        "19970905",
        "FREQ=MONTHLY;UNTIL=19971224T000000Z;BYDAY=1FR",
        "1997: 9/5 10/3 11/7 12/5",
        false,
    ),
    (
        "19970907",
        "FREQ=MONTHLY;INTERVAL=2;COUNT=10;BYDAY=1SU,-1SU",
        "1997: 9/7,28 11/2,30; 1998: 1/4,25 3/1,29 5/3,31",
        false,
    ),
    (
        "19970922",
        "FREQ=MONTHLY;COUNT=6;BYDAY=-2MO",
        "1997: 9/22 10/20 11/17 12/22; 1998: 1/19 2/16",
        false,
    ),
    (
        "19970928",
        "FREQ=MONTHLY;BYMONTHDAY=-3",
        "1997: 9/28 10/29 11/28 12/29; 1998: 1/29 2/26",
        true,
    ),
    (
        "19970902",
        "FREQ=MONTHLY;COUNT=10;BYMONTHDAY=2,15",
        "1997: 9/2,15 10/2,15 11/2,15 12/2,15; 1998: 1/2,15",
        false,
    ),
    (
        "19970930",
        "FREQ=MONTHLY;COUNT=10;BYMONTHDAY=1,-1",
        "1997: 9/30 10/1,31 11/1,30 12/1,31; 1998: 1/1,31 2/1",
        false,
    ),
    (
        "19970910",
        "FREQ=MONTHLY;INTERVAL=18;COUNT=10;BYMONTHDAY=10,11,12,13,14,15",
        "1997: 9/10-15; 1999: 3/10-13",
        false,
    ),
    (
        "19970902",
        "FREQ=MONTHLY;INTERVAL=2;BYDAY=TU",
        "1997: 9/2,9,16,23,30 11/4,11,18,25; 1998: 1/6,13,20,27 3/3,10,17,24,31",
        true,
    ),
    (
        "19970610",
        "FREQ=YEARLY;COUNT=10;BYMONTH=6,7",
        "1997: 6/10 7/10; 1998: 6/10 7/10; 1999: 6/10 7/10; 2000: 6/10 7/10; 2001: 6/10 7/10",
        false,
    ),
    (
        "19970310",
        "FREQ=YEARLY;INTERVAL=2;COUNT=10;BYMONTH=1,2,3",
        "1997: 3/10; 1999: 1/10 2/10 3/10; 2001: 1/10 2/10 3/10; 2003: 1/10 2/10 3/10",
        false,
    ),
    (
        "19970101",
        "FREQ=YEARLY;INTERVAL=3;COUNT=10;BYYEARDAY=1,100,200",
        "1997: 1/1 4/10 7/19; 2000: 1/1 4/9 7/18; 2003: 1/1 4/10 7/19; 2006: 1/1",
        false,
    ),
    (
        "19970519",
        "FREQ=YEARLY;BYDAY=20MO",
        "1997: 5/19; 1998: 5/18; 1999: 5/17",
        true,
    ),
    (
        "19970512",
        "FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO",
        "1997: 5/12; 1998: 5/11; 1999: 5/17",
        true,
    ),
    (
        "19970313",
        "FREQ=YEARLY;BYMONTH=3;BYDAY=TH",
        "1997: 3/13,20,27; 1998: 3/5,12,19,26; 1999: 3/4,11,18,25",
        true,
    ),
    (
        "19970605",
        "FREQ=YEARLY;BYDAY=TH;BYMONTH=6,7,8",
        "1997: 6/5,12,19,26 7/3,10,17,24,31 8/7,14,21,28; 1998: 6/4,11,18,25 7/2,9,16,23,30 8/6,13,20,27; 1999: 6/3,10,17,24 7/1,8,15,22,29 8/5,12,19,26",
        true,
    ),
    (
        "19970913",
        "FREQ=MONTHLY;BYDAY=SA;BYMONTHDAY=7,8,9,10,11,12,13",
        "1997: 9/13 10/11 11/8 12/13; 1998: 1/10 2/7 3/7 4/11 5/9 6/13",
        true,
    ),
    (
        "19961105",
        "FREQ=YEARLY;INTERVAL=4;BYMONTH=11;BYDAY=TU;BYMONTHDAY=2,3,4,5,6,7,8",
        "1996: 11/5; 2000: 11/7; 2004: 11/2",
        true,
    ),
    (
        "19970904",
        "FREQ=MONTHLY;COUNT=3;BYDAY=TU,WE,TH;BYSETPOS=3",
        "1997: 9/4 10/7 11/6",
        false,
    ),
    (
        "19970929",
        "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-2",
        "1997: 9/29 10/30 11/27 12/30; 1998: 1/29 2/26 3/30",
        true,
    ),
    (
        "19970805",
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
        "1997: 8/5,10,19,24",
        false,
    ),
    (
        "19970805",
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
        "1997: 8/5,17,19,31",
        false,
    ),
    (
        "20070115",
        "FREQ=MONTHLY;BYMONTHDAY=15,30;COUNT=5",
        "2007: 1/15,30 2/15 3/15,30",
        false,
    ),
    // RFC 7529: a day that is not there is left out, or the one before or after is taken.
    (
        "20140131",
        "FREQ=MONTHLY;COUNT=4",
        "2014: 1/31 3/31 5/31 7/31",
        false,
    ),
    (
        "20140131",
        "RSCALE=GREGORIAN;FREQ=MONTHLY;SKIP=BACKWARD;COUNT=4",
        "2014: 1/31 2/28 3/31 4/30",
        false,
    ),
    (
        "20140131",
        "RSCALE=GREGORIAN;FREQ=MONTHLY;SKIP=FORWARD;COUNT=4",
        "2014: 1/31 3/1,31 5/1",
        false,
    ),
    (
        "20160229",
        "RSCALE=GREGORIAN;FREQ=YEARLY;SKIP=FORWARD;COUNT=5",
        "2016: 2/29; 2017: 3/1; 2018: 3/1; 2019: 3/1; 2020: 2/29",
        false,
    ),
    (
        "20160229",
        "FREQ=YEARLY;COUNT=3",
        "2016: 2/29; 2020: 2/29; 2024: 2/29",
        false,
    ),
    // The start is always the first, also where the rule does not mean it.
    (
        "20261216",
        "FREQ=WEEKLY;BYDAY=TU;COUNT=3",
        "2026: 12/16,22,29",
        false,
    ),
    // Week 53 is only in long years, and reaches into the next.
    (
        "20201228",
        "FREQ=YEARLY;BYWEEKNO=53;BYDAY=MO,SU;COUNT=4",
        "2020: 12/28; 2021: 1/3; 2026: 12/28; 2027: 1/3",
        false,
    ),
];

#[test]
fn the_examples_of_the_standard() {
    for (start, rule, expected, goes_on) in EXAMPLES {
        let expected = days(expected);
        let series = series(&format!(
            "DTSTART;TZID=America/New_York:{start}T090000\nRRULE:{rule}"
        ));
        let most = if *goes_on { expected.len() } else { 1000 };
        let (days, is_cut) = found(&series, most);
        assert_eq!(days, expected, "{start} {rule}");
        assert_eq!(is_cut, *goes_on, "{start} {rule}");
    }
}

#[test]
fn friday_the_13th_without_the_first_day() {
    let series = series(
        "DTSTART;TZID=America/New_York:19970902T090000\nEXDATE;TZID=America/New_York:19970902T090000\n\
         RRULE:FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
    );
    let expected = days("1998: 2/13 3/13 11/13; 1999: 8/13; 2000: 10/13");
    assert_eq!(found(&series, 5).0, expected);
}

#[test]
fn the_examples_within_a_day() {
    let times = |rule: &str, most: usize| {
        let series = series(&format!(
            "DTSTART;TZID=America/New_York:19970902T090000\nRRULE:{rule}"
        ));
        let (times, _) = found(&series, most);
        times
            .iter()
            .map(|time| time[8..].to_owned())
            .collect::<Vec<_>>()
    };
    // The standard's own answer is 09:00, 12:00, 15:00; its rule ends at 17:00 UTC, which is 13:00 there.
    assert_eq!(
        times("FREQ=HOURLY;INTERVAL=3;UNTIL=19970902T170000Z", 99),
        ["02 09:00", "02 12:00"]
    );
    assert_eq!(
        times("FREQ=HOURLY;INTERVAL=3;UNTIL=19970902T210000Z", 99),
        ["02 09:00", "02 12:00", "02 15:00"]
    );
    assert_eq!(
        times("FREQ=MINUTELY;INTERVAL=15;COUNT=6", 99),
        [
            "02 09:00", "02 09:15", "02 09:30", "02 09:45", "02 10:00", "02 10:15"
        ]
    );
    assert_eq!(
        times("FREQ=MINUTELY;INTERVAL=90;COUNT=4", 99),
        ["02 09:00", "02 10:30", "02 12:00", "02 13:30"]
    );
    let both = [
        times(
            "FREQ=DAILY;BYHOUR=9,10,11,12,13,14,15,16;BYMINUTE=0,20,40",
            50,
        ),
        times(
            "FREQ=MINUTELY;INTERVAL=20;BYHOUR=9,10,11,12,13,14,15,16",
            50,
        ),
    ];
    assert_eq!(both[0], both[1]);
    assert_eq!(
        (both[0][23].as_str(), both[0][24].as_str()),
        ("02 16:40", "03 09:00")
    );
}

/// Weeks as ISO 8601 counts them, also the last ones of a year, which `dateutil` counts wrongly.
#[test]
fn week_numbers_are_those_of_iso_8601() {
    for week in [1, 2, 26, 51, 52, 53, -1, -2, -52, -53] {
        let series = series(&format!(
            "DTSTART;VALUE=DATE:19700101\nRRULE:FREQ=YEARLY;BYWEEKNO={week};BYDAY=MO,TH,SU;UNTIL=20691201"
        ));
        let (found, _) = found(&series, 1000);
        let mut expected = vec!["1970-01-01".to_owned()];
        let mut day: Date = "1970-01-02".parse().unwrap();
        while day < "2069-12-02".parse().unwrap() {
            let iso = day.iso_week_date();
            let length: i32 = if iso.in_long_year() { 53 } else { 52 };
            let wanted = if week > 0 { week } else { length + 1 + week };
            let is_day = matches!(day.weekday().to_monday_one_offset(), 1 | 4 | 7);
            if is_day && i32::from(iso.week()) == wanted {
                expected.push(day.to_string());
            }
            day = day.tomorrow().unwrap();
        }
        assert_eq!(found, expected, "week {week}");
    }
}

#[test]
fn dates_are_added_and_left_out() {
    let days = |lines: &str| found(&series(lines), 100);
    let one = "DTSTART;VALUE=DATE:20261201\n";
    assert_eq!(
        days(&format!("{one}RDATE;VALUE=DATE:20261205,20261203\nRDATE;VALUE=DATE:20261203\nEXDATE;VALUE=DATE:20261205")).0,
        ["2026-12-01", "2026-12-03"]
    );
    // A day left out of something with a time: every one on it. Outlook and others write it so.
    let (times, _) = days(
        "DTSTART:20261201T140000Z\nRRULE:FREQ=DAILY;COUNT=3\nEXDATE;VALUE=DATE:20261202\n\
         RDATE;VALUE=PERIOD:20261210T140000Z/PT2H,20261211T140000Z/20261211T150000Z",
    );
    assert_eq!(
        times,
        [
            "2026-12-01 09:00",
            "2026-12-03 09:00",
            "2026-12-10 09:00",
            "2026-12-11 09:00"
        ]
    );
    // The same moment in another zone.
    let (times, _) = days(
        "DTSTART;TZID=America/New_York:20261201T090000\nRRULE:FREQ=DAILY;COUNT=2\nEXDATE;TZID=Europe/Berlin:20261202T150000",
    );
    assert_eq!(times, ["2026-12-01 09:00"]);
}

#[test]
fn what_is_no_rule_is_said_and_the_event_stays() {
    for text in [
        "",
        "COUNT=3",
        "FREQ=NEVER",
        "FREQ=DAILY;INTERVAL=x",
        "FREQ=DAILY;BYHOUR=24",
        "FREQ=DAILY;BYDAY=XX",
        "FREQ=YEARLY;BYDAY=54MO",
        "FREQ=DAILY;COUNT=x",
        "FREQ=DAILY;UNTIL=x",
    ] {
        assert_eq!(Rule::parse(text), Err(RuleError::Invalid), "{text}");
    }
    // Every 0 days is written by some, and means every one.
    assert_eq!(
        Rule::parse("FREQ=DAILY;INTERVAL=0"),
        Rule::parse("FREQ=DAILY")
    );
    assert_eq!(
        Rule::parse("RSCALE=CHINESE;FREQ=YEARLY"),
        Err(RuleError::OtherCalendar)
    );
    let series = series("DTSTART;VALUE=DATE:20130210\nRRULE:RSCALE=CHINESE;FREQ=YEARLY");
    assert_eq!(
        series.master().unwrap().repeats().problem,
        Some(RuleError::OtherCalendar)
    );
    assert_eq!(found(&series, 10).0, ["2013-02-10"]);
}

#[test]
fn a_rule_is_written_as_it_is_understood() {
    for text in [
        "FREQ=DAILY",
        "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
        "FREQ=MONTHLY;UNTIL=19971224T000000Z;BYDAY=-2MO,1FR",
        "FREQ=YEARLY;UNTIL=20271224;BYMONTH=1,12;BYMONTHDAY=-1;BYSETPOS=-1",
        "RSCALE=GREGORIAN;FREQ=MONTHLY;BYMONTHDAY=31;SKIP=BACKWARD",
    ] {
        let rule = Rule::parse(text).unwrap();
        let written = rule.to_string();
        assert_eq!(Rule::parse(&written).unwrap(), rule, "{written}");
        let mut parts: Vec<&str> = written.split(';').collect();
        let mut expected: Vec<&str> = text.split(';').collect();
        parts.sort_unstable();
        expected.sort_unstable();
        assert_eq!(parts, expected);
    }
    // Small letters, spaces, an empty part and the start of a week as others write it.
    let rule = Rule::parse("freq=weekly; byday=mo ,+1TU;;interval=1").map(|rule| rule.to_string());
    assert!(rule.is_ok(), "{rule:?}");
}

#[test]
fn clock_changes() {
    let at = |lines: &str| {
        let window = Window {
            from: "2027-01-01T00:00:00Z".parse().unwrap(),
            until: "2028-01-01T00:00:00Z".parse().unwrap(),
            zone: TimeZone::UTC,
            most: 100,
        };
        let expansion = series(lines).expand(&window);
        let moments = expansion
            .instances
            .iter()
            .map(|one| one.time.moments(&TimeZone::UTC).unwrap());
        moments
            .map(|(start, end)| (start.to_string(), (end - start).as_mins()))
            .collect::<Vec<_>>()
    };
    let is = |start: &str, minutes: i64| (start.to_owned(), minutes);
    // 02:30 is not there on 28 March: it is at 03:30, not left out.
    let spring =
        at("DTSTART;TZID=Europe/Berlin:20270327T023000\nDURATION:PT1H\nRRULE:FREQ=DAILY;COUNT=3");
    assert_eq!(spring.len(), 3);
    assert_eq!(spring[1], is("2027-03-28T01:30:00Z", 60));
    assert_eq!(spring[2], is("2027-03-29T00:30:00Z", 60));
    // 02:30 is there twice on 31 October: the first is meant (RFC 5545 3.3.5).
    let autumn = at(
        "DTSTART;TZID=Europe/Berlin:20271030T023000\nDTEND;TZID=Europe/Berlin:20271030T033000\nRRULE:FREQ=DAILY;COUNT=3",
    );
    assert_eq!(autumn[1], is("2027-10-31T00:30:00Z", 60));
    assert_eq!(autumn[2], is("2027-11-01T01:30:00Z", 60));
    // A night is an hour longer by its length in days, and as long as ever by its length in hours.
    let day = "DTSTART;TZID=Europe/Berlin:20271030T120000\nRRULE:FREQ=DAILY;COUNT=1\nDURATION:";
    assert_eq!(at(&format!("{day}P1D"))[0].1, 25 * 60);
    assert_eq!(at(&format!("{day}PT24H"))[0].1, 24 * 60);
}

#[test]
fn a_window_far_from_the_start_is_found_at_once() {
    let started = std::time::Instant::now();
    for rule in [
        "FREQ=DAILY",
        "FREQ=WEEKLY;BYDAY=MO,WE",
        "FREQ=MONTHLY;BYDAY=-1FR",
        "FREQ=YEARLY",
        "FREQ=HOURLY",
        "FREQ=MINUTELY;INTERVAL=7",
        "FREQ=SECONDLY;INTERVAL=11",
    ] {
        let series = series(&format!(
            "DTSTART;TZID=Europe/Berlin:19700105T090000\nRRULE:{rule}"
        ));
        let from: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();
        let window = Window {
            from,
            until: from + SignedDuration::from_hours(24 * 366),
            zone: TimeZone::UTC,
            most: 20,
        };
        let expansion = series.expand(&window);
        assert!(!expansion.instances.is_empty(), "{rule}");
        assert!(
            expansion
                .instances
                .iter()
                .all(|one| one.time.moments(&TimeZone::UTC).unwrap().1 >= from)
        );
    }
    assert!(started.elapsed().as_secs() < 5);
}

/// Only as many are counted as are asked for, and they are the first ones whatever was changed about them.
#[test]
fn the_first_of_many() {
    let mut series = series(
        "DTSTART:20261201T100000Z\nDURATION:PT2H\nRRULE:FREQ=MINUTELY\nRRULE:FREQ=MINUTELY;INTERVAL=7\nEXDATE:20261210T100100Z,20261210T100200Z",
    );
    let berlin = common::berlin();
    let moved = "20261210T100300Z".parse().unwrap();
    let event = series.change(moved, &berlin).unwrap();
    let late = my_mail_ical::CalendarTime::parse("20261210T190000Z", None).unwrap();
    event.set_time(&late, &late);
    let window = |most| Window {
        from: "2026-12-10T12:00:00Z".parse().unwrap(),
        until: "2026-12-12T00:00:00Z".parse().unwrap(),
        zone: berlin.clone(),
        most,
    };
    let few = series.expand(&window(150));
    let many = series.expand(&window(100_000));
    assert!(few.is_cut && !many.is_cut);
    assert_eq!(few.instances[..], many.instances[..150]);
    // Two hours before the window until its end, without the three that were taken out or moved, and that one.
    assert_eq!(many.instances.len(), 38 * 60 - 1 - 3 + 1);
}
