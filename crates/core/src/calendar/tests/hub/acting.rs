use my_mail_compose::UndoWindow;
use my_mail_model::{
    AttendeeKind, CalendarId, EmailAddress, EventDraft, EventId, EventTime, EventWish, Invitee,
    MoveCall, NewItemKey, Telling, TellingChoice, Timestamp,
};
use my_mail_store::{ItemCall, ItemsAdded, NewItemChange};

use super::*;
use crate::calendar::{
    Act, Agreed, Asks, Cannot, Decision, NotNow, Nudge, Pull, Question, Shift, Stands, Step,
    ToldGuests, WaitingChange, WallTime, Which,
};

/// How the hub answered what the user did.
#[derive(Debug, PartialEq)]
pub(super) enum Answer {
    Done {
        step: i64,
        undoes: bool,
        tells: usize,
    },
    Asks(Question, bool),
    Cannot(Cannot),
    /// It is this person's meeting.
    Theirs(String),
    /// It can be proposed: when the meeting is, when it was to be, and whose it is.
    Proposes((Timestamp, Timestamp), (Timestamp, Timestamp), String),
    Nothing,
}

impl Bench {
    pub(super) async fn acts(&mut self, act: &Act, agreed: Agreed) -> Answer {
        self.request += 1;
        let asked = self.request;
        self.send(CalendarCommand::Act {
            request: asked,
            act: act.clone(),
            agreed,
        });
        loop {
            let (request, answer) = match self.event().await {
                CalendarEvent::Done {
                    request,
                    step,
                    undo_until,
                    tells,
                    whom,
                } => {
                    self.whom = whom;
                    let undoes = undo_until.is_some();
                    (
                        request,
                        Answer::Done {
                            step,
                            undoes,
                            tells,
                        },
                    )
                }
                CalendarEvent::Asks {
                    request,
                    question,
                    was_changed,
                } => (request, Answer::Asks(*question, was_changed)),
                CalendarEvent::CannotBeDone { request, why } => (request, Answer::Cannot(why)),
                CalendarEvent::OnlyTheirs { request, organiser } => {
                    (request, Answer::Theirs(organiser.label().to_owned()))
                }
                CalendarEvent::CanPropose {
                    request,
                    now,
                    wanted,
                    organiser,
                } => {
                    let who = organiser.map(|who| who.label().to_owned());
                    let answer = Answer::Proposes(now, wanted, who.unwrap_or_default());
                    (request, answer)
                }
                CalendarEvent::NothingToDo { request } => (request, Answer::Nothing),
                _ => continue,
            };
            assert_eq!(request, asked);
            return answer;
        }
    }

    pub(super) async fn does(&mut self, act: &Act, agreed: Agreed) -> i64 {
        match self.acts(act, agreed).await {
            Answer::Done { step, .. } => step,
            other => panic!("{other:?}"),
        }
    }

    pub(super) async fn undoes(&mut self, step: i64) -> bool {
        self.send(CalendarCommand::Undo { step });
        loop {
            if let CalendarEvent::Undone { step: of, is_done } = self.event().await {
                assert_eq!(of, step);
                return is_done;
            }
        }
    }

    /// The time in which it could be taken back is over.
    pub(super) fn waits_out(&self) {
        self.clock.pass(60_000, false);
    }

    async fn first_calendar(&self) -> my_mail_model::CalendarId {
        self.store.calendars().await.unwrap()[0].id
    }
}

pub(super) fn key(view: &ShownView, title: &str) -> Key {
    let row = view.rows.iter().find(|row| row.title == title);
    row.unwrap().key.clone()
}

pub(super) fn only(which: Which) -> Agreed {
    Agreed {
        which: Some(which),
        ..Agreed::default()
    }
}

/// To two hours later.
pub(super) fn later(key: Key) -> Act {
    let at = |minute| WallTime {
        day: tuesday(),
        minute,
    };
    Act::Shift {
        key,
        by: Shift::Pulled(Pull {
            is_end: false,
            from: at(570),
            to: at(690),
            step: Step::Quarter,
        }),
    }
}

pub(super) fn delete(key: Key) -> Act {
    Act::Delete {
        key,
        note: String::new(),
    }
}

pub(super) fn titled(key: Key, title: &str) -> Act {
    Act::Change {
        key,
        wish: Box::new(EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        }),
    }
}

