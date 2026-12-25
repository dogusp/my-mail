//! What only one of the three does, or can do.

use my_mail_dav::fake::Fault;
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::CalendarClient;
use my_mail_google::fake::ADDRESS;
use my_mail_model::{
    Answer, Changeable, Description, EventField, EventKind, EventNews, EventWish, EventWork,
    Online, Reply, ShowAs, Telling, Told,
};
use my_mail_provider::calendar::{Refusal, colleague, meeting_in};
use serde_json::json;

use crate::world::{BEN, BERLIN, Client, Fake, LENA, World, at, done, hour, key, spring, titled};
use crate::{ben, weekly, with_series};

fn dav(world: &World) -> &my_mail_dav::fake::FakeDav {
    let Fake::Dav(fake) = &world.fake else {
        panic!("a CalDAV server");
    };
    fake
}

fn google(world: &World) -> &my_mail_google::fake::FakeGoogle {
    let Fake::Google(fake) = &world.fake else {
        panic!("Google");
    };
    fake
}

fn microsoft(world: &World) -> &crate::graph::FakeGraph {
    let Fake::Microsoft(fake) = &world.fake else {
        panic!("Microsoft");
    };
    fake
}

/// A file with these events in it, each `VEVENT` from its lines.
fn file(events: &[&str]) -> String {
    let mut text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n".to_owned();
    for lines in events {
        text.push_str("BEGIN:VEVENT\r\nUID:one\r\nDTSTAMP:20270101T000000Z\r\n");
        text.push_str(lines);
        text.push_str("END:VEVENT\r\n");
    }
    text + "END:VCALENDAR\r\n"
}

const STAND_UP: &str = "DTSTART;TZID=Europe/Berlin:20270315T090000\r\nDTEND;TZID=Europe/Berlin:20270315T093000\r\n\
                        RRULE:FREQ=WEEKLY;COUNT=4\r\nSUMMARY:Stand-up\r\n";

#[tokio::test]
async fn a_large_calendar_comes_in_portions_and_nothing_is_lost_between_them() {
    let mut world = World::dav(true).await;
    for number in 0..450 {
        let lines = format!(
            "DTSTART:20270316T090000Z\r\nDTEND:20270316T100000Z\r\nSUMMARY:Number {number}\r\n"
        );
        dav(&world).put("work", &format!("{number:03}.ics"), file(&[&lines]));
    }
    let first = world
        .client
        .round(&world.calendar, None, spring())
        .await
        .unwrap();
    assert!(first.is_full && first.has_more);
    // It fails in the middle: what was brought stays, and the cursor goes on from there.
    for method in ["REPORT", "GET", "PROPFIND"] {
        dav(&world).fail(method, "", Fault::LostRequest, 1_000);
    }
    let error = world
        .client
        .round(&world.calendar, Some(&first.cursor), spring())
        .await;
    assert!(error.is_err());
    dav(&world).recover();
    let rounds = world.read().await;
    assert_eq!(rounds.len(), 3);
    assert_eq!(
        rounds
            .iter()
            .map(|round| round.has_more)
            .collect::<Vec<_>>(),
        [true, true, false]
    );
    assert!(rounds.iter().all(|round| round.is_full));
    assert_eq!(world.shelf.events.len(), 450);
    // One goes while everything is read anew: it goes from the store as well.
    dav(&world).remove("work", "007.ics");
    world.cursor = None;
    world.read().await;
    assert_eq!(world.shelf.events.len(), 449);
    assert!(!world.shelf.has("Number 7"));
}

