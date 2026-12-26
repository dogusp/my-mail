//! Events of files on their way into a calendar.

use std::fmt::Write as _;

use my_mail_ical::Calendar;
use my_mail_model::{CountedBy, EventTime, RepeatOn};

use super::*;

const ZONE: &str = "Europe/Berlin";

fn can(invitations: Invitations, telling_is_a_choice: bool) -> CalendarAbilities {
    CalendarAbilities {
        invitations,
        telling_is_a_choice,
        free_busy: true,
        colleagues_calendars: true,
        cancel_message: true,
        propose_time: true,
        categories: true,
        private: true,
        shared_reminders: true,
        reminders: None,
        files: true,
        new_calendars: true,
        show_as: vec![ShowAs::Free, ShowAs::Busy, ShowAs::Tentative],
    }
}

fn habits(rich_text: bool) -> CalendarHabits {
    CalendarHabits {
        counted_by: CountedBy::Us,
        short_months: ShortMonths::None,
        series_change_resets: false,
        rich_text,
        moves_files: false,
    }
}

type Brought = Result<(Vec<BroughtEvent>, Vec<EventLoss>), Refusal>;

fn brought_by(events: &str, can: &CalendarAbilities, rich_text: bool) -> Brought {
    let text = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t\r\n{}\r\nEND:VCALENDAR\r\n",
        events.trim().replace('\n', "\r\n")
    );
    let calendar = Calendar::read(text.as_bytes()).unwrap();
    let zone = TimeZone::get(ZONE).unwrap();
    let addresses = [Address::mailbox("me@example.com")];
    let into = BroughtInto {
        can,
        habits: habits(rich_text),
        addresses: &addresses,
        zone: &zone,
    };
    bring_event(&calendar.series[0], &into)
}

fn brought(events: &str) -> (Vec<BroughtEvent>, Vec<EventLoss>) {
    brought_by(events, &can(Invitations::ByServer, true), true).unwrap()
}

fn event(lines: &str) -> String {
    format!(
        "BEGIN:VEVENT\nUID:1\nDTSTART;TZID={ZONE}:20250303T100000\nDTEND;TZID={ZONE}:20250303T110000\nSUMMARY:Regatta\n{lines}\nEND:VEVENT"
    )
}

fn words(event: &BroughtEvent) -> &str {
    event.draft.says.description.as_ref().unwrap().as_str()
}

#[test]
fn a_plain_event_comes_in_whole() {
    let (events, losses) = brought(&event("LOCATION:Lake\nDESCRIPTION:Bring the oars"));
    assert_eq!(losses, []);
    let [one] = &events[..] else {
        panic!("{events:?}")
    };
    let says = &one.draft.says;
    assert_eq!(says.title.as_deref(), Some("Regatta"));
    assert_eq!(says.place.as_deref(), Some("Lake"));
    assert_eq!(words(one), "Bring the oars");
    assert_eq!((&says.people, says.online), (&None, None));
    assert!(one.off.is_empty() && one.apart.is_empty());
    assert_eq!(one.draft.time.first_day().to_string(), "2025-03-03");
}

const MEETING: &str = "ORGANIZER;CN=Me:mailto:me@example.com\nATTENDEE;CN=Ben Ray:mailto:ben@example.com\nATTENDEE:mailto:me@example.com";

#[test]
fn guests_stay_only_where_nobody_hears_of_it() {
    for (invitations, is_a_choice, stay) in [
        (Invitations::ByServer, true, true),
        (Invitations::ByMail, false, true),
        (Invitations::ByServer, false, false),
        (Invitations::Unknown, true, false),
        (Invitations::Undecided, true, false),
    ] {
        let can = can(invitations, is_a_choice);
        let (events, losses) = brought_by(&event(MEETING), &can, true).unwrap();
        assert_eq!(losses, [], "{invitations:?}");
        let guests = events[0].draft.says.people.as_ref();
        let guests: Vec<_> = guests.into_iter().flatten().collect();
        let names: Vec<_> = guests.iter().map(|who| who.address.as_str()).collect();
        if stay {
            assert_eq!(names, ["ben@example.com"], "{invitations:?}");
            assert_eq!(words(&events[0]), "");
        } else {
            assert!(names.is_empty(), "{invitations:?}");
            assert_eq!(words(&events[0]), "Ben Ray <ben@example.com>");
        }
    }
}