/// So many events are at the server.
pub(super) async fn holds(fake: &FakeDav, collection: &str, wanted: usize) {
    let waiting = async {
        while fake.names(collection).len() != wanted {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let in_time = tokio::time::timeout(PATIENCE, waiting).await;
    in_time.unwrap_or_else(|_| panic!("{collection}: {:?}", fake.names(collection)));
}

pub(super) async fn text_has(fake: &FakeDav, name: &str, wanted: &str) {
    let waiting = async {
        loop {
            let text = fake.text("work", name).unwrap_or_default();
            if text.contains(wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let in_time = tokio::time::timeout(PATIENCE, waiting).await;
    in_time.unwrap_or_else(|_| panic!("{wanted}: {:?}", fake.text("work", name)));
}

/// Every day at half past nine since the Monday before.
pub(super) fn daily() -> String {
    event(
        "daily",
        "DTSTART:20261221T083000Z\r\nDTEND:20261221T090000Z\r\nRRULE:FREQ=DAILY;COUNT=10",
    )
}

/// A meeting the user holds, with two people and a room.
pub(super) fn meeting() -> String {
    event(
        "review",
        "DTSTART:20261222T103000Z\r\nDTEND:20261222T110000Z\r\nORGANIZER:mailto:me1@example.com\r\n\
         ATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com\r\nATTENDEE:mailto:mara@example.org\r\n\
         ATTENDEE:mailto:sam@example.org\r\nATTENDEE;CUTYPE=ROOM:mailto:room@example.org",
    )
}

#[tokio::test]
async fn a_new_event_shows_at_once_and_goes_when_undo_is_over() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    let act = Act::Make {
        calendar: bench.first_calendar().await,
        draft: Box::new(EventDraft {
            time: EventTime::AllDay {
                first: tuesday(),
                until: tuesday().plus(1),
            },
            says: EventWish {
                title: Some("Trip".to_owned()),
                ..EventWish::default()
            },
        }),
    };
    let step = bench.does(&act, Agreed::default()).await;
    let view = bench.has(&["Trip", "stand-up"]).await;
    assert_eq!(view.rows[0].saving, Saving::Waiting);
    assert!(bench.undoes(step).await);
    bench.has(&["stand-up"]).await;
    assert_eq!(fake.names("work").len(), 1);

    let step = bench.does(&act, Agreed::default()).await;
    bench.waits_out();
    bench
        .view(|view| names(view).len() == 2 && view.rows[0].saving == Saving::Saved)
        .await;
    assert_eq!(fake.names("work").len(), 2);
    assert!(!bench.undoes(step).await, "it is at the server");
    bench.stop().await;
}

/// No server has it yet, as Undo is still there: it is changed, deleted and brought back like any other.
#[tokio::test]
async fn an_event_that_no_server_has_yet_is_changed_and_deleted() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    let trip = Act::Make {
        calendar: bench.first_calendar().await,
        draft: Box::new(EventDraft {
            time: EventTime::AllDay {
                first: tuesday(),
                until: tuesday().plus(1),
            },
            says: EventWish {
                title: Some("Trip".to_owned()),
                ..EventWish::default()
            },
        }),
    };
    bench.does(&trip, Agreed::default()).await;
    let view = bench.has(&["Trip", "stand-up"]).await;
    let made = key(&view, "Trip");
    let gone = bench.does(&delete(made.clone()), Agreed::default()).await;
    bench.has(&["stand-up"]).await;
    assert!(bench.undoes(gone).await);
    bench.has(&["Trip", "stand-up"]).await;
    bench
        .does(&titled(made.clone(), "Journey"), Agreed::default())
        .await;
    bench.has(&["Journey", "stand-up"]).await;
    assert_eq!(fake.names("work").len(), 1, "nothing went out yet");

    bench.waits_out();
    holds(&fake, "work", 2).await;
    let names_there = fake.names("work");
    let name = names_there.iter().find(|name| *name != "stand-up.ics");
    text_has(&fake, name.unwrap(), "SUMMARY:Journey").await;

    // Made and deleted before anything goes out: nothing of it stays, and the server never hears of it.
    let before = (fake.count("PUT"), fake.count("DELETE"));
    bench.does(&trip, Agreed::default()).await;
    let view = bench.has(&["Journey", "Trip", "stand-up"]).await;
    let made = key(&view, "Trip");
    bench.does(&delete(made), Agreed::default()).await;
    bench.has(&["Journey", "stand-up"]).await;
    bench.goes().await;
    holds(&fake, "work", 2).await;
    assert_eq!((fake.count("PUT"), fake.count("DELETE")), before);
    bench.stop().await;
}

#[tokio::test]
async fn an_event_is_dragged_nudged_renamed_and_deleted() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    let stand_up = key(&view, "stand-up");
    let nothing = Act::Shift {
        key: stand_up.clone(),
        by: Shift::Nudged(vec![Nudge::Later, Nudge::Earlier]),
    };
    let nothing = bench.acts(&nothing, Agreed::default()).await;
    assert_eq!(nothing, Answer::Nothing);

    let answer = bench
        .acts(&later(stand_up.clone()), Agreed::default())
        .await;
    assert!(
        matches!(
            answer,
            Answer::Done {
                undoes: true,
                tells: 0,
                ..
            }
        ),
        "{answer:?}"
    );
    let nudge = Act::Shift {
        key: stand_up.clone(),
        by: Shift::Nudged(vec![Nudge::Later, Nudge::Later]),
    };
    bench.does(&nudge, Agreed::default()).await;
    bench
        .does(&titled(stand_up.clone(), "coffee"), Agreed::default())
        .await;
    bench.waits_out();
    text_has(&fake, "stand-up.ics", "SUMMARY:coffee").await;
    // At half past nine, two hours and a half hour later, in Berlin.
    text_has(&fake, "stand-up.ics", "DTSTART:20261222T110000Z").await;
    bench
        .does(&delete(stand_up.clone()), Agreed::default())
        .await;
    bench.has(&[]).await;
    bench.waits_out();
    holds(&fake, "work", 0).await;
    let gone = bench.acts(&delete(stand_up), Agreed::default()).await;
    assert_eq!(gone, Answer::Cannot(Cannot::Gone));
    bench.stop().await;
}

#[tokio::test]
async fn which_meetings_of_a_series_are_meant_is_asked() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["daily"]).await;
    let act = later(key(&view, "daily"));
    let asked = bench.acts(&act, Agreed::default()).await;
    let Answer::Asks(Question::Which { one, later, series }, false) = asked else {
        panic!("{asked:?}")
    };
    assert!(one && later);
    assert_eq!(series.title.as_str(), "daily");

    let step = bench.does(&act, only(Which::OnlyThis)).await;
    let view = bench
        .view(|view| {
            view.rows
                .first()
                .is_some_and(|row| row.saving == Saving::Waiting)
        })
        .await;
    assert_eq!(names(&view), ["daily"]);
    assert!(bench.undoes(step).await);
    bench.has(&["daily"]).await;
    bench.does(&act, only(Which::All)).await;
    bench.waits_out();
    // Of the first one, on Monday.
    text_has(&fake, "daily.ics", "DTSTART:20261221T103000Z").await;
    assert_eq!(fake.names("work").len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn this_one_and_all_later_ones_makes_two_series_or_ends_one() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["daily"]).await;
    let daily = key(&view, "daily");
    let later_ones = only(Which::ThisAndLater);
    bench.does(&titled(daily.clone(), "walk"), later_ones).await;
    bench.waits_out();
    bench
        .view(|view| names(view) == ["walk"] && view.rows[0].saving == Saving::Saved)
        .await;
    holds(&fake, "work", 2).await;
    bench.show(View::Day, Goal::Day(day(2026, 12, 23)));
    let view = bench
        .view(|view| {
            view.days.iter().any(|shown| shown.day == day(2026, 12, 23)) && names(view) == ["walk"]
        })
        .await;
    bench.does(&delete(key(&view, "walk")), later_ones).await;
    bench.waits_out();
    bench.has(&[]).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_meeting_is_called_off_only_after_the_question_and_who_tells_is_kept() {
    let fake = dav().await;
    // It never says whether it writes to people.
    fake.fail("OPTIONS", "", Fault::status(403), 1000);
    fake.remove("work", "stand-up.ics");
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["review"]).await;
    let act = delete(key(&view, "review"));
    let asked = bench.acts(&act, Agreed::default()).await;
    let Answer::Asks(Question::Cancel { guests, .. }, false) = asked else {
        panic!("{asked:?}")
    };
    assert_eq!(guests, 2, "neither the user nor the room");
    let cancels = Agreed {
        cancels: true,
        ..Agreed::default()
    };
    let asked = bench.acts(&act, cancels).await;
    assert_eq!(
        asked,
        Answer::Asks(
            Question::WhoTells {
                guests: 2,
                account: bench.account(0)
            },
            false
        )
    );
    let silently = Agreed {
        tells: Some((TellingChoice::Nobody, true)),
        ..cancels
    };
    let answer = bench.acts(&act, silently).await;
    let Answer::Done { step, tells: 0, .. } = answer else {
        panic!("{answer:?}")
    };
    assert!(bench.undoes(step).await);
    let kept = bench.store.telling_choices().await.unwrap();
    assert_eq!(kept, [(bench.account(0), TellingChoice::Nobody)]);
    // It is not asked again.
    let answer = bench.acts(&act, cancels).await;
    assert!(
        matches!(answer, Answer::Done { tells: 0, .. }),
        "{answer:?}"
    );
    bench.stop().await;
}