#[tokio::test]
async fn a_file_is_one_event_with_all_that_differs() {
    let mut world = World::dav(true).await;
    let changed = "RECURRENCE-ID;TZID=Europe/Berlin:20270322T090000\r\n\
                   DTSTART;TZID=Europe/Berlin:20270323T140000\r\nDTEND;TZID=Europe/Berlin:20270323T150000\r\nSUMMARY:Later\r\n";
    let series = format!("{STAND_UP}EXDATE;TZID=Europe/Berlin:20270329T090000\r\n");
    dav(&world).put("work", "one.ics", file(&[&series, changed]));
    // A task is no event, and what is no calendar cannot be read. Both are there.
    let task = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:task\r\nSUMMARY:Buy milk\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    dav(&world).put("work", "task.ics", task);
    dav(&world).put("work", "broken.ics", "nothing of the kind");
    let rounds = world.read().await;
    let broken: Vec<_> = rounds[0]
        .news
        .iter()
        .filter(|news| matches!(news, EventNews::Unreadable(_)))
        .collect();
    assert_eq!(broken.len(), 1);
    let all = [
        "03-15 09:00 Stand-up",
        "03-23 14:00 Later",
        "04-05 09:00 Stand-up",
    ];
    assert_eq!(world.agenda(), all);
    // The file is kept once, with the series.
    let kept = world.shelf.events.values().filter(|one| one.kept.is_some());
    assert_eq!(kept.count(), 1);
    // Another version of it takes the place of all of it.
    dav(&world).put("work", "one.ics", file(&[STAND_UP]));
    world.read().await;
    assert_eq!(world.agenda().len(), 4);
    assert_eq!(world.shelf.events.len(), 1);
    // Asked again, nobody is troubled by what could not be read before.
    assert_eq!(world.read().await[0].news, []);
}

#[tokio::test]
async fn one_meeting_of_an_unknown_series_can_be_answered_and_deleted() {
    let mut world = World::dav(true).await;
    let one = format!(
        "RECURRENCE-ID:20270322T080000Z\r\nDTSTART:20270322T080000Z\r\nDTEND:20270322T090000Z\r\nSUMMARY:Guest\r\n\
         ORGANIZER:mailto:{LENA}\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{}\r\n",
        world.me
    );
    dav(&world).put("work", "one.ics", file(&[&one]));
    world.read().await;
    assert_eq!(world.agenda(), ["03-22 09:00 Guest"]);
    let stored = world.shelf.events.values().next().unwrap();
    assert!(stored.kept.is_some());
    let seen = my_mail_model::EventSeen {
        id: stored.event.id.clone(),
        occurrence: Some(key(3, 22, 9)),
    };
    let reply = Reply::new(Answer::Accepted);
    let work = EventWork::Answer {
        seen: seen.clone(),
        reply,
    };
    done(world.act(work, Telling::People).await.unwrap());
    assert_eq!(dav(&world).told(), [format!("REPLY {LENA}")]);
    done(world.delete(seen, Telling::Nobody).await.unwrap());
    assert_eq!(world.count(), 0);
}

#[tokio::test]
async fn without_its_last_occurrence_a_series_is_gone() {
    for mut world in [World::dav(true).await, World::dav(false).await] {
        let twice = STAND_UP.replace("COUNT=4", "COUNT=2");
        dav(&world).put("work", "one.ics", file(&[&twice]));
        world.read().await;
        for of in [15, 22] {
            assert_eq!(world.count(), 1);
            let seen = world.seen("Stand-up", Some(key(3, of, 9)));
            done(world.delete(seen, Telling::Nobody).await.unwrap());
        }
        assert_eq!(world.count(), 0);
        assert_eq!(world.agenda(), [""; 0]);
    }
}

#[tokio::test]
async fn what_other_programs_keep_in_a_file_stays() {
    let mut world = World::dav(false).await;
    let lines = format!(
        "{STAND_UP}X-OTHER-PROGRAM:something\r\nBEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT1H\r\nEND:VALARM\r\n"
    );
    dav(&world).put("work", "one.ics", file(&[&lines]));
    world.read().await;
    let seen = world.seen("Stand-up", None);
    let wish = EventWish {
        people: Some(vec![ben()]),
        reminder: Some(Some(10)),
        ..titled("Morning")
    };
    let saved = done(
        world
            .change(seen.clone(), wish, Telling::People)
            .await
            .unwrap(),
    );
    assert_eq!(saved.told, Told::ByMail);
    let text = dav(&world).text("work", "one.ics").unwrap();
    for kept in [
        "X-OTHER-PROGRAM:something",
        "ACTION:EMAIL",
        "FREQ=WEEKLY",
        "ORGANIZER",
    ] {
        assert!(text.contains(kept), "{kept}\n{text}");
    }
    let event = &world.shelf.event("Morning").event;
    assert_eq!(event.reminders.all(&[]).len(), 2);
    // With nobody left it is no meeting any more.
    let nobody = EventWish {
        people: Some(Vec::new()),
        ..EventWish::default()
    };
    done(world.change(seen, nobody, Telling::People).await.unwrap());
    let text = dav(&world).text("work", "one.ics").unwrap();
    assert!(
        !text.contains("ATTENDEE") && !text.contains("ORGANIZER"),
        "{text}"
    );
}