#[test]
fn the_people_of_somebody_elses_meeting_are_only_named() {
    let lines = "ORGANIZER;CN=Priya Shah:mailto:priya@example.com\nATTENDEE;CN=\"Ben\n  Ray\":mailto:ben@example.com\nATTENDEE;CN=Hall:invalid:nomail\nDESCRIPTION:Agenda";
    let (events, losses) = brought(&event(lines));
    assert_eq!(losses, []);
    assert_eq!(events[0].draft.says.people, None);
    assert_eq!(
        words(&events[0]),
        "Agenda\n\nPriya Shah <priya@example.com>\nBen Ray <ben@example.com>\nHall"
    );
}

#[test]
fn names_cannot_write_into_a_page() {
    let lines = "ORGANIZER;CN=<b>Priya</b>:mailto:priya@example.com\nX-ALT-DESC;FMTTYPE=text/html:<html><body><p>Agenda</p></body></html>";
    let (events, _) = brought(&event(lines));
    let Some(Description::Html(html)) = &events[0].draft.says.description else {
        panic!("no page")
    };
    let expected = "<p>&lt;b&gt;Priya&lt;/b&gt; &lt;priya@example.com&gt;</p></body>";
    assert!(html.contains(expected), "{html}");
}

#[test]
fn a_series_brings_what_differs_and_what_was_called_off() {
    let series = event("RRULE:FREQ=WEEKLY;COUNT=5\nEXDATE;TZID=Europe/Berlin:20250310T100000");
    let one = "BEGIN:VEVENT\nUID:1\nRECURRENCE-ID;TZID=Europe/Berlin:20250317T100000\nDTSTART;TZID=Europe/Berlin:20250318T120000\nDTEND;TZID=Europe/Berlin:20250318T130000\nSUMMARY:Later\nEND:VEVENT";
    let off = "BEGIN:VEVENT\nUID:1\nRECURRENCE-ID;TZID=Europe/Berlin:20250324T100000\nDTSTART;TZID=Europe/Berlin:20250324T100000\nDTEND;TZID=Europe/Berlin:20250324T110000\nSUMMARY:Regatta\nSTATUS:CANCELLED\nEND:VEVENT";
    let (events, losses) = brought(&format!("{series}\n{one}\n{off}"));
    assert_eq!(losses, []);
    let [made] = &events[..] else {
        panic!("{events:?}")
    };
    assert!(
        matches!(made.draft.says.repeats, Some(Some(rule)) if matches!(rule.on, RepeatOn::Weeks { .. }))
    );
    let off: Vec<_> = made.off.iter().map(ToString::to_string).collect();
    assert_eq!(off, ["20250310T090000Z", "20250324T090000Z"]);
    let [(key, wish)] = &made.apart[..] else {
        panic!("{:?}", made.apart)
    };
    assert_eq!(key.to_string(), "20250317T090000Z");
    assert_eq!(wish.title.as_deref(), Some("Later"));
    assert!(
        matches!(&wish.time, Some(EventTime::Timed { start, .. }) if start.0.day().to_string() == "2025-03-18")
    );
}

