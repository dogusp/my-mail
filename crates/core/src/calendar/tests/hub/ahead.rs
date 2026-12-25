//! The card and the reminders over a real store and made-up servers, while the calendar is not on the screen.

use wiremock::ResponseTemplate;

use super::*;
use crate::ParentWindow;
use crate::calendar::{Card, CardContent, MissedReminder, RemindAct, Reminder, Ringing, SnoozeBy};
use crate::mail::tests::fake::FakeGraph;

const MINUTE: i64 = 60_000;
const LINK: &str = "https://teams.microsoft.com/meet/1";

/// At half past nine in Berlin, with a reminder a quarter of an hour before.
fn reminded(uid: &str, more: &str) -> String {
    let alarm = "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT15M\r\nEND:VALARM";
    let time = "DTSTART:20261222T083000Z\r\nDTEND:20261222T090000Z";
    event(uid, &format!("{time}\r\n{more}{alarm}"))
}

async fn with(uid: &str, more: &str) -> FakeDav {
    let fake = FakeDav::start(Manner::default()).await;
    fake.put("work", &format!("{uid}.ics"), reminded(uid, more));
    fake
}

impl Bench {
    /// The next word of the card, a reminder or the list that is as wanted.
    async fn ahead<T>(&mut self, wanted: impl Fn(&CalendarEvent) -> Option<T>) -> T {
        loop {
            let event = match self.ahead.pop_front() {
                Some(event) => event,
                None => self.any_event().await,
            };
            if let Some(found) = wanted(&event) {
                return found;
            }
        }
    }

    async fn card(&mut self, title: &str) -> Card {
        self.ahead(|event| match event {
            CalendarEvent::Card(card) => match &card.content {
                CardContent::Meeting(meeting) if meeting.title == title => Some(card.clone()),
                _ => None,
            },
            _ => None,
        })
        .await
    }

    async fn reminder(&mut self) -> Reminder {
        self.ahead(|event| match event {
            CalendarEvent::Reminder(Some(reminder)) => Some((**reminder).clone()),
            _ => None,
        })
        .await
    }

    async fn no_reminder(&mut self) {
        self.ahead(|event| matches!(event, CalendarEvent::Reminder(None)).then_some(()))
            .await;
    }

    async fn missed(&mut self) -> Vec<MissedReminder> {
        self.ahead(|event| match event {
            CalendarEvent::Missed(missed) => Some(missed.clone()),
            _ => None,
        })
        .await
    }

    async fn more(&mut self) -> Vec<MissedReminder> {
        self.ahead(|event| match event {
            CalendarEvent::MoreReminders(more) => Some(more.clone()),
            _ => None,
        })
        .await
    }

    async fn rings(&mut self) -> Box<Ringing> {
        match self.note().await {
            Note::Rings(ringing) => ringing,
            other => panic!("{other:?}"),
        }
    }

    async fn note(&mut self) -> Note {
        let note = tokio::time::timeout(PATIENCE, self.notes.recv()).await;
        note.expect("a note in time").unwrap()
    }

    /// Time goes by to so many minutes after eight.
    fn at(&self, minutes: i64) {
        let eight = local("2026-12-22T08:00").unix_millis();
        let now = crate::agenda::clock::Clock::now(&self.clock)
            .wall
            .unix_millis();
        self.clock.pass(eight + minutes * MINUTE - now, false);
    }