#[tokio::test]
async fn a_file_that_was_not_understood_is_shown_and_not_written() {
    let mut world = World::dav(false).await;
    // A line that belongs to nothing.
    let broken = file(&[STAND_UP]).replace("SUMMARY:", "\u{1}=;:\r\nSUMMARY:");
    dav(&world).put("work", "one.ics", broken);
    world.read().await;
    assert_eq!(world.agenda().len(), 4);
    assert_eq!(
        world.shelf.event("Stand-up").event.changeable,
        Changeable::Nothing
    );
    let seen = world.seen("Stand-up", None);
    let error = world
        .change(seen.clone(), titled("Other"), Telling::Nobody)
        .await;
    assert_eq!(error.unwrap_err().refusal(), Some(Refusal::NotReadWhole));
    done(world.delete(seen, Telling::Nobody).await.unwrap());
    assert_eq!(world.count(), 0);
}

#[tokio::test]
async fn files_have_no_words_for_some_things() {
    let mut world = World::dav(true).await;
    world.put_invitation();
    world.put_review(true);
    world.read().await;
    let proposal = Reply {
        proposes: Some((at("2027-03-18T09:00:00Z"), at("2027-03-18T10:00:00Z"))),
        ..Reply::new(Answer::Declined)
    };
    let error = world.answer("Planning", proposal, Telling::People).await;
    let refusal = Some(Refusal::Unsupported(EventField::Proposal));
    assert_eq!(error.unwrap_err().refusal(), refusal);
    let work = EventWork::Delete {
        seen: world.seen("Design review", None),
        note: "Sorry".to_owned(),
    };
    let error = world.act(work, Telling::People).await;
    let refusal = Some(Refusal::Unsupported(EventField::Note));
    assert_eq!(error.unwrap_err().refusal(), refusal);
    assert_eq!(world.writes(), 0);
}

