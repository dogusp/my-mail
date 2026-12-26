//! What comes by mail about a meeting goes into a calendar whose events are files ([`EventWork::Take`]). Who may change what is
//! `my-mail-ical`'s and tested there; here, that nothing but that reaches the file, whatever happens meanwhile.

use std::time::Duration;

use my_mail_dav::fake::{FakeDav, Fault};
use my_mail_model::{
    ActsFor, Answer, CameByMail, EventCall, EventOutcome, EventSeen, EventWork, NewItemKey, Reply,
    TakenBy, Telling, TellingChoice, Told,
};
use my_mail_provider::calendar::{Attempt, Refusal, meeting_of};

use crate::world::{BEN, Fake, LENA, World, at, done};

const ME: &str = "ann@example.org";
const SAM: &str = "sam.lee@example.net";
const UID: &str = "planning";

/// A mail about "Planning", which Lena holds on 17 March from 9 to 10 in Berlin.
#[derive(Clone)]
struct Mail {
    method: &'static str,
    uid: &'static str,
    organizer: &'static str,
    sequence: u32,
    hour: u8,
    place: &'static str,
    /// More lines of the event.
    more: String,
    from: &'static str,
    is_checked: bool,
    delegates: Vec<ActsFor>,
}

fn invitation() -> Mail {
    Mail {
        method: "REQUEST",
        uid: UID,
        organizer: LENA,
        sequence: 0,
        hour: 9,
        place: "Room 4",
        more: format!("ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{ME}\r\n"),
        from: LENA,
        is_checked: true,
        delegates: Vec::new(),
    }
}

impl Mail {
    fn event(&self, extra: &str) -> String {
        let Self {
            uid,
            organizer,
            sequence,
            hour,
            place,
            more,
            ..
        } = self;
        let mut text = format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:2027030{}T080000Z\r\nSEQUENCE:{sequence}\r\n\
             DTSTART;TZID=Europe/Berlin:20270317T{hour:02}0000\r\nDTEND;TZID=Europe/Berlin:20270317T{:02}0000\r\n\
             SUMMARY:Planning\r\nLOCATION:{place}\r\n",
            sequence + 1,
            hour + 1
        );
        if !organizer.is_empty() {
            text.extend(["ORGANIZER", extra, ":mailto:", organizer, "\r\n"]);
        }
        text + more + "END:VEVENT\r\n"
    }

    fn text(&self) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nMETHOD:{}\r\n{}END:VCALENDAR\r\n",
            self.method,
            self.event("")
        )
    }

    fn work(&self, seen: Option<EventSeen>, by: TakenBy, answer: Option<Answer>) -> EventWork {
        EventWork::Take {
            seen,
            key: NewItemKey::random(at("2027-03-05T08:00:00Z")),
            came: Box::new(CameByMail {
                text: self.text(),
                delegates: self.delegates.clone(),
            }),
            from: self.from.parse().unwrap(),
            is_checked: self.is_checked,
            by,
            answer: answer.map(|answer| Reply {
                answer,
                note: String::new(),
                proposes: None,
            }),
            shown: None,
        }
    }
}

fn fake(world: &World) -> &FakeDav {
    let Fake::Dav(fake) = &world.fake else {
        panic!("{}: not a file server", world.name);
    };
    fake
}

/// The one file of the calendar.
fn file(world: &World) -> String {
    let fake = fake(world);
    let names = fake.names("work");
    assert_eq!(names.len(), 1, "{}: {names:?}", world.name);
    fake.text("work", &names[0]).unwrap().replace("\r\n ", "")
}

/// The user's own line.
fn my_line(text: &str) -> &str {
    let mut lines = text.lines();
    let is_mine = |line: &&str| line.starts_with("ATTENDEE") && line.contains(ME);
    lines.find(is_mine).unwrap()
}

