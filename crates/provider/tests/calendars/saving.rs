//! A whole calendar as a file: the same at each of the three, and what of each is named as missing.

use my_mail_google::fake::ADDRESS;
use my_mail_graph::CalendarDate;
use my_mail_ical::{Answer, Calendar, CalendarTime, Class, Gathering, ShowAs, Status};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Refusal, SaveLoss, SavedEvent};
use serde_json::json;

use crate::missing::furnish;
use crate::world::*;

/// Everything in the world's calendar, and how many could not be read. After an error it goes on where it was.
async fn saved(world: &World) -> (Vec<SavedEvent>, usize) {
    let whose = world.me.parse().unwrap();
    let mut reading = world
        .client
        .read_whole(&world.calendar, Some(&whose))
        .unwrap();
    let (mut all, mut unreadable, mut failures) = (Vec::new(), 0, 0);
    loop {
        match reading.next().await {
            Ok(Some(some)) => {
                all.extend(some.events);
                unreadable += some.unreadable;
            }
            Ok(None) => break,
            Err(error) => {
                failures += 1;
                assert!(failures < 5, "{}: {error:?}", world.name);
                world.recover();
            }
        }
    }
    all.sort_by(|one, other| one.title.cmp(&other.title));
    (all, unreadable)
}

/// The file those make, read again.
fn file(all: &[SavedEvent]) -> Calendar {
    let mut around = Gathering::new("Work");
    let events: String = all.iter().map(|one| around.add(&one.calendar).0).collect();
    let text = format!("{}{events}{}", around.head(), Gathering::END);
    let read = Calendar::read(text.as_bytes()).unwrap();
    assert!(read.left_out() == 0 && !read.is_cut());
    read
}

fn titles(all: &[SavedEvent]) -> Vec<&str> {
    all.iter().map(|one| one.title.as_str()).collect()
}

/// What takes place in spring, as "03-15 09:00 Stand-up".
fn agenda(file: &Calendar) -> Vec<String> {
    let zone = jiff::tz::TimeZone::get(BERLIN).unwrap();
    let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap();
    let window = my_mail_ical::Window {
        from: at("2027-03-01T00:00:00Z"),
        until: at("2027-05-01T00:00:00Z"),
        zone: zone.clone(),
        most: 100,
    };
    let mut shown = Vec::new();
    for series in &file.series {
        let expansion = series.expand(&window);
        assert!(!expansion.is_cut);
        for one in &expansion.instances {
            let title = series.event_of(one.source).unwrap().summary();
            let start = zone.to_datetime(one.time.moments(&zone).unwrap().0);
            shown.push(format!("{} {title}", start.strftime("%m-%d %H:%M")));
        }
    }
    shown.sort();
    shown
}

const SPRING: [&str; 7] = [
    "03-15 09:00 Stand-up",
    "03-16 13:00 Design review",
    "03-17 09:00 Planning",
    "03-22 09:00 Stand-up",
    "03-29 09:00 Stand-up",
    "04-05 09:00 Stand-up",
    "04-12 09:00 Review",
];

/// All that is there, and one event of long ago, which no round would bring.
async fn fill(world: &mut World) {
    furnish(world).await;
    world.put_review(true);
    world.put_invitation();
    let time =
        |hour: u8| json!({"dateTime": format!("2009-06-01T{hour}:00:00"), "timeZone": BERLIN});
    world.put(
        "first",
        &json!({"subject": "First day", "start": time(10), "end": time(11)}),
        &json!({
            "summary": "First day",
            "start": {"dateTime": "2009-06-01T10:00:00+02:00", "timeZone": BERLIN},
            "end": {"dateTime": "2009-06-01T11:00:00+02:00", "timeZone": BERLIN},
        }),
        "DTSTART;TZID=Europe/Berlin:20090601T100000\r\nDTEND;TZID=Europe/Berlin:20090601T110000\r\nSUMMARY:First day\r\n",
    );
}