#[tokio::test]
async fn what_people_hear_of_waits_as_long_as_a_mail() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["review"]).await;
    let act = later(key(&view, "review"));
    let answer = bench.acts(&act, Agreed::default()).await;
    let Answer::Done {
        step,
        undoes: true,
        tells: 2,
    } = answer
    else {
        panic!("{answer:?}")
    };
    // One can write to them beside it: the room and the user are not among them.
    let addresses = |bench: &Bench| -> Vec<String> {
        let all = bench.whom.iter();
        all.map(|one| one.address.as_str().to_owned()).collect()
    };
    assert_eq!(addresses(&bench), ["mara@example.org", "sam@example.org"]);
    assert!(bench.undoes(step).await);
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Off);
    let answer = bench.acts(&act, Agreed::default()).await;
    assert!(
        matches!(
            answer,
            Answer::Done {
                undoes: false,
                tells: 2,
                ..
            }
        ),
        "{answer:?}"
    );
    text_has(&fake, "review.ics", "DTSTART:20261222T123000Z").await;
    // Of anything but another time there is nothing to write about, and who is invited with it hears of it too.
    let review = || key(&view, "review");
    let change = |wish| Act::Change {
        key: review(),
        wish: Box::new(wish),
    };
    let renamed = change(EventWish {
        title: Some("Offsite".to_owned()),
        ..EventWish::default()
    });
    bench.does(&renamed, Agreed::default()).await;
    assert_eq!(addresses(&bench), [] as [&str; 0]);
    let jonas = Invitee {
        address: "jonas@example.org".parse::<EmailAddress>().unwrap(),
        name: "Jonas".to_owned(),
        kind: AttendeeKind::Required,
    };
    let room = Invitee {
        address: "room@example.org".parse::<EmailAddress>().unwrap(),
        name: String::new(),
        kind: AttendeeKind::Resource,
    };
    let moved = change(EventWish {
        time: Some(EventTime::AllDay {
            first: tuesday(),
            until: tuesday().plus(1),
        }),
        people: Some(vec![jonas, room]),
        ..EventWish::default()
    });
    bench.does(&moved, Agreed::default()).await;
    assert_eq!(addresses(&bench), ["jonas@example.org"]);
    bench.stop().await;
}

#[tokio::test]
async fn somebody_elses_meeting_stays_where_it_is() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    let theirs = meeting().replace(
        "ORGANIZER:mailto:me1@example.com",
        "ORGANIZER:mailto:mara@example.org",
    );
    fake.put("work", "review.ics", theirs);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["review"]).await;
    let review = key(&view, "review");
    // Another time is theirs to say, and the user hears whose it is.
    let moved = bench.acts(&later(review.clone()), Agreed::default()).await;
    assert_eq!(moved, Answer::Theirs("mara@example.org".to_owned()));
    let mine = titled(review.clone(), "mine");
    let renamed = bench.acts(&mine, Agreed::default()).await;
    assert_eq!(renamed, Answer::Cannot(Cannot::NotOffered));
    let declined = bench.acts(&delete(review), Agreed::default()).await;
    assert_eq!(declined, Answer::Cannot(Cannot::Decline));
    bench.stop().await;
}