#[test]
fn a_repetition_without_a_word_here_comes_in_once() {
    let rule = "RRULE:FREQ=DAILY;BYHOUR=10,14;COUNT=6";
    let later = "BEGIN:VEVENT\nUID:1\nRECURRENCE-ID;TZID=Europe/Berlin:20250304T100000\nDTSTART;TZID=Europe/Berlin:20250304T120000\nDTEND;TZID=Europe/Berlin:20250304T130000\nSUMMARY:Later\nEND:VEVENT";
    let titles = |text: &str| {
        let (events, losses) = brought(text);
        assert_eq!(losses, [EventLoss::Repeats]);
        assert!(
            events
                .iter()
                .all(|one| one.draft.says.repeats.is_none() && one.apart.is_empty())
        );
        events
            .iter()
            .filter_map(|one| one.draft.says.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&format!("{}\n{later}", event(rule))),
        ["Regatta", "Later"]
    );
    // The first time is the one that differs, or did not take place.
    let first = later.replace("20250304T100000", "20250303T100000");
    assert_eq!(titles(&format!("{}\n{first}", event(rule))), ["Later"]);
    let off = format!("{rule}\nEXDATE;TZID=Europe/Berlin:20250303T100000");
    assert_eq!(titles(&format!("{}\n{later}", event(&off))), ["Later"]);
}

#[test]
fn a_time_without_its_series_stands_alone() {
    let lines = "RECURRENCE-ID;TZID=Europe/Berlin:20250303T100000";
    let (events, losses) = brought(&event(lines));
    assert_eq!((events.len(), losses), (1, Vec::new()));
    assert_eq!(events[0].draft.says.repeats, None);
}

#[test]
fn what_was_called_off_does_not_come_in() {
    assert_eq!(
        brought(&event("STATUS:CANCELLED")),
        (Vec::new(), Vec::new())
    );
}

#[test]
fn what_does_not_come_along_is_named_once() {
    for (lines, lost) in [
        (
            "ATTACH;VALUE=BINARY;ENCODING=BASE64;FILENAME=map.png:aGFsbG8=",
            EventLoss::File(Some("map.png".to_owned())),
        ),
        ("ATTACH:file:///home/ann/map.png", EventLoss::File(None)),
        ("COMMENT:Yes\nRESOURCES:Beamer", EventLoss::Details),
    ] {
        assert_eq!(brought(&event(lines)).1, [lost], "{lines}");
    }
    let quiet = "X-SOMETHING:1\nPRIORITY:5\nRELATED-TO:2\nSTATUS:TENTATIVE";
    let (events, losses) = brought(&event(quiet));
    assert_eq!(losses, []);
    assert_eq!(events[0].draft.says.show_as, Some(ShowAs::Tentative));
}

#[test]
fn only_the_words_are_left_where_there_is_no_look() {
    let lines = "X-ALT-DESC;FMTTYPE=text/html:<p><b>Agenda</b></p>";
    let can = can(Invitations::ByMail, true);
    let (events, losses) = brought_by(&event(lines), &can, false).unwrap();
    assert_eq!(losses, [EventLoss::Look]);
    assert_eq!(words(&events[0]).trim(), "Agenda");
}

#[test]
fn links_stand_in_the_description_once() {
    let lines = "URL:https://example.com/regatta\nATTACH:https://example.com/map\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\nDESCRIPTION:See https://example.com/map";
    let (events, losses) = brought(&event(lines));
    assert_eq!(losses, []);
    assert_eq!(
        words(&events[0]),
        "See https://example.com/map\n\nhttps://meet.google.com/abc-defg-hij\nhttps://example.com/regatta"
    );
    // No new link is made for something that is long over.
    assert_eq!(events[0].draft.says.online, None);
}

#[test]
fn a_time_on_nobodys_clock_is_the_users() {
    let text = event("").replace(&format!(";TZID={ZONE}"), "");
    let (events, losses) = brought(&text);
    assert_eq!(losses, []);
    let EventTime::Timed { start, .. } = &events[0].draft.time else {
        panic!("a day")
    };
    assert_eq!(start.1, my_mail_model::Clock::Zone(ZONE.to_owned()));
    let unknown = event("").replace(ZONE, "Atlantis");
    assert_eq!(brought(&unknown).1, [EventLoss::Zone]);
}

#[test]
fn an_event_that_ends_before_it_begins_has_no_length() {
    let text = event("").replace("T110000", "T080000");
    let (events, _) = brought(&text);
    let EventTime::Timed { start, end } = &events[0].draft.time else {
        panic!("a day")
    };
    assert_eq!(start, end);
}