#[tokio::test]
async fn a_calendar_is_the_same_in_a_file() {
    for mut world in World::all().await {
        let name = world.name;
        fill(&mut world).await;
        let writes = world.writes();
        let (all, unreadable) = saved(&world).await;
        assert_eq!(unreadable, 0, "{name}");
        assert_eq!(world.writes(), writes, "{name}: nothing is changed");
        let there = ["Design review", "First day", "Planning", "Stand-up"];
        assert_eq!(titles(&all), there, "{name}");
        for one in &all {
            assert_eq!(one.losses, [], "{name}: {}", one.title);
            assert!(!format!("{:?}", one.losses).contains("Stand"));
        }
        let file = file(&all);
        // The sixth, on 19 April, was called off; 26 April would be the seventh.
        assert_eq!(agenda(&file), SPRING, "{name}");

        let review = file.series[0].master().unwrap();
        assert_eq!(review.location(), "Room 4", "{name}");
        assert_eq!(review.description().trim(), "Bring the drawings", "{name}");
        let time = CalendarTime::Zoned("2027-03-16T13:00".parse().unwrap(), BERLIN.to_owned());
        assert_eq!(review.start(), Some(time), "{name}");
        assert_eq!(review.status(), Status::Confirmed, "{name}");
        let people = review.attendees();
        let ben = people
            .iter()
            .find(|one| one.address.email().as_deref() == Some(BEN));
        assert_eq!(ben.unwrap().answer, Answer::NeedsAction, "{name}");

        let planning = file.series[2].master().unwrap();
        let holds = planning.organizer().unwrap().address.email();
        assert_eq!(holds.as_deref(), Some(LENA), "{name}");

        let series = &file.series[3];
        assert_eq!(series.changed().len(), 1, "{name}");
        // On the clock of the series: some programs find it only there.
        let property = series.changed()[0].component().property("RECURRENCE-ID");
        let original = CalendarTime::read(property.unwrap()).unwrap();
        assert_eq!(original.zone(), Some(BERLIN), "{name}");
    }
}

/// Whatever request is lost, the reading goes on, and everything comes once.
#[tokio::test]
async fn a_reading_that_is_cut_goes_on() {
    for which in 0..4 {
        for lost in 0.. {
            let mut world = World::gated(which).await;
            fill(&mut world).await;
            let before = world.requests();
            world.cut_after(lost, Mishap::Refused);
            let whose = world.me.parse().unwrap();
            let mut reading = world
                .client
                .read_whole(&world.calendar, Some(&whose))
                .unwrap();
            let (mut all, mut was_lost) = (Vec::new(), false);
            loop {
                match reading.next().await {
                    Ok(Some(some)) => {
                        assert_eq!(some.unreadable, 0, "{} {lost}", world.name);
                        all.extend(some.events);
                    }
                    Ok(None) => break,
                    Err(_) => {
                        assert!(!was_lost, "{} {lost}", world.name);
                        was_lost = true;
                        world.recover();
                    }
                }
            }
            all.sort_by(|one, other| one.title.cmp(&other.title));
            assert_eq!(agenda(&file(&all)), SPRING, "{} {lost}", world.name);
            assert_eq!(all.len(), 4, "{} {lost}", world.name);
            if !was_lost {
                assert!(world.requests() - before <= lost, "{} {lost}", world.name);
                break;
            }
        }
    }
}

#[tokio::test]
async fn what_microsoft_says_more_is_written_or_named() {
    let world = World::microsoft().await;
    let time = |day: u8, hour: u8| json!({"dateTime": format!("2027-01-{day}T{hour}:00:00"), "timeZone": BERLIN});
    let html = "<html><body><p>Bring <b>all</b> drawings</p></body></html>";
    let review = json!({
        "subject": "Design review", "start": time(29, 13), "end": time(29, 14),
        "body": {"contentType": "html", "content": html},
        "importance": "high", "sensitivity": "personal", "showAs": "oof",
        "isReminderOn": true, "reminderMinutesBeforeStart": 45, "categories": ["Red, big"],
        "isOrganizer": false, "organizer": {"emailAddress": {"name": "Lena", "address": LENA}},
        "responseStatus": {"response": "tentativelyAccepted", "time": "2027-01-02T00:00:00Z"},
        "attendees": [{"type": "required", "emailAddress": {"address": world.me}, "status": {"response": "none"}}],
    });
    let rent = json!({
        "subject": "Rent", "start": time(31, 10), "end": time(31, 11),
        "recurrence": {
            "pattern": {"type": "absoluteMonthly", "interval": 1, "dayOfMonth": 31},
            "range": {"type": "numbered", "startDate": "2027-01-31", "numberOfOccurrences": 4},
        },
    });
    for event in [&review, &rent] {
        world.put("", event, &json!({}), "");
    }
    let (all, unreadable) = saved(&world).await;
    assert_eq!(unreadable, 0);
    assert_eq!(titles(&all), ["Design review", "Rent"]);
    assert_eq!(all[0].losses, [SaveLoss::Detail("sensitivity".to_owned())]);
    let file = file(&all);
    let one = file.series[0].master().unwrap();
    assert_eq!(one.description().trim(), "Bring all drawings");
    assert_eq!(one.html().as_deref(), Some(html));
    assert_eq!(one.priority(), Some(1));
    assert_eq!(one.class(), Class::Private);
    assert_eq!(one.show_as(), ShowAs::Away);
    assert_eq!(one.categories(), ["Red, big"]);
    assert_eq!(one.alarms().len(), 1);
    let me = one.attendees().into_iter().next().unwrap();
    assert_eq!(me.answer, Answer::Tentative, "the user's own answer");
    // Microsoft holds it on the last day of a shorter month, and so does whoever reads the file.
    assert_eq!(all[1].losses, []);
    assert_eq!(agenda(&file), ["03-31 10:00 Rent", "04-30 10:00 Rent"]);
}