#[tokio::test]
async fn an_event_goes_to_another_calendar() {
    let fake = dav().await;
    fake.add_collection(Kind::Calendars, "home", "Home");
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    let calendars = bench.store.calendars().await.unwrap();
    let from = view.rows[0].calendar.unwrap();
    let to = calendars.iter().find(|one| one.id != from).unwrap().id;
    let act = |to| Act::Move {
        key: key(&view, "stand-up"),
        to,
    };
    let nothing = bench.acts(&act(from), Agreed::default()).await;
    assert_eq!(nothing, Answer::Nothing);
    bench.does(&act(to), Agreed::default()).await;
    bench
        .view(|view| {
            view.rows
                .first()
                .is_some_and(|row| row.calendar == Some(to))
        })
        .await;
    bench.waits_out();
    holds(&fake, "work", 0).await;
    holds(&fake, "home", 1).await;
    bench.stop().await;
}

/// Whoever can only read a calendar writes down for themselves what is in it.
#[tokio::test]
async fn an_event_that_can_only_be_read_is_copied() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.add_collection(Kind::Calendars, "club", "Club");
    let hike = "DTSTART:20261222T103000Z\r\nDTEND:20261222T110000Z\r\nDESCRIPTION:Bring a coat.\r\n\
         ORGANIZER:mailto:mara@example.org\r\nATTENDEE:mailto:mara@example.org\r\nATTENDEE:mailto:sam@example.org\r\n\
         TRANSP:TRANSPARENT\r\nCLASS:PRIVATE\r\nLOCATION:Old mill";
    fake.put("club", "hike.ics", event("hike", hike));
    fake.set_privileges("club", &["read"]);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["hike"]).await;
    let (hike, club) = (key(&view, "hike"), view.rows[0].calendar.unwrap());
    let calendars = bench.store.calendars().await.unwrap();
    let work = calendars.iter().find(|one| one.id != club).unwrap().id;
    bench.looks_at(1, Some(hike.clone()));
    let details = bench.details(1, |details| details.words.is_some()).await;
    assert!(details.allowed.copies);
    let deleted = bench.acts(&delete(hike.clone()), Agreed::default()).await;
    let read_only = Answer::Cannot(Cannot::NotNow(NotNow::ReadOnly));
    assert_eq!(deleted, read_only);

    let act = |to| Act::Copy {
        key: hike.clone(),
        to,
    };
    // It can't go where nothing can be added.
    assert_eq!(bench.acts(&act(club), Agreed::default()).await, read_only);
    let copied = bench.acts(&act(work), Agreed::default()).await;
    let Answer::Done {
        step,
        undoes: true,
        tells: 0,
    } = copied
    else {
        panic!("{copied:?}")
    };
    let view = bench.has(&["hike", "hike"]).await;
    assert!(view.rows.iter().any(|row| row.calendar == Some(work)));
    assert!(bench.undoes(step).await);
    bench.has(&["hike"]).await;

    bench.does(&act(work), Agreed::default()).await;
    bench.waits_out();
    holds(&fake, "work", 1).await;
    let text = fake.text("work", &fake.names("work")[0]).unwrap();
    for word in [
        "SUMMARY:hike",
        "Bring a coat.",
        "Old mill",
        "TRANSP:TRANSPARENT",
        "CLASS:PRIVATE",
        "20261222T",
    ] {
        assert!(text.contains(word), "{word}: {text}");
    }
    assert!(
        !text.contains("ATTENDEE") && !text.contains("ORGANIZER"),
        "{text}"
    );
    assert_eq!(fake.names("club").len(), 1);

    // Without a calendar of one's own there is none to copy it to.
    fake.set_privileges("work", &["read"]);
    bench.send(CalendarCommand::Refresh);
    bench.details(1, |details| !details.allowed.copies).await;
    bench.stop().await;
}

#[tokio::test]
async fn an_invitation_that_was_let_go_is_not_sent_again_unasked() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["review"]).await;
    let person = |address: &str| Invitee {
        address: address.parse::<EmailAddress>().unwrap(),
        name: String::new(),
        kind: AttendeeKind::Required,
    };
    let act = Act::Change {
        key: key(&view, "review"),
        wish: Box::new(EventWish {
            people: Some(vec![
                person("mara@example.org"),
                person("sam@example.org"),
                person("lena@example.org"),
            ]),
            ..EventWish::default()
        }),
    };
    // Nobody knows whether it was done, and then it is refused.
    fake.fail("PUT", "work", Fault::LostRequest, 1);
    fake.fail("PUT", "work", Fault::status(403), 1000);
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Off);
    bench.does(&act, Agreed::default()).await;
    let failed = bench.stopped_change().await;
    assert!(failed.told.invited);
    bench.send(CalendarCommand::LetGo {
        id: failed.id,
        knows: failed.told,
        with: Vec::new(),
    });
    while !bench.store.waiting_items().await.unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    fake.recover();
    let asked = bench.acts(&act, Agreed::default()).await;
    let Answer::Asks(Question::SecondMail { told, .. }, false) = asked else {
        panic!("{asked:?}")
    };
    assert_eq!(
        bench.store.waiting_items().await.unwrap(),
        [],
        "only looked at"
    );
    let knows = Agreed {
        knows: told,
        ..Agreed::default()
    };
    bench.does(&act, knows).await;
    text_has(&fake, "review.ics", "lena@example.org").await;
    bench.stop().await;
}

#[tokio::test]
async fn what_was_kept_before_cannot_be_changed_and_a_full_disk_is_said() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    let draft = bench.acts(&delete(Key::Draft(1)), Agreed::default()).await;
    assert_eq!(draft, Answer::Cannot(Cannot::NotRead));
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database.busy_timeout(PATIENCE).unwrap();
    let refuse =
        "CREATE TRIGGER full BEFORE INSERT ON item_changes BEGIN SELECT RAISE(ABORT, 'full'); END";
    database.execute_batch(refuse).unwrap();
    let act = delete(key(&view, "stand-up"));
    let answer = bench.acts(&act, Agreed::default()).await;
    assert_eq!(answer, Answer::Cannot(Cannot::NotWritten));
    database.execute_batch("DROP TRIGGER full").unwrap();
    bench.does(&act, Agreed::default()).await;
    bench.has(&[]).await;
    bench.stop().await;
}