/// Runs `work`, and falls when it takes as long as something that goes through everything for each of its parts.
fn soon<T>(work: impl FnOnce() -> T) -> T {
    let since = std::time::Instant::now();
    let done = work();
    assert!(since.elapsed().as_secs() < 30, "{:?}", since.elapsed());
    done
}

fn guests(count: usize) -> String {
    let guest = |at| format!("ATTENDEE:mailto:guest{at}@example.com\n");
    let guests: String = (0..count).map(guest).collect();
    guests.trim_end().to_owned()
}

#[test]
fn an_event_with_a_crowd_names_some_and_counts_the_others() {
    let text = event(&format!(
        "ORGANIZER:mailto:priya@example.com\n{}",
        guests(200_000)
    ));
    let (events, losses) = soon(|| brought(&text));
    assert_eq!(losses, [EventLoss::Details]);
    let lines: Vec<_> = words(&events[0]).lines().collect();
    assert_eq!(lines.len(), MOST_PEOPLE + 1);
    assert_eq!(lines[..2], ["priya@example.com", "guest0@example.com"]);
    assert_eq!(lines[MOST_PEOPLE], "and 199,701 more people");

    // Exactly as many as there is room for, and one more.
    let named = |count| {
        let holder = "ORGANIZER:mailto:priya@example.com";
        let (events, losses) = brought(&event(&format!("{holder}\n{}", guests(count))));
        let last = words(&events[0]).lines().last().map(str::to_owned);
        (last.unwrap(), losses)
    };
    assert_eq!(
        named(MOST_PEOPLE - 1),
        ("guest298@example.com".to_owned(), vec![])
    );
    assert_eq!(
        named(MOST_PEOPLE),
        ("and 1 more person".to_owned(), vec![EventLoss::Details])
    );
}

#[test]
fn a_crowd_beside_a_long_description_is_brought_in_soon() {
    // Every beginning of an address is in it, and none of them whole.
    let long = "guest1@example.co ".repeat(1_000_000);
    let text = event(&format!(
        "DESCRIPTION:guest7@example.com {long}\nLOCATION:guest8@example.com or https://example.com/8/map\n\
         ATTACH:https://example.com/8/map\nATTACH:https://example.com/9/map\n{}",
        guests(100_000)
    ));
    let (events, losses) = soon(|| brought(&text));
    assert_eq!(losses, [EventLoss::Details]);
    let said = words(&events[0]);
    assert!(said.len() > long.len() && said.len() < long.len() + 2 * MOST_ENDING);
    let (_, ending) = said.rsplit_once("\n\n").unwrap();
    // Who is in its words already is not named again.
    let has = |name: &str| ending.lines().any(|line| line == name);
    assert!(has("guest6@example.com") && has("guest9@example.com"));
    assert!(!has("guest7@example.com"));
    // However long the description is, what stands in the location is seen.
    assert!(!has("guest8@example.com"));
    assert!(has("https://example.com/9/map") && !has("https://example.com/8/map"));
}

#[test]
fn guests_who_stay_guests_are_all_there() {
    let text = event(&format!(
        "ORGANIZER:mailto:me@example.com\n{}",
        guests(50_000)
    ));
    let (events, losses) = soon(|| brought(&text));
    assert_eq!(losses, []);
    assert_eq!(
        events[0].draft.says.people.as_ref().map(Vec::len),
        Some(50_000)
    );
}

#[test]
fn many_files_are_named_as_far_as_there_is_room() {
    let file = |at| format!("ATTACH;VALUE=BINARY;ENCODING=BASE64;FILENAME={at}.png:aGFsbG8=\n");
    let of = |count: usize| {
        let files: String = (0..count).chain(0..count).map(file).collect();
        soon(|| brought(&event(files.trim_end()))).1
    };
    let named = |count| (0..count).map(|at| EventLoss::File(Some(format!("{at}.png"))));
    assert_eq!(of(MOST_FILES), named(MOST_FILES).collect::<Vec<_>>());
    let all: Vec<_> = named(MOST_FILES)
        .chain([EventLoss::MoreFiles(99_900)])
        .collect();
    assert_eq!(of(100_000), all);
}