#[tokio::test]
async fn what_google_says_more_is_written_or_named() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let at = |hour: u8| json!({"dateTime": format!("2027-03-18T{hour}:00:00+01:00"), "timeZone": BERLIN});
    let review = json!({
        "summary": "Launch", "start": at(13), "end": at(14), "description": "<b>All</b> of it",
        "visibility": "public",
        "reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": 20}, {"method": "email", "minutes": 60}]},
        "attachments": [{"title": "plan.pdf", "fileUrl": "https://drive.example.com/plan"}],
        "extendedProperties": {"private": {"x": "y"}},
    });
    fake.put_event(ADDRESS, "launch", &review);
    // The user is invited to one meeting of a series that is somebody else's.
    let alone = json!({
        "summary": "One of many", "start": at(16), "end": at(17), "recurringEventId": "elsewhere",
        "originalStartTime": at(15), "iCalUID": "many@example.com",
    });
    fake.put_event(ADDRESS, "elsewhere_20270318T140000Z", &alone);
    let (all, unreadable) = saved(&world).await;
    assert_eq!(unreadable, 0);
    assert_eq!(titles(&all), ["Launch", "One of many"]);
    let lost = [
        SaveLoss::MailReminder,
        SaveLoss::Detail("extendedProperties".to_owned()),
    ];
    assert_eq!(all[0].losses, lost);
    let file = file(&all);
    let one = file.series[0].master().unwrap();
    assert_eq!(one.html().as_deref(), Some("<b>All</b> of it"));
    assert_eq!(one.alarms().len(), 1);
    let linked = one.attachments().next().unwrap();
    assert_eq!(linked.name().as_deref(), Some("plan.pdf"));
    assert_eq!(linked.link(), Some("https://drive.example.com/plan"));
    assert_eq!(all[1].losses, []);
    assert!(file.series[1].master().is_none());
    let shown = ["03-18 13:00 Launch", "03-18 16:00 One of many"];
    assert_eq!(agenda(&file), shown);
}