/// What was agreed to about the losses is still agreed to when it is asked who tells the others.
#[tokio::test]
async fn one_question_after_the_other_comes_to_an_end() {
    let fake = dav().await;
    // It never says whether it writes to people.
    fake.fail("OPTIONS", "", Fault::status(403), 1000);
    fake.remove("work", "stand-up.ics");
    let people = "ORGANIZER:mailto:me1@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com\r\n\
                  ATTENDEE;PARTSTAT=ACCEPTED:mailto:mara@example.org\r\n";
    let series = daily().replace("RRULE", &format!("{people}RRULE")).replace(
        "END:VCALENDAR",
        &format!(
            "BEGIN:VEVENT\r\nUID:daily@example.org\r\nDTSTAMP:20261201T080000Z\r\n\
                 RECURRENCE-ID:20261224T083000Z\r\nDTSTART:20261224T140000Z\r\n\
                 DTEND:20261224T143000Z\r\nSUMMARY:another\r\n{people}END:VEVENT\r\nEND:VCALENDAR"
        ),
    );
    fake.put("work", "daily.ics", series);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["daily"]).await;
    let act = later(key(&view, "daily"));
    let mut agreed = only(Which::ThisAndLater);
    let mut asked = Vec::new();
    loop {
        match bench.acts(&act, agreed).await {
            Answer::Asks(Question::LaterLose(losses), _) => {
                assert!(!losses.is_empty());
                asked.push("losses");
                agreed.losses = true;
            }
            Answer::Asks(Question::WhoTells { guests: 1, .. }, _) => {
                asked.push("who tells");
                agreed.tells = Some((TellingChoice::Nobody, false));
            }
            Answer::Done { tells: 0, .. } => break,
            other => panic!("{other:?}"),
        }
        assert!(asked.len() < 3, "{asked:?}");
    }
    assert_eq!(asked, ["losses", "who tells"]);
    assert_eq!(bench.store.telling_choices().await.unwrap(), []);
    bench.stop().await;
}

/// "This one and all later ones" was agreed to, and before it is sent somebody writes `series`. What it asks then.
async fn cut_meanwhile(
    fake: &FakeDav,
    bench: &mut Bench,
    act: impl Fn(Key) -> Act,
    series: String,
) -> WaitingChange {
    agreed_meanwhile(fake, bench, act, series).await;
    bench.stopped_change().await
}

/// The same up to where the user says that it is to be done all the same.
async fn agreed_meanwhile(
    fake: &FakeDav,
    bench: &mut Bench,
    act: impl Fn(Key) -> Act,
    series: String,
) {
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["daily"]).await;
    let act = act(key(&view, "daily"));
    bench.does(&act, only(Which::ThisAndLater)).await;
    fake.put("work", "daily.ics", series);
    bench.send(CalendarCommand::Refresh);
    bench.waits_out();
    let changed = bench.stopped_change().await;
    assert_eq!(changed.stands, Stands::Asks(Asks::ChangedElsewhere));
    // "Do it all the same" says nothing of what is lost by it.
    bench.send(CalendarCommand::Decide {
        id: changed.id,
        decision: Decision::GoOn,
        knows: ToldGuests::default(),
    });
}

#[tokio::test]
async fn a_cut_that_would_lose_something_by_now_asks_and_goes_on() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    // Whoever said yes to it at half past nine is asked anew.
    let people = "ORGANIZER:mailto:me1@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com\r\n\
                  ATTENDEE;PARTSTAT=ACCEPTED:mailto:mara@example.org\r\nRRULE";
    let changed = daily().replace("RRULE", people);
    let stopped = cut_meanwhile(&fake, &mut bench, later, changed).await;
    assert_eq!(stopped.stands, Stands::Asks(Asks::LosesSomething));
    let go_on = Act::GoOn { id: stopped.id };
    let asked = bench.acts(&go_on, Agreed::default()).await;
    let Answer::Asks(Question::LaterLose(losses), false) = asked else {
        panic!("{asked:?}")
    };
    assert!(!losses.is_empty());
    assert_eq!(fake.names("work").len(), 1, "nothing is done unasked");
    let agreed = Agreed {
        losses: true,
        ..Agreed::default()
    };
    let answer = bench.acts(&go_on, agreed).await;
    let step = stopped.step;
    let undoes = false;
    assert_eq!(
        answer,
        Answer::Done {
            step,
            undoes,
            tells: 0
        }
    );
    holds(&fake, "work", 2).await;
    let over = bench.acts(&go_on, agreed).await;
    assert_eq!(over, Answer::Cannot(Cannot::TooLate));
    bench.stop().await;
}

#[tokio::test]
async fn a_cut_with_nothing_before_it_any_more_is_for_the_whole_series_once_the_user_says_so() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let begins_today = daily()
        .replace("20261221T083000Z", "20261222T083000Z")
        .replace("20261221T090000Z", "20261222T090000Z");
    let stopped = cut_meanwhile(&fake, &mut bench, |key| titled(key, "walk"), begins_today).await;
    assert_eq!(stopped.stands, Stands::Asks(Asks::WholeSeries));
    let go_on = Act::GoOn { id: stopped.id };
    let asked = bench.acts(&go_on, Agreed::default()).await;
    assert_eq!(asked, Answer::Asks(Question::WholeSeries, false));
    bench.does(&go_on, only(Which::All)).await;
    text_has(&fake, "daily.ics", "SUMMARY:walk").await;
    assert_eq!(fake.names("work").len(), 1, "no second series");
    bench.stop().await;
}