    async fn stored_marks(&self, wanted: usize) -> Vec<my_mail_store::ReminderMark> {
        let read = async {
            loop {
                let marks = self.store.reminder_marks().await.unwrap();
                if marks.len() == wanted {
                    return marks;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, read).await.unwrap()
    }

    /// my-mail ends, and starts again over the same data.
    pub(super) async fn starts_again(&mut self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        done.await.unwrap();
        self.opens_again();
    }

    fn opens_again(&mut self) {
        let (tx, rx) = mpsc::unbounded_channel();
        let opened = open(Parts {
            store: self.store.clone(),
            clients: Clients::new(GraphConfig::default(), self.store.clone()),
            mailboxes: self.mailboxes.subscribe(),
            places: self.places.clone(),
            network: self.network.subscribe(),
            settings: self.settings.subscribe(),
            config: config(),
            cache: Some(self.dir.path().join("cache")),
            desktop: self.desktop.clone(),
            clock: self.clock.clone(),
            protects: Some(self.marks.clone()),
            events: EventSink::new(tx),
        });
        (self.inputs, self.notes, self.events) = (opened.inputs, opened.notes, Events::new(rx));
        self.ahead.clear();
        self.hub = tokio::spawn(opened.run);
    }
}

#[tokio::test]
async fn the_card_is_there_without_the_calendar_and_goes_with_its_setting() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let card = bench.card("stand-up").await;
    assert_eq!(card.as_of, None);
    // Another meeting comes before it.
    let sooner = event(
        "sooner",
        "DTSTART:20261222T080000Z\r\nDTEND:20261222T081500Z",
    );
    fake.put("work", "sooner.ics", sooner);
    bench.send(CalendarCommand::Refresh);
    bench.card("sooner").await;
    let hidden = |event: &CalendarEvent| match event {
        CalendarEvent::Card(card) if card.content == CardContent::Hidden => Some(()),
        _ => None,
    };
    bench.settings.send_modify(|all| all.next_meeting = false);
    bench.ahead(hidden).await;
    bench.settings.send_modify(|all| all.next_meeting = true);
    bench.card("sooner").await;
    // Whoever comes late hears all of it.
    bench.settle().await;
    bench.ahead.clear();
    bench.send(CalendarCommand::TellAhead);
    bench.card("sooner").await;
    bench.no_reminder().await;
    assert_eq!(bench.missed().await, []);
    assert_eq!(bench.more().await, []);
    bench.stop().await;
}

#[tokio::test]
async fn a_reminder_rings_is_put_off_and_done() {
    let fake = with("review", "").await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.card("review").await;
    bench.at(75);
    let reminder = bench.reminder().await;
    assert_eq!(reminder.title, "review");
    assert_eq!(
        reminder.countdown,
        Some(crate::agenda::Countdown::StartsIn(15))
    );
    let all: Vec<_> = reminder.snoozes.iter().map(|one| one.by).collect();
    assert_eq!(
        all,
        [
            SnoozeBy::FiveMinutes,
            SnoozeBy::TenMinutes,
            SnoozeBy::UntilStart
        ]
    );
    let note = bench.rings().await;
    assert_eq!((note.title.as_str(), note.can_join), ("review", false));
    assert_eq!(bench.store.reminder_marks().await.unwrap(), []);

    // The countdown goes on, and it is the same ringing.
    bench.at(76);
    let later = bench.reminder().await;
    assert_eq!(later.ring, reminder.ring);
    let snooze = CalendarCommand::Remind {
        key: reminder.key.clone(),
        act: RemindAct::Snooze(SnoozeBy::FiveMinutes),
    };
    bench.send(snooze);
    bench.no_reminder().await;
    assert!(matches!(bench.note().await, Note::Over(key) if key == reminder.key));
    let until = Some(local("2026-12-22T09:21"));
    assert_eq!(bench.stored_marks(1).await[0].snoozed_until, until);
    bench.at(81);
    assert_ne!(bench.reminder().await.ring, reminder.ring);
    bench.rings().await;
    let done = |key: &Key| CalendarCommand::Remind {
        key: key.clone(),
        act: RemindAct::Done,
    };
    bench.send(done(&reminder.key));
    bench.no_reminder().await;
    // What is done stays done, whatever is read again.
    bench.send(done(&reminder.key));
    bench.send(CalendarCommand::Refresh);
    bench.settle().await;
    bench.at(82);
    bench.settle().await;
    let again = bench.ahead.iter();
    assert!(
        !again
            .into_iter()
            .any(|event| matches!(event, CalendarEvent::Reminder(Some(_))))
    );
    bench.stop().await;
}

#[tokio::test]
async fn what_came_while_it_was_closed_is_in_one_list() {
    let fake = with("review", "").await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.card("review").await;
    // It is closed over the time of the reminder.
    let (reply, done) = oneshot::channel();
    bench.inputs.send(Input::Shutdown(reply)).unwrap();
    done.await.unwrap();
    bench.at(95);
    bench.opens_again();
    let missed = bench.missed().await;
    assert_eq!(missed.len(), 1);
    assert_eq!(missed[0].title, "review");
    bench.settle().await;
    assert!(
        bench.notes.try_recv().is_err(),
        "never several notifications"
    );
    // It comes again until the user has seen it, and not after that.
    bench.starts_again().await;
    assert_eq!(bench.missed().await.len(), 1);
    bench.send(CalendarCommand::GotIt);
    assert_eq!(bench.missed().await, []);
    bench.stored_marks(1).await;
    bench.starts_again().await;
    bench.card("review").await;
    bench.settle().await;
    assert!(
        !bench
            .ahead
            .iter()
            .any(|event| matches!(event, CalendarEvent::Missed(_)))
    );
    bench.stop().await;
}

/// It rang, and my-mail ended before anybody dealt with it.
#[tokio::test]
async fn what_rang_and_was_left_alone_is_in_the_list_after_a_start() {
    let fake = with("review", "").await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.card("review").await;
    bench.at(75);
    let reminder = bench.reminder().await;
    bench.starts_again().await;
    let missed = bench.missed().await;
    assert_eq!(missed.len(), 1);
    assert_eq!(missed[0].key, reminder.key);
    bench.send(CalendarCommand::Remind {
        key: reminder.key,
        act: RemindAct::Done,
    });
    assert_eq!(bench.missed().await, []);
    assert_eq!(bench.stored_marks(1).await[0].minutes, 15);
    bench.stop().await;
}

/// Whatever the user may do in them, a calendar they subscribed to and one that somebody shared don't remind.
#[tokio::test]
async fn neither_a_subscribed_nor_a_shared_calendar_reminds() {
    let fake = with("review", "").await;
    fake.add_collection(Kind::Calendars, "feed", "Feed");
    fake.subscribe("feed");
    fake.put("feed", "match.ics", reminded("match", ""));
    fake.add_collection(Kind::Calendars, "ben", "Ben");
    fake.set_owner("ben", "ben@example.org");
    fake.set_privileges("ben", &["read", "write"]);
    fake.put("ben", "dentist.ics", reminded("dentist", ""));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let all = |view: &ShownView| view.known == Known::Current && view.rows.len() == 3;
    bench.view(all).await;
    bench.settle().await;
    bench.at(75);
    let reminder = bench.reminder().await;
    assert_eq!(reminder.title, "review");
    assert_eq!(bench.rings().await.title, "review");
    bench.send(CalendarCommand::Remind {
        key: reminder.key,
        act: RemindAct::Done,
    });
    // No other one is behind it.
    bench.no_reminder().await;
    bench.stop().await;
}

/// The same invitation in two accounts. While it rings, the answer changes, and the other copy speaks for the meeting.
#[tokio::test]
async fn a_meeting_in_two_accounts_rings_once() {
    let invited = |number: u8, answer: &str| {
        let people = format!(
            "ORGANIZER:mailto:mara@example.org\r\nATTENDEE;PARTSTAT={answer}:mailto:me{number}@example.com\r\n"
        );
        reminded("review", &people)
    };
    let (first, second) = (
        FakeDav::start(Manner::default()).await,
        FakeDav::start(Manner::default()).await,
    );
    first.put("work", "review.ics", invited(1, "TENTATIVE"));
    second.put("work", "review.ics", invited(2, "NEEDS-ACTION"));
    let mut bench = Bench::new(vec![at_dav(&first).await, at_dav(&second).await]).await;
    bench.show(View::Day, Goal::Today);
    let both = |view: &ShownView| view.known == Known::Current && view.rows.len() == 2;
    bench.view(both).await;
    bench.settle().await;
    bench.at(75);
    let before = bench.reminder().await;
    bench.rings().await;
    second.put("work", "review.ics", invited(2, "ACCEPTED"));
    bench.round().await;
    let another = |event: &CalendarEvent| match event {
        CalendarEvent::Reminder(Some(now)) if now.key != before.key => Some((**now).clone()),
        _ => None,
    };
    let now = bench.ahead(another).await;
    assert_eq!(now.ring, before.ring, "the same ringing");
    assert!(bench.notes.try_recv().is_err());
    // The notification still has the name it rang with.
    bench.send(CalendarCommand::Remind {
        key: before.key.clone(),
        act: RemindAct::Done,
    });
    bench.no_reminder().await;
    assert!(matches!(bench.note().await, Note::Over(key) if key == before.key));
    let marks = bench.stored_marks(2).await;
    assert!(marks.iter().all(|mark| mark.snoozed_until.is_none()));
    // Answered otherwise once more, it stays done.
    second.put("work", "review.ics", invited(2, "NEEDS-ACTION"));
    bench.round().await;
    bench.at(76);
    bench.settle().await;
    assert!(bench.notes.try_recv().is_err());
    bench.starts_again().await;
    bench.card("review").await;
    bench.settle().await;
    let is_missed = |event: &CalendarEvent| matches!(event, CalendarEvent::Missed(_));
    assert!(!bench.ahead.iter().any(is_missed));
    bench.stop().await;
}

/// An hour before, and again a quarter of an hour before, whether the first was dealt with or not.
#[tokio::test]
async fn each_reminder_of_an_event_rings() {
    let earlier =
        "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT1H\r\nEND:VALARM\r\n";
    for is_done in [true, false] {
        let fake = with("review", earlier).await;
        let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
        bench.card("review").await;
        bench.at(30);
        let first = bench.reminder().await;
        bench.rings().await;
        if is_done {
            bench.send(CalendarCommand::Remind {
                key: first.key.clone(),
                act: RemindAct::Done,
            });
            bench.no_reminder().await;
            assert_eq!(bench.stored_marks(1).await[0].minutes, 60);
            assert!(matches!(bench.note().await, Note::Over(_)));
        }
        bench.at(75);
        let again = |event: &CalendarEvent| match event {
            CalendarEvent::Reminder(Some(now)) if now.ring != first.ring => Some(now.key.clone()),
            _ => None,
        };
        assert_eq!(bench.ahead(again).await, first.key);
        if !is_done {
            // Its first notification goes, and there is one.
            assert!(matches!(bench.note().await, Note::Over(key) if key == first.key));
        }
        bench.rings().await;
        bench.stop().await;
    }
}

/// So many reviews and what begins before them, all with their reminder at a quarter past nine; the desktop was told of three.
async fn many(reviews: usize) -> (FakeDav, Bench) {
    let fake = FakeDav::start(Manner::default()).await;
    for number in 0..reviews {
        let uid = format!("review{number}");
        fake.put("work", &format!("{uid}.ics"), reminded(&uid, ""));
    }
    // It begins before them, with its reminder at the same time.
    let time = "DTSTART:20261222T082000Z\r\nDTEND:20261222T083000Z";
    let alarm = "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT5M\r\nEND:VALARM";
    let sooner = event("sooner", &format!("{time}\r\n{alarm}"));
    fake.put("work", "sooner.ics", sooner);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let all = |view: &ShownView| view.known == Known::Current && view.rows.len() == reviews + 1;
    bench.view(all).await;
    bench.settle().await;
    bench.at(75);
    assert_eq!(bench.rings().await.title, "sooner");
    for _ in 0..2 {
        assert!(bench.rings().await.title.starts_with("review"));
    }
    (fake, bench)
}

/// Dozens can come at once. The desktop hears of a few and how many more there are, and all of them are in the window.
#[tokio::test]
async fn of_many_at_once_the_desktop_hears_of_a_few() {
    let (_fake, mut bench) = many(5).await;
    assert!(matches!(bench.note().await, Note::More(3)));
    bench.settle().await;
    assert!(bench.notes.try_recv().is_err());
    let mut titles = std::collections::BTreeSet::new();
    let mut known = Vec::new();
    for _ in 0..6 {
        let next = |event: &CalendarEvent| match event {
            CalendarEvent::Reminder(Some(one)) if !known.contains(&one.key) => {
                Some((one.key.clone(), one.title.clone()))
            }
            _ => None,
        };
        let (key, title) = bench.ahead(next).await;
        titles.insert(title);
        bench.send(CalendarCommand::Remind {
            key: key.clone(),
            act: RemindAct::Done,
        });
        known.push(key);
    }
    bench.no_reminder().await;
    assert_eq!(titles.len(), 6);
    // Each notification goes with its reminder, and that of the others with the last of them; until then its number goes down.
    let (mut over, mut left) = (0, 3);
    loop {
        match bench.note().await {
            Note::Over(_) => over += 1,
            Note::Fewer(now) => {
                assert!((1..left).contains(&now), "{now} after {left}");
                left = now;
            }
            Note::More(0) => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(over <= 3 && left == 1);
    bench.stop().await;
}

/// Whoever opens the notification of the others has them in a list, and is done with all of them at once.
#[tokio::test]
async fn those_the_desktop_only_heard_the_number_of_are_opened_together() {
    let (_fake, mut bench) = many(5).await;
    assert!(matches!(bench.note().await, Note::More(3)));
    let on_card = bench.reminder().await;
    assert_eq!(on_card.title, "sooner");
    bench.send(CalendarCommand::OpenMore);
    let more = bench.more().await;
    assert_eq!(more.len(), 3);
    assert!(more.iter().all(|one| one.title.starts_with("review")));
    assert!(matches!(bench.note().await, Note::More(0)));
    // Asked for once more, it is the same list.
    bench.send(CalendarCommand::OpenMore);
    bench.settle().await;
    let has_list = |event: &CalendarEvent| matches!(event, CalendarEvent::MoreReminders(_));
    assert!(!bench.ahead.iter().any(has_list));
    // One of them alone, and then the others.
    bench.send(CalendarCommand::Remind {
        key: more[0].key.clone(),
        act: RemindAct::Done,
    });
    assert_eq!(bench.more().await, more[1..]);
    bench.send(CalendarCommand::GotIt);
    bench.stored_marks(1).await;
    bench.send(CalendarCommand::GotMore);
    assert_eq!(bench.more().await, []);
    bench.stored_marks(3).await;
    // Those the desktop was told of still ring.
    bench.settle().await;
    assert!(bench.notes.try_recv().is_err());
    bench.starts_again().await;
    assert_eq!(bench.missed().await.len(), 3);
    bench.stop().await;
}

/// One is left, and within the minute another one comes.
#[tokio::test]
async fn the_number_of_those_left_goes_up() {
    let (fake, mut bench) = many(3).await;
    assert!(matches!(bench.note().await, Note::More(1)));
    fake.put("work", "late.ics", reminded("late", ""));
    bench.send(CalendarCommand::Refresh);
    assert!(matches!(bench.note().await, Note::More(2)));
    // A minute later the next one is told of by itself again.
    bench.at(77);
    bench.settle().await;
    fake.put("work", "later.ics", reminded("later", ""));
    bench.send(CalendarCommand::Refresh);
    assert_eq!(bench.rings().await.title, "later");
    // Whoever wants no reminders has no notification of them either.
    bench.settings.send_modify(|all| all.reminders = false);
    let mut notes = Vec::new();
    while !matches!(notes.last(), Some(Note::More(_))) {
        notes.push(bench.note().await);
    }
    assert!(matches!(notes.last(), Some(Note::More(0))));
    bench.stop().await;
}

/// Nine weeks before is no limit.
#[tokio::test]
async fn a_reminder_long_before_its_event_comes_in_time() {
    let time = "DTSTART:20270223T083000Z\r\nDTEND:20270223T090000Z";
    let alarm =
        "BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-P63DT15M\r\nEND:VALARM";
    let fake = dav().await;
    let far = event("visa", &format!("{time}\r\n{alarm}"));
    fake.put("work", "visa.ics", far);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.card("stand-up").await;
    bench.settle().await;
    bench.at(75);
    assert_eq!(bench.reminder().await.title, "visa");
    assert_eq!(bench.rings().await.days_ahead, 63);
    bench.stop().await;
}

#[tokio::test]
async fn a_hidden_calendar_reminds_and_the_switch_ends_all_of_them() {
    let fake = with("review", "").await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.card("review").await;
    let calendar = bench.store.calendars().await.unwrap()[0].id;
    let look = my_mail_store::CalendarLook {
        is_hidden: true,
        own_shape: Some(0),
        own_colour: None,
    };
    bench.store.set_calendar_look(calendar, look).await.unwrap();
    bench.mailboxes.send_modify(|_| {});
    let nothing = |event: &CalendarEvent| match event {
        CalendarEvent::Card(card) => matches!(
            card.content,
            CardContent::NothingToday { .. } | CardContent::Hidden
        )
        .then_some(()),
        _ => None,
    };
    bench.ahead(nothing).await;
    bench.at(75);
    assert_eq!(bench.reminder().await.title, "review");
    bench.settings.send_modify(|all| all.reminders = false);
    bench.no_reminder().await;
    bench.stop().await;
}

#[tokio::test]
async fn whoever_joins_is_done_with_the_reminder() {
    let link = format!("LOCATION:{LINK}\r\nX-MICROSOFT-SKYPETEAMSMEETINGURL:{LINK}\r\n");
    let fake = with("call", &link).await;
    fake.put("work", "walk.ics", at_half_past_eleven("walk", "20261222"));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["call", "walk"]).await;
    let walk = view.rows[1].key.clone();
    bench.at(75);
    let reminder = bench.reminder().await;
    assert!(reminder.joins && reminder.is_online);
    assert!(bench.rings().await.can_join);
    let join = |key: &Key| CalendarCommand::Join {
        key: key.clone(),
        window: ParentWindow::none(),
    };
    bench.send(join(&reminder.key));
    bench.no_reminder().await;
    assert_eq!(*bench.desktop.opened.lock().unwrap(), [LINK]);
    // The browser that doesn't open, and the meeting without a link.
    *bench.desktop.refuses.lock().unwrap() = true;
    bench.send(join(&reminder.key));
    assert_eq!(
        bench.link_failed().await,
        (reminder.key.clone(), Some(LINK.to_owned()))
    );
    bench.send(join(&walk));
    assert_eq!(bench.link_failed().await, (walk, None));
    let old = Key::Draft(1);
    bench.send(join(&old));
    assert_eq!(bench.link_failed().await, (old, None));
    bench.stop().await;
}

impl Bench {
    async fn link_failed(&mut self) -> (Key, Option<String>) {
        loop {
            if let CalendarEvent::LinkFailed { key, link } = self.event().await {
                return (key, link.map(|link| link.0));
            }
        }
    }
}

/// What the agenda had kept is on the card until the calendars are here, and can be joined.
#[tokio::test]
async fn the_agenda_of_before_feeds_the_card() {
    let mut bench = Bench::new(vec![Where::Locked]).await;
    let account = bench.account(0);
    let entry = my_mail_store::CalendarEntry {
        server_id: "old".parse().unwrap(),
        series: None,
        uid: None,
        title: "Old".to_owned(),
        time: my_mail_store::CalendarTime::Timed {
            start: local("2026-12-22T08:10"),
            end: local("2026-12-22T08:30"),
        },
        location: String::new(),
        join_link: Some(LINK.to_owned()),
        web_link: None,
        preview: String::new(),
        organiser: None,
        people: Vec::new(),
        answer: my_mail_store::CalendarAnswer::Accepted,
        facts: my_mail_store::CalendarFacts {
            busy: true,
            ..Default::default()
        },
    };
    let kept = KeptAgenda {
        account,
        from: local("2026-12-21T00:00"),
        until: local("2027-01-06T00:00"),
        read_at: local("2026-12-22T07:59"),
        entries: vec![entry],
    };
    bench.store.keep_agenda(kept).await.unwrap();
    bench.mailboxes.send_modify(|_| {});
    let CardContent::Meeting(old) = bench.card("Old").await.content else {
        panic!("a meeting");
    };
    assert!(old.joins && old.is_online);
    assert!(matches!(old.id, Key::Old(_)));
    bench.send(CalendarCommand::Join {
        key: old.id,
        window: ParentWindow::none(),
    });
    bench.settle().await;
    assert_eq!(*bench.desktop.opened.lock().unwrap(), [LINK]);
    bench.stop().await;
}

/// At Microsoft every device is told, and tells.
#[tokio::test]
async fn at_microsoft_a_reminder_ends_on_every_device() {
    let fake = FakeGraph::start().await;
    let at = |hour: &str| json!({"dateTime": format!("2026-12-22T{hour}:00"), "timeZone": "Europe/Berlin"});
    let review = json!({
        "subject": "review", "start": at("09:30"), "end": at("10:00"),
        "isReminderOn": true, "reminderMinutesBeforeStart": 15,
    });
    let id = fake.mailbox().calendar().put("c-main", &review);
    let moment = |time: &str| json!({"dateTime": format!("2026-12-22T{time}:00.0000000"), "timeZone": "UTC"});
    let says = |due: Option<&str>| {
        let all = due.iter().map(|due| {
            json!({
                "eventId": id, "eventSubject": "review", "eventStartTime": moment("08:30"),
                "eventEndTime": moment("09:00"), "reminderFireTime": moment(due),
            })
        });
        let all: Vec<_> = all.collect();
        ResponseTemplate::new(200).set_body_json(json!({"value": all}))
    };
    fake.mailbox().fail("reminderView", 1, says(Some("08:15")));
    // The phone puts it off until 09:20, and then ends it.
    fake.mailbox().fail("reminderView", 1, says(Some("08:20")));
    let mut bench = Bench::with(vec![Where::Microsoft], |_| {}, fake.config()).await;
    bench.card("review").await;
    bench.at(75);
    bench.reminder().await;
    bench.asks_for_reminders(&fake, 1).await;
    bench.asks_for_reminders(&fake, 2).await;
    bench.no_reminder().await;
    let until = Some(local("2026-12-22T09:20"));
    assert_eq!(bench.stored_marks(1).await[0].snoozed_until, until);
    bench.at(80);
    let reminder = bench.reminder().await;
    // Here it is put off once more. The server has no time now, and is told with the next round.
    let unwell =
        ResponseTemplate::new(400).set_body_json(json!({"error": {"code": "x", "message": "x"}}));
    fake.mailbox().fail("snoozeReminder", 1, unwell);
    fake.mailbox()
        .fail("snoozeReminder", 1, ResponseTemplate::new(200));
    fake.mailbox().fail("reminderView", 100, says(None));
    bench.send(CalendarCommand::Remind {
        key: reminder.key.clone(),
        act: RemindAct::Snooze(SnoozeBy::FiveMinutes),
    });
    bench.no_reminder().await;
    asked(&fake, "snoozeReminder", 1).await;
    bench.round().await;
    asked(&fake, "snoozeReminder", 2).await;
    bench.stop().await;
}

/// The stand-up of every day is ended for today, here or on the phone, and tomorrow's still reminds.
#[tokio::test]
async fn of_a_series_at_microsoft_one_reminder_ends_by_itself() {
    let fake = FakeGraph::start().await;
    let at = |hour: &str| json!({"dateTime": format!("2026-12-21T{hour}:00"), "timeZone": "Europe/Berlin"});
    let daily = json!({
        "subject": "daily", "start": at("09:30"), "end": at("10:00"),
        "isReminderOn": true, "reminderMinutesBeforeStart": 15,
        "recurrence": {
            "pattern": {"type": "daily", "interval": 1},
            "range": {"type": "numbered", "startDate": "2026-12-21", "numberOfOccurrences": 5,
                      "recurrenceTimeZone": "Europe/Berlin"},
        },
    });
    let series = fake.mailbox().calendar().put("c-main", &daily);
    let mut bench = Bench::with(vec![Where::Microsoft], |_| {}, fake.config()).await;
    bench.card("daily").await;
    bench.at(75);
    let today = bench.reminder().await;
    // Here: the server is told of this one.
    bench.send(CalendarCommand::Remind {
        key: today.key.clone(),
        act: RemindAct::Done,
    });
    bench.no_reminder().await;
    let ended = format!("{series}_2026-12-22/dismissReminder");
    asked(&fake, &ended, 1).await;
    // Tomorrow, on the phone: the server has no reminder of it any more.
    let none = ResponseTemplate::new(200).set_body_json(json!({"value": []}));
    fake.mailbox().fail("reminderView", 100, none);
    bench.at(24 * 60 + 75);
    let tomorrow = bench.reminder().await;
    assert_ne!(tomorrow.key, today.key);
    bench.round().await;
    bench.no_reminder().await;
    assert_eq!(fake.mailbox().asked("dismissReminder"), 1, "it knew that");
    bench.stop().await;
}

/// Waits until the server was asked for `part` so many times.
async fn asked(fake: &FakeGraph, part: &str, times: usize) {
    let asked = async {
        while fake.mailbox().asked(part) < times {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let asked = tokio::time::timeout(PATIENCE, asked).await;
    asked.unwrap_or_else(|_| panic!("{part}: {}", fake.mailbox().asked(part)));
}

impl Bench {
    /// Every calendar is read once more. Another second goes by, or it would not be another round.
    async fn round(&mut self) {
        self.clock.pass(1_000, false);
        self.send(CalendarCommand::Refresh);
        self.settle().await;
    }

    async fn asks_for_reminders(&mut self, fake: &FakeGraph, times: usize) {
        self.round().await;
        asked(fake, "reminderView", times).await;
    }
}