/// A meeting that does not take place never comes back in silence: it is left out of the file, or named.
#[tokio::test]
async fn what_google_called_off_stays_so_or_is_named() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let at = |day: u8, hour: u8| json!({"dateTime": format!("2027-03-{day}T{hour:02}:00:00+01:00"), "timeZone": BERLIN});
    let series = |id: &str, title: &str, lines: &[&str]| {
        let series =
            json!({"summary": title, "start": at(15, 9), "end": at(15, 10), "recurrence": lines});
        fake.put_event(ADDRESS, id, &series);
    };
    let off = |series: &str, name: &str, original: serde_json::Value| {
        let off = json!({"status": "cancelled", "recurringEventId": series, "originalStartTime": original});
        fake.put_event(ADDRESS, &format!("{series}_{name}"), &off);
    };
    // Another program may understand this rule; my-mail can't say what it finds.
    series("odd", "A odd", &["RRULE:FREQ=WEEKLY;BYDAY=XX"]);
    off("odd", "a", at(22, 9));
    // This one is said to be off twice.
    let already = "EXDATE;TZID=Europe/Berlin:20270322T090000";
    let odd = "RRULE:FREQ=WEEKLY;BYDAY=XX";
    series("twice", "B twice", &[odd, already]);
    off("twice", "a", at(22, 9));
    // A day where the meetings have hours, and one no calendar has.
    series("lost", "C lost", &["RRULE:FREQ=WEEKLY;COUNT=3"]);
    off("lost", "a", at(22, 9));
    off("lost", "b", json!({"date": "2027-03-29"}));
    off("lost", "c", json!({"date": "0000-01-01"}));

    let (all, unreadable) = saved(&world).await;
    assert_eq!(unreadable, 0);
    assert_eq!(titles(&all), ["A odd", "B twice", "C lost"]);
    assert_eq!(all[0].losses, []);
    assert_eq!(all[1].losses, []);
    assert_eq!(all[2].losses, [SaveLoss::CalledOff(2)]);
    let file = file(&all);
    let second = CalendarTime::Zoned("2027-03-22T09:00".parse().unwrap(), BERLIN.to_owned());
    for series in &file.series {
        let repeats = series.master().unwrap().repeats();
        assert_eq!(repeats.except, std::slice::from_ref(&second));
    }
    let text = all[0].calendar.to_text();
    assert!(text.contains("RRULE:FREQ=WEEKLY;BYDAY=XX\r\n"), "{text}");
}

#[tokio::test]
async fn what_microsoft_called_off_stays_so_or_is_named() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let time =
        |hour: u8| json!({"dateTime": format!("2027-03-15T{hour:02}:00:00"), "timeZone": BERLIN});
    let series = json!({
        "subject": "Stand-up", "start": time(9), "end": time(10),
        "recurrence": {
            "pattern": {"type": "weekly", "interval": 1, "daysOfWeek": ["monday"], "firstDayOfWeek": "monday"},
            "range": {"type": "numbered", "startDate": "2027-03-15", "numberOfOccurrences": 3},
        },
    });
    let id = world.put("", &series, &json!({}), "");
    let day = |year, month, day| CalendarDate::new(year, month, day).unwrap();
    for day in [day(2027, 3, 22), day(0, 1, 1)] {
        let mut mailbox = fake.mailbox();
        mailbox.calendar().cancelled_elsewhere(id.as_str(), day);
    }
    let (all, unreadable) = saved(&world).await;
    // The meeting is there with all that can be said.
    assert_eq!((all.len(), unreadable), (1, 0));
    assert_eq!(all[0].losses, [SaveLoss::CalledOff(1)]);
    let left = ["03-15 09:00 Stand-up", "03-29 09:00 Stand-up"];
    assert_eq!(agenda(&file(&all)), left);
}

/// A file of a server is not written anew: what my-mail has no word for is in the copy too.
#[tokio::test]
async fn a_file_of_a_server_stays_as_it_is() {
    let world = World::dav(true).await;
    let id = world.put_review(false);
    world.add_line_elsewhere(&id, "X-OTHERS-OWN;X-A=1:kept");
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.put("work", "odd.ics", "no calendar at all");
    let (all, unreadable) = saved(&world).await;
    assert_eq!((all.len(), unreadable), (1, 1));
    let text = all[0].calendar.to_text();
    assert!(text.contains("X-OTHERS-OWN;X-A=1:kept"), "{text}");
}

#[tokio::test]
async fn a_calendar_that_is_not_there_is_an_error() {
    for world in World::all().await {
        let gone = match &world.fake {
            Fake::Microsoft(_) => "c-gone",
            Fake::Google(_) => "gone@group.calendar.google.com",
            Fake::Dav(_) => "https://dav.example.org/calendars/ann@example.org/gone/",
        };
        let mut reading = world
            .client
            .read_whole(&gone.parse().unwrap(), None)
            .unwrap();
        for _ in 0..2 {
            let error = reading.next().await.unwrap_err();
            assert_eq!(
                error.kind(),
                ErrorKind::NotFound,
                "{}: {error:?}",
                world.name
            );
        }
    }
    // Only when they are busy is known of this one.
    let world = World::microsoft().await;
    let busy = "busy:lena@example.com".parse().unwrap();
    let refused = world.client.read_whole(&busy, None).err().unwrap();
    assert!(matches!(
        refused,
        my_mail_provider::calendar::CalendarError::Refused(Refusal::NotShared)
    ));
}