/// The daily series begins with the meeting it was cut at by now, and the cut asks whether it may be for the whole series.
async fn whole_by_now(others: Vec<Where>) -> (FakeDav, Bench, WaitingChange) {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut places = vec![at_dav(&fake).await];
    places.extend(others);
    let mut bench = Bench::new(places).await;
    let begins_today = daily()
        .replace("20261221T083000Z", "20261222T083000Z")
        .replace("20261221T090000Z", "20261222T090000Z");
    let stopped = cut_meanwhile(&fake, &mut bench, |key| titled(key, "walk"), begins_today).await;
    assert_eq!(stopped.stands, Stands::Asks(Asks::WholeSeries));
    (fake, bench, stopped)
}

/// The later part, which a cut that waits makes.
fn made_by(bench: &Bench, cut: &WaitingChange) -> EventId {
    let made = "SELECT makes_id FROM item_changes WHERE id = ?1";
    let made = bench
        .database()
        .query_row(made, [cut.id.raw()], |row| row.get(0));
    EventId::from_raw(made.unwrap()).unwrap()
}

/// What was changed of the later part alone can't come along, and nobody loses it unasked.
#[tokio::test]
async fn a_cut_that_becomes_the_whole_series_says_which_later_changes_go() {
    let (fake, mut bench, stopped) = whole_by_now(Vec::new()).await;
    let made = made_by(&bench, &stopped);
    bench.rename_event(made, "run").await;
    let go_on = Act::GoOn { id: stopped.id };
    let asks = |others| Answer::Asks(Question::GoesWith { others }, false);
    assert_eq!(bench.acts(&go_on, only(Which::All)).await, asks(1));
    // One more came while they were asked.
    bench.rename_event(made, "swim").await;
    let agreed = Agreed {
        goes_with: true,
        ..only(Which::All)
    };
    assert_eq!(bench.acts(&go_on, agreed).await, asks(2));
    let waiting = bench.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 3, "nothing was done");
    assert_eq!(waiting[0].id, stopped.id);

    bench.does(&go_on, agreed).await;
    text_has(&fake, "daily.ics", "SUMMARY:walk").await;
    assert_eq!(fake.names("work").len(), 1, "no second series");
    let over = async {
        while !bench.store.waiting_items().await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, over).await.unwrap();
    bench.stop().await;
}

/// "They hold for what was shown last": a yes to what was not shown is none.
#[tokio::test]
async fn nobody_agrees_to_later_changes_they_were_not_shown() {
    let (_fake, mut bench, stopped) = whole_by_now(Vec::new()).await;
    let made = made_by(&bench, &stopped);
    bench.rename_event(made, "run").await;
    let agreed = Agreed {
        goes_with: true,
        ..only(Which::All)
    };
    let asked = bench.acts(&Act::GoOn { id: stopped.id }, agreed).await;
    assert_eq!(asked, Answer::Asks(Question::GoesWith { others: 1 }, false));
    assert_eq!(bench.store.waiting_items().await.unwrap().len(), 2);
    bench.stop().await;
}