#[test]
fn many_links_are_named_as_far_as_there_is_room() {
    let link = |at| format!("ATTACH:https://example.com/{at}/map\n");
    let links = |count: usize| (0..count).map(link).collect::<String>();
    let (events, losses) = brought(&event(links(MOST_LINKS).trim_end()));
    assert_eq!(
        (words(&events[0]).lines().count(), losses),
        (MOST_LINKS, vec![])
    );
    let (events, losses) = soon(|| brought(&event(links(100_000).trim_end())));
    assert_eq!(losses, [EventLoss::Details]);
    assert_eq!(words(&events[0]).lines().count(), MOST_LINKS);

    // One that alone is too long, and one that still has room after it.
    let long = "x".repeat(MOST_ENDING);
    let two = format!("ATTACH:https://example.com/{long}\nATTACH:https://example.com/map");
    let (events, losses) = brought(&event(&two));
    assert_eq!(losses, [EventLoss::Details]);
    assert_eq!(words(&events[0]), "https://example.com/map");
}

/// What the descriptions end with is copied into each changed time that has a description of its own.
#[test]
fn changed_times_do_not_multiply_what_descriptions_end_with() {
    let name = "n".repeat(200);
    let people: String = (0..MOST_PEOPLE)
        .map(|at| {
            [
                "ATTENDEE;CN=",
                &name,
                ":mailto:guest",
                &at.to_string(),
                "@example.com\n",
            ]
            .concat()
        })
        .collect();
    let mut times = String::new();
    for at in 0..2000 {
        let (day, hour, minute) = (4 + at / 1440, at / 60 % 24, at % 60);
        let id = format!("202503{day:02}T{hour:02}{minute:02}00");
        write!(times,
                "\nBEGIN:VEVENT\nUID:1\nRECURRENCE-ID;TZID={ZONE}:{id}\nDTSTART;TZID={ZONE}:{id}\nSUMMARY:Regatta\nDESCRIPTION:Time {at}\nEND:VEVENT"
            )
            .unwrap();
    }
    let series = event(&format!("RRULE:FREQ=DAILY\n{}", people.trim_end()));
    let (events, losses) = soon(|| brought(&format!("{series}{times}")));
    let [made] = &events[..] else {
        panic!("{events:?}")
    };
    assert_eq!(losses, [EventLoss::Details]);
    assert!(words(made).contains("guest0@example.com"));
    let said = made
        .apart
        .iter()
        .filter_map(|(_, wish)| wish.description.as_ref());
    let said: Vec<_> = said.map(Description::as_str).collect();
    assert_eq!(said.len(), 2000);
    assert!(said[0].contains("guest0@example.com"));
    assert_eq!(said[1999], "Time 1999");
    let all: usize = said.iter().map(|said| said.len()).sum();
    assert!(all < MOST_ENDINGS + 2000 * 20, "{all}");
}

#[test]
fn a_new_face_at_one_time_of_a_series_is_seen() {
    let series = event(&format!("RRULE:FREQ=WEEKLY\n{MEETING}"));
    let one = |guest: &str| {
        format!(
            "{series}\nBEGIN:VEVENT\nUID:1\nRECURRENCE-ID;TZID={ZONE}:20250310T100000\nDTSTART;TZID={ZONE}:20250310T110000\nDTEND;TZID={ZONE}:20250310T120000\nSUMMARY:Regatta\nORGANIZER:mailto:me@example.com\nATTENDEE:mailto:{guest}\nEND:VEVENT"
        )
    };
    assert_eq!(brought(&one("BEN@example.com")).1, []);
    assert_eq!(brought(&one("zoe@example.com")).1, [EventLoss::Details]);
}

#[test]
fn large_numbers_are_grouped() {
    for (number, text) in [
        (7, "7"),
        (1000, "1,000"),
        (1_204, "1,204"),
        (1_000_050, "1,000,050"),
    ] {
        assert_eq!(grouped(number), text);
    }
}