/// Puts what `mail` says into the calendar, as another program or the server did it, and reads it.
async fn hold(world: &mut World, mail: &Mail, extra: &str) -> EventSeen {
    let text = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{}END:VCALENDAR\r\n",
        mail.event(extra)
    );
    fake(world).put("work", "held.ics", text);
    world.read().await;
    world.seen("Planning", None)
}

const BY_MAIL: &str = ";SCHEDULE-AGENT=CLIENT";

async fn worlds() -> [World; 2] {
    [World::dav(true).await, World::dav(false).await]
}

#[tokio::test]
async fn an_accepted_invitation_is_in_the_calendar_and_the_mail_is_still_to_be_sent() {
    for mut world in worlds().await {
        let work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
        let saved = done(world.act(work, Telling::People).await.unwrap());
        assert_eq!(saved.told, Told::ByMail, "{}", world.name);
        assert!(saved.is_as_wished);
        let text = file(&world);
        assert!(my_line(&text).contains("PARTSTAT=ACCEPTED"), "{text}");
        assert!(
            text.contains(&format!("ORGANIZER;SCHEDULE-AGENT=CLIENT:mailto:{LENA}")),
            "{text}"
        );
        assert!(!text.contains("METHOD:"), "{text}");
        assert!(!text.contains("UNPROVED"), "{text}");
        assert_eq!(world.told(), 0, "{}", world.name);
        assert!(world.shelf.has("Planning"));
        let kept = world.kept(&world.seen("Planning", None));
        assert_eq!(meeting_of(&kept).unwrap().uid(), UID);
    }
}