/// The series is to go to another calendar after the cut. Nothing takes the place of the cut then, and the cut isn't lost by that.
#[tokio::test]
async fn a_cut_whose_series_is_to_be_moved_stays_as_it_is() {
    let second = FakeDav::start(Manner::default()).await;
    let (_fake, mut bench, stopped) = whole_by_now(vec![at_dav(&second).await]).await;
    let target = bench.account(1);
    let read = async {
        loop {
            let all = bench.store.calendars().await.unwrap();
            if let Some(one) = all.into_iter().find(|one| one.account == target) {
                return one.record.calendar.id;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let to = tokio::time::timeout(PATIENCE, read).await.unwrap();
    let cut = bench.store.waiting_items().await.unwrap().remove(0);
    let ItemCall::Event(call) = &cut.call else {
        panic!("{cut:?}")
    };
    let change = NewItemChange {
        account: cut.account,
        call: ItemCall::Move(MoveCall {
            from: call.calendar.clone(),
            event: call.work.seen().unwrap().id.clone(),
            account: Some(target),
            to,
            key: NewItemKey::random(Timestamp::now()),
            telling: Telling::Nobody,
            called_off: None,
            at: Timestamp::now(),
        }),
        kept: bench.store.item_kept(cut.id).await.unwrap(),
    };
    let added = bench.store.add_item_changes(vec![change], None).await;
    assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
    let before = bench.store.waiting_items().await.unwrap();
    assert_eq!(before.len(), 2);
    let go_on = Act::GoOn { id: stopped.id };
    let answer = bench.acts(&go_on, only(Which::All)).await;
    assert_eq!(answer, Answer::Cannot(Cannot::StillMoving));
    assert_eq!(bench.store.waiting_items().await.unwrap(), before);
    assert_eq!(second.names("work").len(), 0);
    bench.stop().await;
}

/// A file has all of a series in it: a meeting somebody moved meanwhile comes along into the new one.
#[tokio::test]
async fn a_cut_takes_along_what_somebody_else_made_of_a_later_meeting() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let other = "BEGIN:VEVENT\r\nUID:daily@example.org\r\nDTSTAMP:20261201T080000Z\r\n\
                 RECURRENCE-ID:20261224T083000Z\r\nDTSTART:20261224T140000Z\r\n\
                 DTEND:20261224T143000Z\r\nSUMMARY:another\r\nEND:VEVENT\r\nEND:VCALENDAR";
    let changed = daily().replace("END:VCALENDAR", other);
    agreed_meanwhile(&fake, &mut bench, |key| titled(key, "walk"), changed).await;
    holds(&fake, "work", 2).await;
    // The new series is written first, and then the old one ends: until then the meeting is there twice, and never missing.
    let mut with_it = Vec::new();
    for _ in 0..200 {
        let names = fake.names("work");
        let texts = names.iter().map(|name| fake.text("work", name).unwrap());
        with_it = texts
            .filter(|text| text.contains("SUMMARY:another"))
            .collect();
        assert_ne!(with_it, Vec::<String>::new());
        if with_it.len() == 1 {
            break;
        }
        bench.send(CalendarCommand::Refresh);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(with_it.len(), 1);
    assert!(
        with_it[0].contains("SUMMARY:walk"),
        "it is in the new series"
    );
    bench.stop().await;
}

/// Somebody else writes to the event while the user is asked about it: what they agreed to was about another one.
#[tokio::test]
async fn what_was_agreed_to_holds_only_for_the_event_the_user_saw() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.fail("OPTIONS", "", Fault::status(403), 1000);
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["review"]).await;
    let act = delete(key(&view, "review"));
    let asked = bench.acts(&act, Agreed::default()).await;
    assert!(
        matches!(asked, Answer::Asks(Question::Cancel { .. }, false)),
        "{asked:?}"
    );
    fake.put(
        "work",
        "review.ics",
        meeting().replace("SUMMARY:review", "SUMMARY:party"),
    );
    bench.send(CalendarCommand::Refresh);
    bench.has(&["party"]).await;
    let agreed = Agreed {
        cancels: true,
        tells: Some((TellingChoice::Nobody, false)),
        ..Agreed::default()
    };
    let asked = bench.acts(&act, agreed).await;
    assert!(
        matches!(asked, Answer::Asks(Question::Cancel { .. }, true)),
        "{asked:?}"
    );
    bench.does(&act, agreed).await;
    bench.stop().await;
}

/// A meeting goes from one account to another. Whichever server leaves it open who tells the guests, "Always do this" is for its account.
#[tokio::test]
async fn always_is_kept_for_the_account_that_was_asked_about() {
    for undecided in [0, 1] {
        let fakes = [dav().await, FakeDav::start(Manner::default()).await];
        fakes[0].remove("work", "stand-up.ics");
        fakes[0].put("work", "review.ics", meeting());
        fakes[undecided].fail("OPTIONS", "", Fault::status(403), 1000);
        let places = vec![at_dav(&fakes[0]).await, at_dav(&fakes[1]).await];
        let mut bench = Bench::new(places).await;
        bench.show(View::Day, Goal::Today);
        let view = bench.has(&["review"]).await;
        let to = loop {
            let all = bench.store.calendars().await.unwrap();
            if let Some(one) = all.iter().find(|one| one.account == bench.account(1)) {
                break one.id;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let act = Act::Move {
            key: key(&view, "review"),
            to,
        };
        let mut agreed = Agreed::default();
        let mut asked = Vec::new();
        loop {
            match bench.acts(&act, agreed).await {
                Answer::Asks(Question::Move { .. }, _) => agreed.losses = true,
                Answer::Asks(Question::WhoTells { account, .. }, _) => {
                    asked.push(account);
                    agreed.tells = Some((TellingChoice::Nobody, true));
                }
                Answer::Done { .. } => break,
                other => panic!("{other:?}"),
            }
            assert!(asked.len() < 2, "{asked:?}");
        }
        let account = bench.account(undecided);
        assert_eq!(asked, [account]);
        let kept = bench.store.telling_choices().await.unwrap();
        assert_eq!(kept, [(account, TellingChoice::Nobody)]);
        // For this move it holds for the other account too, for which my-mail would have written.
        assert_eq!(bench.moving().await, [SILENT, SILENT]);
        bench.goes().await;
        assert_eq!(bench.sent().await, []);
        bench.stop().await;
    }
}

/// Where the server says who tells people nothing was asked, and nothing is kept.
#[tokio::test]
async fn always_is_not_kept_where_nobody_asked() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["review"]).await;
    let agreed = Agreed {
        tells: Some((TellingChoice::Nobody, true)),
        ..Agreed::default()
    };
    bench.does(&later(key(&view, "review")), agreed).await;
    assert_eq!(bench.store.telling_choices().await.unwrap(), []);
    bench.stop().await;
}

/// Two accounts, and a meeting with a guest in the first; the calendar of the second.
pub(super) async fn between(first: &FakeDav, second: &FakeDav) -> (Bench, Key, CalendarId) {
    first.remove("work", "stand-up.ics");
    first.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(first).await, at_dav(second).await]).await;
    bench.show(View::Day, Goal::Today);
    let key = key(&bench.has(&["review"]).await, "review");
    let target = bench.account(1);
    let read = async {
        loop {
            let all = bench.store.calendars().await.unwrap();
            if let Some(one) = all.iter().find(|one| one.account == target) {
                return one.id;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let to = tokio::time::timeout(PATIENCE, read).await.unwrap();
    (bench, key, to)
}

/// Moves it, agreeing to what goes; the accounts that were asked about, and the call.
pub(super) async fn moved(
    bench: &mut Bench,
    key: Key,
    to: CalendarId,
) -> (Vec<AccountId>, MoveCall) {
    let act = Act::Move { key, to };
    let (mut agreed, mut asked) = (Agreed::default(), Vec::new());
    loop {
        match bench.acts(&act, agreed).await {
            Answer::Asks(Question::Move { .. }, _) if !agreed.losses => agreed.losses = true,
            Answer::Asks(Question::WhoTells { account, .. }, _) if asked.is_empty() => {
                asked.push(account);
                agreed.tells = Some((TellingChoice::ByMail, false));
            }
            Answer::Done { .. } => break,
            other => panic!("{other:?}"),
        }
    }
    (asked, bench.move_call().await)
}

impl Bench {
    /// The move that waits.
    async fn move_call(&self) -> MoveCall {
        match &self.store.waiting_items().await.unwrap()[0].call {
            ItemCall::Move(call) => call.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// Whether people hear that it is gone from where it was, and that it is where it goes.
    async fn moving(&self) -> [Telling; 2] {
        let call = self.move_call().await;
        [call.telling_here(), call.telling]
    }
}

const SILENT: Telling = Telling::Chosen(TellingChoice::Nobody);

/// "Always nobody" was said of one of the two accounts. Its server's mail stays away, and the other one's goes as that account has it.
#[tokio::test]
async fn what_always_holds_for_one_account_silences_no_other() {
    for silent in [0, 1] {
        let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
        let (mut bench, key, to) = between(&first, &second).await;
        let account = bench.account(silent);
        let nobody = Some(TellingChoice::Nobody);
        let kept = bench.store.set_telling_choice(account, nobody).await;
        kept.unwrap();
        let (asked, call) = moved(&mut bench, key, to).await;
        assert_eq!(asked, [], "no server leaves it open who tells them");
        let told = [call.telling_here(), call.telling];
        assert_eq!(told[silent], SILENT);
        assert_eq!(told[1 - silent], Telling::People);
        bench.stop().await;
    }
}

/// Neither server says whether it tells people: each account's own answer counts, and the one that has none is asked about.
#[tokio::test]
async fn who_tells_is_asked_of_the_account_that_has_no_answer() {
    for silent in [0, 1] {
        let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
        for fake in [&first, &second] {
            fake.fail("OPTIONS", "", Fault::status(403), usize::MAX);
        }
        let (mut bench, key, to) = between(&first, &second).await;
        let account = bench.account(silent);
        let nobody = Some(TellingChoice::Nobody);
        let kept = bench.store.set_telling_choice(account, nobody).await;
        kept.unwrap();
        let (asked, call) = moved(&mut bench, key, to).await;
        assert_eq!(asked, [bench.account(1 - silent)]);
        let told = [call.telling_here(), call.telling];
        assert_eq!(told[silent], SILENT);
        assert_eq!(told[1 - silent], Telling::Chosen(TellingChoice::ByMail));
        bench.stop().await;
    }
}

/// Neither account has an answer: one question, and its answer holds for both.
#[tokio::test]
async fn what_is_said_once_holds_for_every_server_that_leaves_it_open() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    for fake in [&first, &second] {
        fake.fail("OPTIONS", "", Fault::status(403), usize::MAX);
    }
    let (mut bench, key, to) = between(&first, &second).await;
    let (asked, call) = moved(&mut bench, key, to).await;
    assert_eq!(asked.len(), 1);
    let by_mail = Telling::Chosen(TellingChoice::ByMail);
    assert_eq!([call.telling_here(), call.telling], [by_mail, by_mail]);
    bench.stop().await;
}

/// What a move comes to depends on whether anybody hears of it, so that is asked first.
#[tokio::test]
async fn who_tells_is_asked_before_what_the_move_comes_to() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    for fake in [&first, &second] {
        fake.fail("OPTIONS", "", Fault::status(403), usize::MAX);
    }
    let (mut bench, key, to) = between(&first, &second).await;
    let act = Act::Move { key, to };
    let asked = bench.acts(&act, Agreed::default()).await;
    assert!(
        matches!(asked, Answer::Asks(Question::WhoTells { .. }, _)),
        "{asked:?}"
    );
    for (choice, stays_silent) in [
        (TellingChoice::Nobody, true),
        (TellingChoice::ByMail, false),
    ] {
        let agreed = Agreed {
            tells: Some((choice, false)),
            ..Agreed::default()
        };
        match bench.acts(&act, agreed).await {
            Answer::Asks(
                Question::Move {
                    mails, is_silent, ..
                },
                _,
            ) => {
                assert_eq!(is_silent, stays_silent, "{choice:?}");
                assert!(mails.two + mails.only_cancelled > 0, "{mails:?}");
            }
            other => panic!("{other:?}"),
        }
    }
    bench.stop().await;
}

/// Where a server certainly tells nobody my-mail writes itself, and nobody is asked. Whoever says "nobody" now silences both, but not what
/// always holds for one of them; "always" is kept for no account that was not asked about.
#[tokio::test]
async fn nobody_holds_for_the_whole_move_but_for_what_always_holds() {
    for always in [None, Some(0), Some(1)] {
        let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
        let (mut bench, key, to) = between(&first, &second).await;
        let by_mail = TellingChoice::ByMail;
        if let Some(place) = always {
            let account = bench.account(place);
            let kept = bench.store.set_telling_choice(account, Some(by_mail));
            kept.await.unwrap();
        }
        // What goes is looked at once before it is agreed to.
        let act = Act::Move { key, to };
        let asked = bench.acts(&act, Agreed::default()).await;
        assert!(matches!(asked, Answer::Asks(Question::Move { .. }, _)));
        let agreed = Agreed {
            losses: true,
            tells: Some((TellingChoice::Nobody, true)),
            ..Agreed::default()
        };
        bench.does(&act, agreed).await;
        let mut wanted = [SILENT, SILENT];
        if let Some(place) = always {
            wanted[place] = Telling::Chosen(by_mail);
        }
        assert_eq!(bench.moving().await, wanted);
        let writes: Vec<_> = always.iter().map(|place| bench.account(*place)).collect();
        let kept = bench.store.telling_choices().await.unwrap();
        let expected: Vec<_> = writes.iter().map(|account| (*account, by_mail)).collect();
        assert_eq!(kept, expected);
        bench.goes().await;
        let sent = bench.sent().await.into_iter();
        assert_eq!(sent.map(|mail| mail.0).collect::<Vec<_>>(), writes);
        bench.stop().await;
    }
}