/// Where my-mail writes the mails, they have room for a word.
#[tokio::test]
async fn a_meeting_is_called_off_with_a_message_where_the_mail_is_ours() {
    for key in [None, Some(key(3, 22, 9))] {
        let mut world = World::dav(false).await;
        assert!(world.client.abilities().await.unwrap().cancel_message);
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", None);
        let wish = EventWish {
            people: Some(vec![ben()]),
            ..EventWish::default()
        };
        done(world.change(seen, wish, Telling::People).await.unwrap());
        let work = EventWork::Delete {
            seen: world.seen("Stand-up", key),
            note: "Sorry".to_owned(),
        };
        let saved = done(world.act(work, Telling::People).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
    }
    // A server that tells people itself has no words for it.
    let world = World::dav(true).await;
    assert!(!world.client.abilities().await.unwrap().cancel_message);
}

fn sequence(series: &my_mail_ical::Series) -> u32 {
    series.master().unwrap().sequence()
}

/// What Ben said was about the other time, and his program takes the new one only with a new version.
#[tokio::test]
async fn a_new_time_asks_everybody_again_in_what_is_saved() {
    let mut world = World::dav(false).await;
    let id = world.put_review(true);
    world.ben_accepts(&id);
    world.read().await;
    let present = |world: &World| {
        let kept = world.shelf.event("Design review").kept.clone().unwrap();
        meeting_in(&kept).unwrap()
    };
    let ben_said = |world: &World| {
        let people = &world.shelf.event("Design review").event.people;
        people[0].answer
    };
    let first = sequence(&present(&world));
    // Other words are no reason to ask again.
    let seen = world.seen("Design review", None);
    let words = EventWish {
        description: Some(Description::Plain("Bring nothing".to_owned())),
        ..EventWish::default()
    };
    done(world.change(seen, words, Telling::People).await.unwrap());
    assert_eq!(
        (sequence(&present(&world)), ben_said(&world)),
        (first, Answer::Accepted)
    );
    let to = |time| EventWish {
        time: Some(time),
        ..EventWish::default()
    };
    let seen = world.seen("Design review", None);
    let later = to(hour(3, 16, 15));
    done(world.change(seen, later, Telling::People).await.unwrap());
    assert!(sequence(&present(&world)) > first);
    assert_ne!(ben_said(&world), Answer::Accepted);
}

#[tokio::test]
async fn whoever_is_uninvited_makes_a_new_version() {
    let mut world = World::dav(false).await;
    world.put_review(true);
    world.read().await;
    let present = |world: &World| {
        let kept = world.shelf.event("Design review").kept.clone().unwrap();
        meeting_in(&kept).unwrap()
    };
    let first = sequence(&present(&world));
    let nobody = EventWish {
        people: Some(Vec::new()),
        ..EventWish::default()
    };
    let seen = world.seen("Design review", None);
    done(world.change(seen, nobody, Telling::People).await.unwrap());
    assert!(present(&world).master().unwrap().organizer().is_none());
    assert_eq!(sequence(&present(&world)), first + 1);
}

/// Only a server of files keeps calendar text, and only there my-mail has to know who the user is.
#[tokio::test]
async fn what_is_kept_is_read_as_calendar_text() {
    for mut world in World::all().await {
        world.put_review(true);
        world.read().await;
        let kept = world.shelf.event("Design review").kept.clone();
        let is_file = matches!(world.fake, Fake::Dav(_));
        if let Some(kept) = kept {
            assert_eq!(meeting_in(&kept).is_some(), is_file, "{}", world.name);
        }
        let own = world.client.own_addresses().await.unwrap();
        assert_eq!(
            own.first().and_then(my_mail_ical::Address::email),
            is_file.then(|| world.me.to_owned()),
            "{}",
            world.name
        );
    }
    let broken = my_mail_model::Kept::new("nothing".to_owned());
    assert!(meeting_in(&broken).is_none());
}

#[tokio::test]
async fn microsoft_takes_a_series_with_people_back_from_all_of_them() {
    let mut world = World::microsoft().await;
    let says = EventWish {
        repeats: Some(Some(weekly())),
        people: Some(vec![ben()]),
        ..titled("Stand-up")
    };
    done(
        world
            .create(hour(3, 15, 9), says, Telling::People)
            .await
            .unwrap(),
    );
    world.read().await;
    let seen = world.seen("Stand-up", None);
    let error = world.delete(seen.clone(), Telling::Nobody).await;
    assert_eq!(error.unwrap_err().refusal(), Some(Refusal::WouldTell));
    let note = "We meet no more".to_owned();
    let work = EventWork::Delete {
        seen,
        note: note.clone(),
    };
    let saved = done(world.act(work, Telling::People).await.unwrap());
    assert!(matches!(saved.told, Told::ByServer { .. }));
    let mut mailbox = microsoft(&world).mailbox();
    let mails = &mailbox.calendar().mails;
    let last = mails.last().unwrap();
    assert_eq!(
        (last.kind.as_str(), last.to.as_str()),
        ("cancellation", BEN)
    );
    assert_eq!(last.comment, note);
}

#[tokio::test]
async fn microsoft_carries_words_and_another_time_to_the_organiser() {
    let mut world = World::microsoft().await;
    world.put_invitation();
    world.read().await;
    let reply = Reply {
        note: "Could we start later?".to_owned(),
        // A proposal for a time that is over is not sent, so it is far ahead.
        proposes: Some((at("2099-03-17T10:00:00Z"), at("2099-03-17T11:00:00Z"))),
        ..Reply::new(Answer::Tentative)
    };
    let error = world
        .answer("Planning", reply.clone(), Telling::Nobody)
        .await;
    assert_eq!(error.unwrap_err().refusal(), Some(Refusal::WouldTell));
    done(
        world
            .answer("Planning", reply, Telling::People)
            .await
            .unwrap(),
    );
    let mut mailbox = microsoft(&world).mailbox();
    let mail = mailbox.calendar().mails.last().unwrap().clone();
    assert_eq!(
        (mail.to.as_str(), mail.comment.as_str()),
        (LENA, "Could we start later?")
    );
    let proposed = &mailbox.calendar().proposed;
    let start = proposed[0]["start"]["dateTime"].as_str().unwrap();
    assert!(start.starts_with("2099-03-17T10:00:00"), "{start}");
}

/// Nothing is written then, not even the answer: the organiser would hear it without what the user wanted to say.
#[tokio::test]
async fn microsoft_is_not_asked_for_a_proposal_it_cannot_take() {
    let ahead = (at("2099-03-17T10:00:00Z"), at("2099-03-17T11:00:00Z"));
    let over = (at("2020-03-17T10:00:00Z"), at("2020-03-17T11:00:00Z"));
    let unsupported = Refusal::Unsupported(EventField::Proposal);
    let whole_day = json!({
        "isAllDay": true,
        "start": {"dateTime": "2027-03-17T00:00:00", "timeZone": BERLIN},
        "end": {"dateTime": "2027-03-18T00:00:00", "timeZone": BERLIN},
    });
    for (changes, proposes, refusal) in [
        (json!({"allowNewTimeProposals": false}), ahead, unsupported),
        (whole_day, ahead, unsupported),
        (json!({}), over, Refusal::ProposalPassed),
    ] {
        let mut world = World::microsoft().await;
        let id = world.put_invitation();
        microsoft(&world)
            .mailbox()
            .calendar()
            .change_elsewhere(id.as_str(), &changes);
        world.read().await;
        let reply = Reply {
            proposes: Some(proposes),
            ..Reply::new(Answer::Declined)
        };
        let error = world.answer("Planning", reply, Telling::People).await;
        assert_eq!(error.unwrap_err().refusal(), Some(refusal), "{changes}");
        {
            let mut mailbox = microsoft(&world).mailbox();
            let book = mailbox.calendar();
            let is_quiet = book.mails.is_empty() && book.proposed.is_empty();
            assert!(is_quiet, "{changes}");
        }
        world.read().await;
        assert_eq!(world.agenda().len(), 1, "{changes}");
    }
}

#[tokio::test]
async fn a_colleagues_calendar_is_read_by_their_address() {
    let mut world = World::microsoft().await;
    microsoft(&world)
        .mailbox()
        .calendar()
        .add_colleague(LENA, true);
    let time =
        |hour: u8| json!({"dateTime": format!("2027-03-16T{hour}:00:00"), "timeZone": BERLIN});
    let event = json!({"subject": "Dentist", "start": time(10), "end": time(11)});
    let place = format!("c-of-{LENA}");
    microsoft(&world).mailbox().calendar().put(&place, &event);
    world.calendar = colleague(&LENA.parse().unwrap()).unwrap();
    world.read().await;
    assert_eq!(world.agenda(), ["03-16 10:00 Dentist"]);
    let error = world
        .answer("Dentist", Reply::new(Answer::Accepted), Telling::People)
        .await;
    assert_eq!(error.unwrap_err().refusal(), Some(Refusal::NotInvited));
}

#[tokio::test]
async fn microsoft_counts_again_when_the_span_is_another_one() {
    let mut world = World::microsoft().await;
    with_series(&mut world).await;
    let mut longer = spring();
    longer.until = at("2027-06-01T00:00:00Z");
    let cursor = world.cursor.clone();
    let round = world
        .client
        .round(&world.calendar, cursor.as_ref(), longer)
        .await;
    assert!(round.unwrap().is_full);
}

#[tokio::test]
async fn google_reads_further_back_only_from_the_start() {
    let mut world = World::google().await;
    world.put_review(false);
    world.read().await;
    let cursor = world.cursor.clone();
    for (from, is_full) in [
        ("2027-03-10T00:00:00Z", false),
        ("2027-02-01T00:00:00Z", true),
    ] {
        let mut span = spring();
        span.from = at(from);
        let round = world
            .client
            .round(&world.calendar, cursor.as_ref(), span)
            .await;
        assert_eq!(round.unwrap().is_full, is_full, "{from}");
    }
}

#[tokio::test]
async fn google_holds_a_meeting_online_and_keeps_its_own_words() {
    let mut world = World::google().await;
    let says = EventWish {
        online: Some(true),
        description: Some(Description::Html("<b>Bring</b> the drawings".to_owned())),
        ..titled("Design review")
    };
    done(
        world
            .create(hour(3, 16, 13), says, Telling::Nobody)
            .await
            .unwrap(),
    );
    let event = &world.shelf.event("Design review").event;
    assert_ne!(event.online, Online::No);
    assert!(matches!(event.description, Some(Description::Html(_))));
    let seen = world.seen("Design review", None);
    let offline = EventWish {
        online: Some(false),
        ..EventWish::default()
    };
    done(world.change(seen, offline, Telling::Nobody).await.unwrap());
    assert_eq!(world.shelf.event("Design review").event.online, Online::No);
}

#[tokio::test]
async fn google_keeps_nothing_it_would_say_of_more_than_was_meant() {
    let mut world = World::google().await;
    with_series(&mut world).await;
    world.put_review(true);
    world.put_invitation();
    world.read().await;
    let private = EventWish {
        privacy: Some(my_mail_model::Privacy::Private),
        ..EventWish::default()
    };
    let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
    let error = world.change(seen, private.clone(), Telling::Nobody).await;
    let refusal = Some(Refusal::Unsupported(EventField::Privacy));
    assert_eq!(error.unwrap_err().refusal(), refusal);
    let seen = world.seen("Planning", None);
    let error = world.change(seen, private, Telling::Nobody).await;
    assert_eq!(error.unwrap_err().refusal(), Some(Refusal::NotYours));
    let work = EventWork::Delete {
        seen: world.seen("Design review", None),
        note: "Sorry".to_owned(),
    };
    let error = world.act(work, Telling::People).await;
    let refusal = Some(Refusal::Unsupported(EventField::Note));
    assert_eq!(error.unwrap_err().refusal(), refusal);
    // The answer goes with its words.
    let reply = Reply {
        note: "With pleasure".to_owned(),
        ..Reply::new(Answer::Accepted)
    };
    done(
        world
            .answer("Planning", reply, Telling::People)
            .await
            .unwrap(),
    );
    let kept = google(&world).event(ADDRESS, "planning").unwrap();
    assert_eq!(kept["attendees"][0]["comment"], "With pleasure");
}

#[tokio::test]
async fn googles_usual_reminder_makes_room_for_the_users() {
    let mut world = World::google().await;
    world.put_review(false);
    world.read().await;
    for minutes in [Some(45), None] {
        let seen = world.seen("Design review", None);
        let wish = EventWish {
            reminder: Some(minutes),
            ..EventWish::default()
        };
        done(world.change(seen, wish, Telling::Nobody).await.unwrap());
        world.agenda_anew().await;
        let event = &world.shelf.event("Design review").event;
        assert_eq!(event.reminders.shown(&[]), minutes);
    }
}

#[tokio::test]
async fn a_rule_nobody_here_has_a_word_for_is_shown_and_kept() {
    for mut world in [World::google().await, World::dav(false).await] {
        let rule = "RRULE:FREQ=MONTHLY;BYDAY=TU,TH;BYSETPOS=-1;COUNT=2";
        match &world.fake {
            Fake::Google(fake) => fake.put_event(
                ADDRESS,
                "odd",
                &json!({
                    "summary": "Odd", "recurrence": [rule],
                    "start": {"dateTime": "2027-03-30T09:00:00+02:00", "timeZone": BERLIN},
                    "end": {"dateTime": "2027-03-30T10:00:00+02:00", "timeZone": BERLIN},
                }),
            ),
            _ => dav(&world).put(
                "work",
                "odd.ics",
                file(&[&format!(
                    "DTSTART;TZID=Europe/Berlin:20270330T090000\r\nDTEND;TZID=Europe/Berlin:20270330T100000\r\n{rule}\r\n\
                     SUMMARY:Odd\r\n"
                )]),
            ),
        }
        world.read().await;
        assert_eq!(
            world.agenda(),
            ["03-30 09:00 Odd", "04-29 09:00 Odd"],
            "{}",
            world.name
        );
        let EventKind::Series(my_mail_model::Repeats::OwnWay(lines)) =
            &world.shelf.event("Odd").event.kind
        else {
            panic!("{}", world.name);
        };
        assert_eq!(lines, &[rule]);
        let seen = world.seen("Odd", None);
        let wish = EventWish {
            show_as: Some(ShowAs::Free),
            ..titled("Odder")
        };
        done(world.change(seen, wish, Telling::Nobody).await.unwrap());
        assert_eq!(world.agenda_anew().await.len(), 2, "{}", world.name);
    }
}

#[tokio::test]
async fn a_server_that_did_not_say_who_invites_is_asked_once_more() {
    let mut world = World::dav(true).await;
    dav(&world).fail("OPTIONS", "", Fault::status(500), 1);
    world.read().await;
    let says = EventWish {
        people: Some(vec![ben()]),
        ..titled("Lunch")
    };
    let saved = done(
        world
            .create(hour(3, 19, 12), says, Telling::People)
            .await
            .unwrap(),
    );
    assert!(matches!(saved.told, Told::ByServer { .. }));
    // One that never says it leaves it to the user.
    let mut world = World::dav(true).await;
    dav(&world).fail("OPTIONS", "", Fault::status(500), 1_000);
    let says = EventWish {
        people: Some(vec![ben()]),
        ..titled("Lunch")
    };
    let error = world
        .create(hour(3, 19, 12), says.clone(), Telling::People)
        .await;
    let refusal = error.unwrap_err().refusal();
    assert!(
        matches!(refusal, Some(Refusal::InvitationsUndecided { .. })),
        "{refusal:?}"
    );
    assert_eq!(world.count(), 0);
    let choice = Telling::Chosen(my_mail_model::TellingChoice::ByMail);
    let saved = done(world.create(hour(3, 19, 12), says, choice).await.unwrap());
    assert_eq!((saved.told, world.told()), (Told::ByMail, 0));
}

/// When the user works comes from the mailbox where it says it: Microsoft's with one time for all days, Google's from the first
/// hour to the last. No `CalDAV` server says it.
#[tokio::test]
async fn the_mailbox_says_when_the_user_works() {
    let to_friday = |days: my_mail_model::Weekdays| {
        use my_mail_model::Weekday::{Friday, Monday, Saturday, Sunday};
        days.has(Monday) && days.has(Friday) && !days.has(Saturday) && !days.has(Sunday)
    };
    let world = World::microsoft().await;
    let hours = json!({
        "daysOfWeek": ["monday", "tuesday", "wednesday", "thursday", "friday"],
        "startTime": "07:30:00.0000000", "endTime": "16:00:00.0000000",
        "timeZone": {"name": "W. Europe Standard Time"}
    });
    let serve = |hours: &serde_json::Value| {
        let answer = wiremock::ResponseTemplate::new(200).set_body_json(hours);
        let mut mailbox = microsoft(&world).mailbox();
        mailbox.serve("GET /mailboxSettings/workingHours", answer);
    };
    serve(&hours);
    let times = world.client.work_times().await.unwrap().unwrap();
    assert!(to_friday(times.days));
    assert_eq!((times.from, times.until), (450, 960));
    assert_eq!(times.zone.as_deref(), Some(BERLIN));
    // Somebody who works through the night has no such day here.
    let mut nights = hours;
    nights["startTime"] = json!("22:00:00.0000000");
    nights["endTime"] = json!("06:00:00.0000000");
    serve(&nights);
    assert_eq!(world.client.work_times().await.unwrap(), None);

    let world = World::google().await;
    assert_eq!(world.client.work_times().await.unwrap(), None);
    let time = |day: &str, from: u16, until: u16| json!({"dayOfWeek": day, "periodStart": from, "periodEnd": until});
    google(&world).describe_calendar(
        ADDRESS,
        &json!({"workingHours": {"workingHoursEnabled": true, "availableTimes": [
            time("monday", 540, 720), time("monday", 780, 1_020), time("friday", 480, 840)
        ]}}),
    );
    let times = world.client.work_times().await.unwrap().unwrap();
    assert!(to_friday(times.days));
    assert_eq!((times.from, times.until), (480, 1_020));

    // Without the permission nobody is asked, and nobody is told to sign in again.
    let client = CalendarClient::new(google(&world).calendar_config(), google(&world).tokens());
    let some = GrantedScopes::new(
        "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    );
    let client = Client::google(client.unwrap(), &some).unwrap();
    google(&world).take_asked();
    assert_eq!(client.work_times().await.unwrap(), None);
    assert_eq!(
        google(&world).asked(),
        [] as [my_mail_google::fake::Asked; 0]
    );

    let world = World::dav(true).await;
    assert_eq!(world.client.work_times().await.unwrap(), None);
}