#[tokio::test]
async fn an_answer_that_was_lost_is_not_made_twice() {
    for mut world in worlds().await {
        fake(&world).fail("PUT", "work", Fault::LostAnswer, 1);
        let work = invitation().work(None, TakenBy::User, Some(Answer::Tentative));
        let saved = done(world.act(work, Telling::People).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
        assert!(my_line(&file(&world)).contains("PARTSTAT=TENTATIVE"));
        assert_eq!(world.told(), 0);
    }
}

#[tokio::test]
async fn the_same_call_after_a_crash_finds_its_own_work() {
    for mut world in worlds().await {
        let work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
        let call = world.call(work, Telling::People);
        let first = done(world.send(&call, None, Attempt::First).await.unwrap());
        let before = file(&world);
        let again = done(world.send(&call, None, Attempt::Again).await.unwrap());
        assert_eq!((first.told, again.told), (Told::ByMail, Told::ByMail));
        assert_eq!(file(&world), before);
    }
}

#[tokio::test]
async fn a_declined_meeting_leaves_the_calendar_and_is_never_put_there() {
    for mut world in worlds().await {
        let work = invitation().work(None, TakenBy::User, Some(Answer::Declined));
        let saved = done(world.act(work, Telling::People).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
        assert_eq!(fake(&world).names("work"), Vec::<String>::new());

        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let work = invitation().work(Some(seen), TakenBy::User, Some(Answer::Declined));
        let call = world.call(work, Telling::People);
        let saved = done(world.send(&call, None, Attempt::First).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
        assert_eq!(fake(&world).names("work"), Vec::<String>::new());
        // The first try was not heard of.
        let saved = done(world.send(&call, None, Attempt::Again).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
        world.shelf.apply(&saved.news);
        assert!(!world.shelf.has("Planning"));
        assert_eq!(world.told(), 0);
    }
}

/// What the server put there is answered through it, and stays when it is declined.
#[tokio::test]
async fn a_meeting_of_the_server_is_answered_by_the_server() {
    let mut world = World::dav(true).await;
    let seen = hold(&mut world, &invitation(), "").await;
    let work = invitation().work(Some(seen), TakenBy::User, Some(Answer::Declined));
    let saved = done(world.act(work, Telling::People).await.unwrap());
    assert!(matches!(saved.told, Told::ByServer { .. }), "{saved:?}");
    let text = file(&world);
    assert!(my_line(&text).contains("PARTSTAT=DECLINED"), "{text}");
    assert!(!text.contains("SCHEDULE-AGENT"), "{text}");
    assert_eq!(world.told(), 1);
}

#[tokio::test]
async fn another_time_is_not_proposed_where_the_server_answers() {
    let mut world = World::dav(true).await;
    let seen = hold(&mut world, &invitation(), "").await;
    let mut work = invitation().work(Some(seen), TakenBy::User, Some(Answer::Tentative));
    let EventWork::Take {
        answer: Some(reply),
        ..
    } = &mut work
    else {
        unreachable!()
    };
    reply.proposes = Some((at("2027-03-18T08:00:00Z"), at("2027-03-18T09:00:00Z")));
    let before = file(&world);
    let refused = world.act(work, Telling::People).await.unwrap_err();
    assert!(
        matches!(refused.refusal(), Some(Refusal::Unsupported(_))),
        "{refused}"
    );
    assert_eq!(file(&world), before);
}

#[tokio::test]
async fn a_proven_change_is_taken_by_itself_and_nobody_is_told() {
    for mut world in worlds().await {
        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let moved = Mail {
            sequence: 1,
            hour: 14,
            ..invitation()
        };
        let work = moved.work(Some(seen), TakenBy::Itself, None);
        let saved = done(world.act(work, Telling::Nobody).await.unwrap());
        assert_eq!(saved.told, Told::Nobody);
        let text = file(&world);
        assert!(text.contains("20270317T140000"), "{text}");
        // It is still answered by mail.
        assert_eq!(text.matches("SCHEDULE-AGENT=CLIENT").count(), 1, "{text}");
        assert_eq!(world.told(), 0);
        assert_eq!(world.agenda(), ["03-17 14:00 Planning"]);
    }
}

/// Every row is somebody who is not believed, and the file stays as it is to the last letter.
#[tokio::test]
async fn nothing_a_stranger_sends_changes_the_calendar_by_itself() {
    let moved = Mail {
        sequence: 7,
        hour: 14,
        ..invitation()
    };
    let me = format!("ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{ME}\r\n");
    let rows = [
        (
            "nobody could check the sender",
            Mail {
                is_checked: false,
                ..moved.clone()
            },
        ),
        (
            "from somebody else",
            Mail {
                from: SAM,
                ..moved.clone()
            },
        ),
        (
            "from the user's own address",
            Mail {
                from: ME,
                ..moved.clone()
            },
        ),
        (
            "another organiser under the same number",
            Mail {
                organizer: SAM,
                from: SAM,
                ..moved.clone()
            },
        ),
        (
            "a cancellation by somebody else",
            Mail {
                method: "CANCEL",
                from: SAM,
                ..moved.clone()
            },
        ),
        (
            "an answer to somebody else's meeting",
            Mail {
                method: "REPLY",
                from: SAM,
                more: format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{SAM}\r\n"),
                ..moved.clone()
            },
        ),
        (
            "it names somebody who may send, and is from them",
            Mail {
                from: SAM,
                more: format!("{me}ATTENDEE;SENT-BY=\"mailto:{SAM}\":mailto:{BEN}\r\n"),
                ..moved
            },
        ),
    ];
    for mut world in worlds().await {
        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let before = file(&world);
        for (row, mail) in &rows {
            let work = mail.work(Some(seen.clone()), TakenBy::Itself, None);
            let outcome = world.act(work, Telling::Nobody).await.unwrap();
            assert!(
                matches!(outcome, EventOutcome::ChangedElsewhere(_)),
                "{row}: {outcome:?}"
            );
            assert_eq!(file(&world), before, "{row}");
        }
        assert_eq!(fake(&world).count("PUT"), 0);
        assert_eq!(world.told(), 0);
    }
}

/// The organiser's list can be behind what the user answered since, or ahead of it: the news is theirs, the answer is the user's.
#[tokio::test]
async fn news_of_the_organiser_never_answers_for_the_user() {
    for mut world in worlds().await {
        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let moved = Mail {
            sequence: 1,
            hour: 14,
            more: format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{ME}\r\n"),
            ..invitation()
        };
        let work = moved.work(Some(seen), TakenBy::Itself, None);
        let saved = done(world.act(work, Telling::Nobody).await.unwrap());
        assert_eq!(saved.told, Told::Nobody);
        let text = file(&world);
        assert!(text.contains("20270317T140000"), "{text}");
        assert!(my_line(&text).contains("NEEDS-ACTION"), "{text}");
        assert!(!text.contains("PARTSTAT=ACCEPTED"), "{text}");
        assert_eq!(world.told(), 0);
    }
}

#[tokio::test]
async fn no_invitation_comes_in_by_itself() {
    for mut world in worlds().await {
        let work = invitation().work(None, TakenBy::Itself, None);
        let outcome = world.act(work, Telling::Nobody).await.unwrap();
        assert!(matches!(outcome, EventOutcome::Gone), "{outcome:?}");
        assert_eq!(fake(&world).names("work"), Vec::<String>::new());
    }
}

/// The user reads that my-mail can't tell who sent it, and takes it. It is marked, so that a stranger's large number doesn't keep
/// out what the organiser says next.
#[tokio::test]
async fn what_the_user_takes_without_proof_gives_way_to_the_organiser() {
    for mut world in worlds().await {
        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let forged = Mail {
            sequence: 8,
            hour: 14,
            is_checked: false,
            ..invitation()
        };
        let work = forged.work(Some(seen.clone()), TakenBy::User, Some(Answer::Accepted));
        let saved = done(world.act(work, Telling::People).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
        let text = file(&world);
        assert!(text.contains("20270317T140000"), "{text}");
        assert!(text.contains("X-MY-MAIL-UNPROVED:TRUE"), "{text}");
        assert!(my_line(&text).contains("PARTSTAT=ACCEPTED"), "{text}");

        let real = Mail {
            sequence: 1,
            hour: 11,
            ..invitation()
        };
        let work = real.work(Some(seen), TakenBy::Itself, None);
        done(world.act(work, Telling::Nobody).await.unwrap());
        let text = file(&world);
        assert!(text.contains("20270317T110000"), "{text}");
        assert!(!text.contains("X-MY-MAIL-UNPROVED"), "{text}");
    }
}

#[tokio::test]
async fn even_the_users_click_takes_nothing_that_is_somebody_elses() {
    for mut world in worlds().await {
        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let before = file(&world);
        let mail = Mail {
            sequence: 3,
            hour: 14,
            from: SAM,
            ..invitation()
        };
        for answer in [None, Some(Answer::Accepted), Some(Answer::Declined)] {
            let work = mail.work(Some(seen.clone()), TakenBy::User, answer);
            let outcome = world.act(work, Telling::People).await.unwrap();
            assert!(
                matches!(outcome, EventOutcome::ChangedElsewhere(_)),
                "{outcome:?}"
            );
            assert_eq!(file(&world), before);
        }
    }
}

/// An invitation somebody passed on: the user isn't named in it, and answers as themselves.
#[tokio::test]
async fn a_forwarded_invitation_is_answered_by_name() {
    for mut world in worlds().await {
        let mail = Mail {
            from: SAM,
            more: format!("ATTENDEE:mailto:{BEN}\r\n"),
            ..invitation()
        };
        let work = mail.work(None, TakenBy::User, Some(Answer::Accepted));
        let saved = done(world.act(work, Telling::People).await.unwrap());
        assert_eq!(saved.told, Told::ByMail);
        let text = file(&world);
        assert!(my_line(&text).contains("PARTSTAT=ACCEPTED"), "{text}");
        assert_eq!(world.told(), 0);
    }
}

#[tokio::test]
async fn a_meeting_nobody_can_answer_is_only_added() {
    for mut world in worlds().await {
        let mail = Mail {
            organizer: "",
            ..invitation()
        };
        let work = mail.work(None, TakenBy::User, Some(Answer::Accepted));
        let refused = world.act(work, Telling::People).await.unwrap_err();
        assert!(
            matches!(refused.refusal(), Some(Refusal::NotInvited)),
            "{refused}"
        );
        assert_eq!(fake(&world).count("PUT"), 0);

        let work = mail.work(None, TakenBy::User, None);
        let call = world.call(work, Telling::Nobody);
        let saved = done(world.send(&call, None, Attempt::First).await.unwrap());
        assert_eq!(saved.told, Told::Nobody);
        let text = file(&world);
        assert!(text.contains("SUMMARY:Planning"), "{text}");
        // The answer of the server was lost.
        done(world.send(&call, None, Attempt::Again).await.unwrap());
        assert_eq!(file(&world), text);
        assert_eq!(world.told(), 0);
        // The same number with another time is another meeting.
        let other = Mail { hour: 14, ..mail };
        let work = other.work(None, TakenBy::User, None);
        let outcome = world.act(work, Telling::Nobody).await.unwrap();
        assert!(matches!(outcome, EventOutcome::ChangedElsewhere(_)));
        assert_eq!(file(&world), text);
    }
}

/// "Update my calendar": another room, and what the user answered stays.
#[tokio::test]
async fn another_room_leaves_the_answer_as_it_is() {
    for mut world in worlds().await {
        let accepted = Mail {
            more: format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{ME}\r\n"),
            ..invitation()
        };
        let seen = hold(&mut world, &accepted, BY_MAIL).await;
        let mail = Mail {
            sequence: 1,
            place: "Room 2",
            is_checked: false,
            ..invitation()
        };
        let work = mail.work(Some(seen), TakenBy::User, None);
        let saved = done(world.act(work, Telling::Nobody).await.unwrap());
        assert_eq!(saved.told, Told::Nobody);
        let text = file(&world);
        assert!(text.contains("LOCATION:Room 2"), "{text}");
        assert!(my_line(&text).contains("PARTSTAT=ACCEPTED"), "{text}");
        assert_eq!(world.told(), 0);
    }
}

#[tokio::test]
async fn a_cancellation_is_marked_and_the_meeting_stays() {
    for mut world in worlds().await {
        let seen = hold(&mut world, &invitation(), BY_MAIL).await;
        let mail = Mail {
            method: "CANCEL",
            sequence: 1,
            ..invitation()
        };
        let work = mail.work(Some(seen.clone()), TakenBy::Itself, None);
        done(world.act(work, Telling::Nobody).await.unwrap());
        let text = file(&world);
        assert!(text.contains("STATUS:CANCELLED"), "{text}");
        // A meeting that is off can't be accepted any more.
        let work = invitation().work(Some(seen), TakenBy::User, Some(Answer::Accepted));
        let outcome = world.act(work, Telling::People).await.unwrap();
        assert!(
            matches!(outcome, EventOutcome::ChangedElsewhere(_)),
            "{outcome:?}"
        );
        assert_eq!(file(&world), text);
        assert_eq!(world.told(), 0);
    }
}

/// The old mail is answered after the meeting has moved: what the user said yes to is not there any more.
#[tokio::test]
async fn an_answer_to_an_old_time_is_not_given() {
    for mut world in worlds().await {
        let later = Mail {
            sequence: 2,
            hour: 16,
            ..invitation()
        };
        let seen = hold(&mut world, &later, BY_MAIL).await;
        let before = file(&world);
        let work = invitation().work(Some(seen.clone()), TakenBy::User, Some(Answer::Accepted));
        let outcome = world.act(work, Telling::People).await.unwrap();
        assert!(
            matches!(outcome, EventOutcome::ChangedElsewhere(_)),
            "{outcome:?}"
        );
        assert_eq!(file(&world), before);
        // Another room alone is no reason.
        let other_room = Mail {
            hour: 16,
            place: "Room 2",
            ..invitation()
        };
        let work = other_room.work(Some(seen), TakenBy::User, Some(Answer::Accepted));
        done(world.act(work, Telling::People).await.unwrap());
        let text = file(&world);
        assert!(text.contains("LOCATION:Room 4"), "{text}");
        assert!(my_line(&text).contains("PARTSTAT=ACCEPTED"), "{text}");
    }
}

fn own_meeting() -> Mail {
    Mail {
        organizer: ME,
        more: format!(
            "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{BEN}\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{LENA}\r\n"
        ),
        ..invitation()
    }
}

fn reply_of(who: &str, answer: &str, from: &'static str, is_checked: bool) -> Mail {
    Mail {
        method: "REPLY",
        more: format!("ATTENDEE;PARTSTAT={answer}:mailto:{who}\r\n"),
        from,
        is_checked,
        ..own_meeting()
    }
}

#[tokio::test]
async fn a_guests_answer_comes_onto_the_list() {
    let line = |text: &str, who: &str| {
        let mut lines = text.lines();
        let is_theirs = |line: &&str| line.starts_with("ATTENDEE") && line.contains(who);
        lines.find(is_theirs).unwrap().to_owned()
    };
    let mut world = World::dav(false).await;
    let seen = hold(&mut world, &own_meeting(), "").await;
    let proven = reply_of(BEN, "ACCEPTED", BEN, true);
    let work = proven.work(Some(seen.clone()), TakenBy::Itself, None);
    let saved = done(world.act(work, Telling::Nobody).await.unwrap());
    assert_eq!(saved.told, Told::Nobody);
    assert!(line(&file(&world), BEN).contains("PARTSTAT=ACCEPTED"));

    // The same without proof waits for the button.
    let unsure = reply_of(LENA, "DECLINED", LENA, false);
    let before = file(&world);
    let work = unsure.work(Some(seen.clone()), TakenBy::Itself, None);
    let outcome = world.act(work, Telling::Nobody).await.unwrap();
    assert!(matches!(outcome, EventOutcome::ChangedElsewhere(_)));
    assert_eq!(file(&world), before);
    let work = unsure.work(Some(seen.clone()), TakenBy::User, None);
    let call = world.call(work, Telling::Nobody);
    done(world.send(&call, None, Attempt::First).await.unwrap());
    let text = file(&world);
    assert!(line(&text, LENA).contains("PARTSTAT=DECLINED"), "{text}");
    assert!(line(&text, LENA).contains("X-MY-MAIL-UNPROVED"), "{text}");
    // Once more it says nothing new.
    done(world.send(&call, None, Attempt::Again).await.unwrap());
    assert_eq!(file(&world), text);

    // Somebody else's word about Lena is not taken, whoever presses.
    let forged = Mail {
        sequence: 1,
        ..reply_of(LENA, "ACCEPTED", SAM, true)
    };
    for by in [TakenBy::Itself, TakenBy::User] {
        let work = forged.work(Some(seen.clone()), by, None);
        let outcome = world.act(work, Telling::Nobody).await.unwrap();
        assert!(matches!(outcome, EventOutcome::ChangedElsewhere(_)));
        assert_eq!(file(&world), text);
    }
}

/// Lets somebody else write while the answer to the first question of the server is on its way.
async fn meanwhile(world: &World, work: EventWork, other: impl FnOnce(&FakeDav)) -> EventOutcome {
    let call = EventCall {
        calendar: world.calendar.clone(),
        work,
        telling: Telling::People,
        at: at("2027-03-05T09:00:00Z"),
    };
    let fake = fake(world);
    let before = fake.count("REPORT");
    fake.fail("REPORT", "work", Fault::Late(Duration::from_millis(400)), 1);
    let (outcome, ()) = tokio::join!(world.send(&call, None, Attempt::First), async {
        while fake.count("REPORT") == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        other(fake);
    });
    outcome.unwrap()
}

fn as_file(mail: &Mail) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{}END:VCALENDAR\r\n",
        mail.event(BY_MAIL)
    )
}

#[tokio::test]
async fn what_others_write_meanwhile_is_judged_again() {
    let mut world = World::dav(false).await;
    let seen = hold(&mut world, &invitation(), BY_MAIL).await;
    let work = invitation().work(Some(seen.clone()), TakenBy::User, Some(Answer::Accepted));
    // Another room: the answer is still one to the same time.
    let outcome = meanwhile(&world, work.clone(), |fake| {
        let mail = Mail {
            sequence: 1,
            place: "Room 2",
            ..invitation()
        };
        fake.put("work", "held.ics", as_file(&mail));
    })
    .await;
    done(outcome);
    let text = file(&world);
    assert!(text.contains("LOCATION:Room 2"), "{text}");
    assert!(my_line(&text).contains("PARTSTAT=ACCEPTED"), "{text}");

    // Another time: it is not.
    let mail = Mail {
        sequence: 2,
        hour: 15,
        ..invitation()
    };
    let there = as_file(&mail);
    let outcome = meanwhile(&world, work, |fake| {
        fake.put("work", "held.ics", there.clone());
    })
    .await;
    assert!(
        matches!(outcome, EventOutcome::ChangedElsewhere(_)),
        "{outcome:?}"
    );
    assert_eq!(fake(&world).text("work", "held.ics"), Some(there));
}

/// The server puts the invitation there itself while the user answers: there is one afterwards, under the server's name.
#[tokio::test]
async fn a_meeting_that_came_in_meanwhile_is_not_there_twice() {
    let world = World::dav(false).await;
    let work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
    let outcome = meanwhile(&world, work, |fake| {
        fake.put("work", "by-the-server.ics", as_file(&invitation()));
    })
    .await;
    assert_eq!(done(outcome).told, Told::ByMail);
    assert_eq!(fake(&world).names("work"), ["by-the-server.ics"]);
    assert!(my_line(&file(&world)).contains("PARTSTAT=ACCEPTED"));
}

#[tokio::test]
async fn one_that_is_gone_is_not_made_anew_by_a_change() {
    let mut world = World::dav(false).await;
    let seen = hold(&mut world, &invitation(), BY_MAIL).await;
    fake(&world).remove("work", "held.ics");
    let moved = Mail {
        sequence: 1,
        hour: 14,
        ..invitation()
    };
    for by in [TakenBy::Itself, TakenBy::User] {
        let work = moved.work(Some(seen.clone()), by, None);
        let outcome = world.act(work, Telling::Nobody).await.unwrap();
        assert!(matches!(outcome, EventOutcome::Gone), "{outcome:?}");
    }
    assert_eq!(fake(&world).names("work"), Vec::<String>::new());
}

#[tokio::test]
async fn a_colleague_the_organiser_named_is_believed() {
    let mut world = World::dav(false).await;
    let seen = hold(&mut world, &invitation(), BY_MAIL).await;
    let moved = Mail {
        sequence: 1,
        hour: 14,
        from: SAM,
        delegates: vec![ActsFor {
            who: SAM.parse().unwrap(),
            them: LENA.parse().unwrap(),
        }],
        ..invitation()
    };
    let work = moved.work(Some(seen), TakenBy::Itself, None);
    done(world.act(work, Telling::Nobody).await.unwrap());
    assert!(file(&world).contains("20270317T140000"));
}

#[tokio::test]
async fn one_day_of_a_series_is_answered_alone() {
    let mut world = World::dav(false).await;
    let series = Mail {
        more: format!("RRULE:FREQ=DAILY;COUNT=5\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{ME}\r\n"),
        ..invitation()
    };
    let seen = hold(&mut world, &series, BY_MAIL).await;
    let one = Mail {
        sequence: 1,
        hour: 14,
        more: format!(
            "RECURRENCE-ID;TZID=Europe/Berlin:20270317T090000\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{ME}\r\n"
        ),
        ..invitation()
    };
    let work = one.work(Some(seen.clone()), TakenBy::User, Some(Answer::Declined));
    let saved = done(world.act(work, Telling::People).await.unwrap());
    assert_eq!(saved.told, Told::ByMail);
    let text = file(&world);
    assert_eq!(text.matches("PARTSTAT=DECLINED").count(), 1, "{text}");
    assert_eq!(text.matches("PARTSTAT=NEEDS-ACTION").count(), 1, "{text}");

    // A day that is not one of them.
    let none = Mail {
        more: one.more.replace("20270317T090000", "20270327T090000"),
        ..one
    };
    let work = Mail {
        method: "CANCEL",
        ..none
    }
    .work(Some(seen), TakenBy::User, None);
    let outcome = world.act(work, Telling::Nobody).await.unwrap();
    assert!(matches!(outcome, EventOutcome::ChangedElsewhere(_)));
    assert_eq!(file(&world), text);
}

/// Where the mail is my-mail's to send, nobody has to be asked who sends it, even if the server doesn't say what it does.
#[tokio::test]
async fn a_server_that_does_not_say_who_invites_is_no_question_here() {
    let mut world = World::dav(true).await;
    fake(&world).fail("OPTIONS", "", Fault::status(500), 1_000);
    let work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
    let saved = done(world.act(work, Telling::People).await.unwrap());
    assert_eq!((saved.told, world.told()), (Told::ByMail, 0));
    // The same for a second answer to it.
    world.read().await;
    let seen = world.seen("Planning", None);
    let work = invitation().work(Some(seen), TakenBy::User, Some(Answer::Tentative));
    let saved = done(world.act(work, Telling::People).await.unwrap());
    assert_eq!((saved.told, world.told()), (Told::ByMail, 0));
}

/// Whoever chose that nobody is told is heard here too.
#[tokio::test]
async fn the_choice_who_invites_is_kept() {
    let mut world = World::dav(false).await;
    let work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
    let quiet = Telling::Chosen(TellingChoice::Nobody);
    let saved = done(world.act(work, quiet).await.unwrap());
    assert_eq!(saved.told, Told::Nobody);
}

#[tokio::test]
async fn what_is_no_message_is_refused_before_anything_is_asked() {
    let mut world = World::dav(false).await;
    let bad = [
        String::new(),
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n".to_owned(),
        invitation()
            .text()
            .replace("METHOD:REQUEST", "METHOD:PUBLISH"),
        invitation().text().replace("END:VCALENDAR\r\n", ""),
        invitation().text() + &"X".repeat(my_mail_model::MAX_CAME),
        invitation().text().replace(
            "END:VCALENDAR",
            "BEGIN:VEVENT\r\nUID:other\r\nDTSTART:20270317T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR",
        ),
    ];
    for text in bad {
        let mut work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
        if let EventWork::Take { came, .. } = &mut work {
            came.text.clone_from(&text);
        }
        let refused = world.act(work, Telling::People).await.unwrap_err();
        assert!(
            matches!(refused.refusal(), Some(Refusal::Invalid(_))),
            "{refused}"
        );
    }
    let answer = [
        (TakenBy::Itself, Answer::Accepted),
        (TakenBy::User, Answer::None),
    ];
    for (by, answer) in answer {
        let work = invitation().work(None, by, Some(answer));
        let refused = world.act(work, Telling::People).await.unwrap_err();
        assert!(matches!(refused.refusal(), Some(Refusal::Invalid(_))));
    }
    assert_eq!(fake(&world).count("PUT"), 0);
}

/// Where the server judges such mails itself, my-mail doesn't.
#[tokio::test]
async fn only_calendars_of_files_take_a_mail() {
    for mut world in [World::microsoft().await, World::google().await] {
        let work = invitation().work(None, TakenBy::User, Some(Answer::Accepted));
        let refused = world.act(work, Telling::People).await.unwrap_err();
        assert!(
            matches!(refused.refusal(), Some(Refusal::NotOffered)),
            "{}: {refused}",
            world.name
        );
        assert_eq!(world.writes(), 0);
    }
}
