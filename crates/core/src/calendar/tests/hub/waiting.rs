use my_mail_model::{
    AttendeeKind, EmailAddress, EventCall, EventDraft, EventId, EventSeen, EventTime, EventWish,
    EventWork, Invitee, MoveCall, NewItemKey, OccurrenceTime, Telling, TellingChoice, Timestamp,
};
use my_mail_store::{ItemCall, ItemsAdded, LateTold, NewItemChange};

use super::acting::{Answer, between, key, later, moved};
use super::*;
use crate::calendar::{
    Act, Agreed, EventDates, EventsFound, Invitations, Moving, Question, Saving,
};

const NOBODY: ToldGuests = ToldGuests {
    invited: false,
    called_off: false,
};

impl Bench {
    /// The next of these events. It has to come in time, however many others do.
    pub(super) async fn hears<T>(&mut self, wanted: impl Fn(CalendarEvent) -> Option<T>) -> T {
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let Some(found) = wanted(self.event().await) {
                    return found;
                }
            }
        });
        found.await.expect("the event in time")
    }

    async fn changes(&mut self, wanted: impl Fn(&[WaitingChange]) -> bool) -> Vec<WaitingChange> {
        self.hears(|event| match event {
            CalendarEvent::Changes(all) if wanted(&all) => Some(all),
            _ => None,
        })
        .await
    }

    pub(super) async fn stopped_change(&mut self) -> WaitingChange {
        self.stopped().await
    }

    async fn stopped(&mut self) -> WaitingChange {
        for event in std::mem::take(&mut self.before) {
            if let CalendarEvent::Stopped(change) = event {
                return *change;
            }
        }
        // A server that refuses is asked a few times, with some time between them.
        for _ in 0..200 {
            while let Ok(event) =
                tokio::time::timeout(Duration::from_millis(200), self.events.recv()).await
            {
                if let Event::Calendar(CalendarEvent::Stopped(change)) = event.unwrap() {
                    return *change;
                }
            }
            self.clock.pass(20_000, false);
            self.send(CalendarCommand::Refresh);
        }
        panic!("{:?}", self.store.waiting_items().await)
    }

    async fn call(&self, work: EventWork, telling: Telling) -> NewItemChange {
        let calendar = self.store.calendars().await.unwrap().remove(0);
        NewItemChange {
            account: calendar.account,
            call: ItemCall::Event(EventCall {
                calendar: calendar.record.calendar.id,
                work,
                telling,
                at: Timestamp::now(),
            }),
            kept: None,
        }
    }

    async fn add(&self, change: NewItemChange) {
        let added = self.store.add_item_changes(vec![change], None).await;
        assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
        self.send(CalendarCommand::Refresh);
    }

    /// Gives the event of the view another title.
    async fn rename(&self, view: &ShownView, title: &str) {
        self.rename_event(first(view), title).await;
    }

    pub(super) async fn rename_event(&self, event: EventId, title: &str) {
        let open = self.store.open_event(event, None).await;
        let open = open.unwrap().unwrap();
        let seen = EventSeen {
            id: open.event.id.clone(),
            occurrence: None,
        };
        let wish = Box::new(EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        });
        let change = self.call(
            EventWork::Change {
                seen,
                wish,
                loses: Box::default(),
            },
            Telling::Nobody,
        );
        let change = NewItemChange {
            kept: open.kept,
            ..change.await
        };
        self.add(change).await;
    }

    /// Makes a meeting with somebody.
    async fn invite(&self, title: &str) {
        let person = Invitee {
            address: "mara@example.org".parse::<EmailAddress>().unwrap(),
            name: String::new(),
            kind: AttendeeKind::Required,
        };
        let draft = EventDraft {
            time: EventTime::AllDay {
                first: tuesday(),
                until: tuesday().plus(1),
            },
            says: EventWish {
                title: Some(title.to_owned()),
                people: Some(vec![person]),
                ..EventWish::default()
            },
        };
        let key = NewItemKey::random(Timestamp::now());
        let work = EventWork::Create {
            key,
            draft: Box::new(draft),
        };
        self.add(self.call(work, Telling::People).await).await;
    }
}

fn first(view: &ShownView) -> EventId {
    match &view.rows[0].key {
        Key::Stored { event, .. } => *event,
        other => panic!("{other:?}"),
    }
}

/// The server has it under this title.
async fn has_title(fake: &FakeDav, title: &str) {
    let line = format!("SUMMARY:{title}\r\n");
    let waiting = async {
        while !fake.text("work", "stand-up.ics").unwrap().contains(&line) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = tokio::time::timeout(PATIENCE, waiting).await;
    waited.unwrap_or_else(|_| panic!("{:?}", fake.text("work", "stand-up.ics")));
}

fn with_title(title: &str) -> String {
    at_half_past_nine("stand-up", "20261222")
        .replace("SUMMARY:stand-up", &format!("SUMMARY:{title}"))
}

async fn opened(fake: &FakeDav) -> (Bench, ShownView) {
    let mut bench = Bench::new(vec![at_dav(fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    (bench, view)
}

#[tokio::test]
async fn a_change_is_told_until_the_server_has_it() {
    let fake = dav().await;
    let (mut bench, view) = opened(&fake).await;
    bench.network.send_replace(Connectivity::Offline);
    bench
        .view(|view| matches!(view.known, Known::AsOf { .. }))
        .await;
    // Whoever asks for a refresh has the engine try again, though it is offline. So the server is really away.
    fake.cut_after(0, Fault::LostRequest);
    bench.rename(&view, "coffee").await;
    let waiting = bench.changes(|all| !all.is_empty()).await;
    let [change] = &waiting[..] else {
        panic!("{waiting:?}")
    };
    assert_eq!(
        (change.deed, change.title.as_str()),
        (Deed::Change, "coffee")
    );
    assert!(matches!(
        change.stands,
        Stands::OnItsWay {
            undo_until: None,
            ..
        }
    ));
    assert_eq!((change.guests, change.needed_by.len()), (0, 0));
    assert_eq!(change.key, Some(view.rows[0].key.clone()));

    // With the calendar closed it is told too.
    bench.send(CalendarCommand::Hide);
    fake.recover();
    bench.network.send_replace(Connectivity::Online);
    // The engine goes by this clock too, and lets a server that did not answer rest for a moment: from when the last request failed, which
    // may be only now.
    let mut is_there = false;
    for _ in 0..200 {
        bench.clock.pass(20_000, false);
        let before = bench.settle().await;
        is_there = before
            .iter()
            .any(|event| matches!(event, CalendarEvent::Changes(all) if all.is_empty()));
        if is_there {
            break;
        }
    }
    assert!(is_there, "{:?}", bench.store.waiting_items().await);
    has_title(&fake, "coffee").await;
    bench.stop().await;
}

/// my-mail starts again, and a change that stopped before is told before there is a window: whoever comes later asks for it, and it can
/// be decided about.
#[tokio::test]
async fn a_change_that_stopped_is_told_again_to_whoever_comes_later() {
    let fake = dav().await;
    let (mut bench, view) = opened(&fake).await;
    // Nothing waits, and nothing is said.
    bench.send(CalendarCommand::TellAfter);
    let quiet = bench.settle().await;
    let is_changes = |event: &CalendarEvent| matches!(event, CalendarEvent::Changes(_));
    assert!(!quiet.iter().any(is_changes), "{quiet:?}");
    fake.fail("PUT", "stand-up", Fault::status(403), 1000);
    bench.rename(&view, "coffee").await;
    let change = bench.stopped().await;

    bench.starts_again().await;
    let before = bench.settle().await;
    let told = before.iter().filter(|event| is_changes(event)).count();
    assert_eq!(told, 1, "{before:?}");
    for _ in 0..2 {
        bench.send(CalendarCommand::TellAfter);
        let all = bench.changes(|_| true).await;
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].id, all[0].stands), (change.id, change.stands));
    }
    let knows = NOBODY;
    bench.send(CalendarCommand::LetGo {
        id: change.id,
        knows,
        with: Vec::new(),
    });
    bench.changes(<[_]>::is_empty).await;
    bench.stop().await;
}

#[tokio::test]
async fn how_the_accounts_stand_is_told_with_the_view() {
    let fake = dav().await;
    let (mut bench, view) = opened(&fake).await;
    let status = |wanted: fn(&AccountStatus) -> bool| {
        move |event| match event {
            CalendarEvent::Status(status) if status.accounts.iter().any(wanted) => Some(status),
            _ => None,
        }
    };
    // Whoever comes back to the calendar hears it again.
    bench.show(View::Day, Goal::Today);
    bench.settle().await;
    bench.send(CalendarCommand::Hide);
    bench.show(View::Day, Goal::Today);
    let current = bench.hears(status(|one| one.synced_at.is_some())).await;
    assert_eq!(current.accounts.len(), 1);
    assert_eq!(current.accounts[0].account, bench.account(0));
    assert_eq!(current.in_part, []);

    bench.network.send_replace(Connectivity::Offline);
    bench
        .view(|view| matches!(view.known, Known::AsOf { .. }))
        .await;
    // As the user does it. To be asked to refresh is reason enough to try again, and the server is there.
    let act = later(key(&view, "stand-up"));
    bench.does(&act, Agreed::default()).await;
    let offline = bench
        .hears(status(|one| {
            one.waiting == 1 && one.trouble == Some(Trouble::Offline)
        }))
        .await;
    assert_eq!(offline.accounts.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_series_with_too_many_meetings_is_named() {
    let fake = dav().await;
    let lines = "DTSTART:20261201T083000Z\r\nDTEND:20261201T083500Z\r\nRRULE:FREQ=MINUTELY";
    fake.put("work", "beat.ics", event("beat", lines));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let in_part = bench.hears(|event| match event {
        CalendarEvent::Status(status) if !status.in_part.is_empty() => Some(status.in_part),
        _ => None,
    });
    let in_part = in_part.await;
    assert_eq!(in_part.len(), 1);
    assert_eq!(in_part[0].title.as_str(), "beat");
    // Whoever looks at it hears how far it goes: the days go on, and it doesn't.
    let MissingMeetings::After(OccurrenceTime::Timed(last, _)) = in_part[0].missing else {
        panic!("{in_part:?}");
    };
    assert!(last > local("2026-12-01T08:30"));
    let key = Key::Stored {
        event: in_part[0].event,
        occurrence: None,
    };
    bench.looks_at(1, Some(key));
    let details = bench.details(1, |_| true).await;
    assert_eq!(details.missing, Some(in_part[0].missing));
    bench.stop().await;
}

#[tokio::test]
async fn what_failed_is_tried_again_or_let_go() {
    let fake = dav().await;
    let (mut bench, view) = opened(&fake).await;
    for goes_on in [true, false] {
        fake.fail("PUT", "stand-up", Fault::status(403), 1000);
        bench.rename(&view, "coffee").await;
        let change = bench.stopped().await;
        assert_eq!(change.stands, Stands::Failed(WhyNot::NotAllowed));
        assert_eq!(change.told, NOBODY);
        // Only a question can be answered.
        bench.send(CalendarCommand::Decide {
            id: change.id,
            decision: Decision::GoOn,
            knows: NOBODY,
        });
        let too_late = bench.hears(|event| match event {
            CalendarEvent::TooLate { id } => Some(id),
            _ => None,
        });
        assert_eq!(too_late.await, change.id);
        fake.recover();
        if goes_on {
            bench.send(CalendarCommand::TryAgain { id: change.id });
            bench.changes(<[_]>::is_empty).await;
            has_title(&fake, "coffee").await;
            fake.put("work", "stand-up.ics", with_title("stand-up"));
            bench.send(CalendarCommand::Refresh);
        } else {
            let knows = NOBODY;
            bench.send(CalendarCommand::LetGo {
                id: change.id,
                knows,
                with: Vec::new(),
            });
            bench.changes(<[_]>::is_empty).await;
        }
        bench.has(&["stand-up"]).await;
    }
    has_title(&fake, "stand-up").await;
    bench.stop().await;
}

#[tokio::test]
async fn what_somebody_wrote_meanwhile_is_only_replaced_when_the_user_saw_it() {
    let fake = dav().await;
    let (mut bench, view) = opened(&fake).await;
    fake.put("work", "stand-up.ics", with_title("lunch"));
    bench.rename(&view, "coffee").await;
    let change = bench.stopped().await;
    assert_eq!(change.stands, Stands::Asks(Asks::ChangedElsewhere));
    let go_on = |id| CalendarCommand::Decide {
        id,
        decision: Decision::GoOn,
        knows: NOBODY,
    };
    // While they decide it becomes another one again.
    fake.put("work", "stand-up.ics", with_title("dinner"));
    bench.send(go_on(change.id));
    let again = bench.stopped().await;
    assert_eq!(
        (again.id, again.stands),
        (change.id, Stands::Asks(Asks::ChangedElsewhere))
    );
    has_title(&fake, "dinner").await;
    bench.send(go_on(change.id));
    bench.changes(<[_]>::is_empty).await;
    has_title(&fake, "coffee").await;
    bench.stop().await;
}

#[tokio::test]
async fn who_tells_the_others_is_asked_and_can_be_kept() {
    let fake = dav().await;
    fake.fail("OPTIONS", "", Fault::status(403), 1000);
    let (mut bench, _) = opened(&fake).await;
    bench.invite("review").await;
    let change = bench.stopped().await;
    assert!(matches!(change.stands, Stands::Asks(Asks::WhoTells { .. })));
    assert_eq!((change.deed, change.guests), (Deed::Make, 1));
    let decide = |decision| CalendarCommand::Decide {
        id: change.id,
        decision,
        knows: NOBODY,
    };
    // That is no answer to this.
    bench.send(decide(Decision::GoOn));
    bench
        .hears(|event| matches!(event, CalendarEvent::TooLate { .. }).then_some(()))
        .await;
    bench.send(decide(Decision::Tell {
        choice: TellingChoice::Nobody,
        always: true,
    }));
    for _ in 0..200 {
        if bench.store.waiting_items().await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.clock.pass(20_000, false);
        bench.send(CalendarCommand::Refresh);
    }
    assert_eq!(bench.store.waiting_items().await.unwrap(), []);
    let kept = bench.store.telling_choices().await.unwrap();
    assert_eq!(kept, [(bench.account(0), TellingChoice::Nobody)]);
    assert_eq!(fake.names("work").len(), 2);
    bench.stop().await;
}

#[tokio::test]
async fn nobody_lets_go_unasked_of_what_guests_may_have_heard_of() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.put(
        "work",
        "stand-up.ics",
        at_half_past_nine("stand-up", "20261222"),
    );
    let (mut bench, _) = opened(&fake).await;
    // Nobody knows whether the first was done, and then it is refused.
    fake.fail("PUT", "work", Fault::LostRequest, 1);
    fake.fail("PUT", "work", Fault::status(403), 1000);
    bench.invite("review").await;
    let change = bench.stopped().await;
    let invited = ToldGuests {
        invited: true,
        called_off: false,
    };
    assert_eq!((change.told, change.guests), (invited, 1));
    let let_go = |knows| CalendarCommand::LetGo {
        id: change.id,
        knows,
        with: Vec::new(),
    };
    bench.send(let_go(NOBODY));
    let asked = bench.hears(|event| match event {
        CalendarEvent::MayHaveHeard(change) => Some(*change),
        _ => None,
    });
    assert_eq!(asked.await, change);
    assert_eq!(bench.store.waiting_items().await.unwrap().len(), 1);
    bench.send(let_go(invited));
    bench.changes(<[_]>::is_empty).await;
    bench.stop().await;
}

/// The event could not be made, and was changed once more before the user's word got there: that change needs it, and is named first.
#[tokio::test]
async fn what_came_since_the_user_was_told_does_not_go_unasked() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.put(
        "work",
        "stand-up.ics",
        at_half_past_nine("stand-up", "20261222"),
    );
    let (mut bench, _) = opened(&fake).await;
    fake.fail("PUT", "work", Fault::status(403), 1000);
    bench.invite("review").await;
    let change = bench.stopped().await;
    assert_eq!((change.deed, change.needed_by.len()), (Deed::Make, 0));
    let Some(Key::Stored { event, .. }) = change.key else {
        panic!("{change:?}")
    };
    bench.rename_event(event, "review of it").await;
    let let_go = |knows, with| CalendarCommand::LetGo {
        id: change.id,
        knows,
        with,
    };
    bench.send(let_go(change.told, Vec::new()));
    let more = bench.hears(|event| match event {
        CalendarEvent::MoreGoes(change) => Some(*change),
        _ => None,
    });
    let now = more.await;
    let waiting = bench.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 2, "nothing was done");
    assert_eq!(now.id, change.id);
    assert_eq!(now.needed_by, [waiting[1].id]);
    // As it is now the user knows it.
    bench.send(let_go(now.told, now.needed_by));
    bench.changes(<[_]>::is_empty).await;
    bench.stop().await;
}

#[tokio::test]
async fn what_cannot_be_written_is_said() {
    let fake = dav().await;
    let (mut bench, view) = opened(&fake).await;
    fake.fail("PUT", "stand-up", Fault::status(403), 1000);
    bench.rename(&view, "coffee").await;
    let change = bench.stopped().await;
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database.busy_timeout(PATIENCE).unwrap();
    let refuse =
        "CREATE TRIGGER full BEFORE UPDATE ON item_changes BEGIN SELECT RAISE(ABORT, 'full'); END";
    database.execute_batch(refuse).unwrap();
    bench.send(CalendarCommand::TryAgain { id: change.id });
    let refused = bench.hears(|event| match event {
        CalendarEvent::NotWritten { id } => Some(id),
        _ => None,
    });
    assert_eq!(refused.await, change.id);
    database.execute_batch("DROP TRIGGER full").unwrap();
    fake.recover();
    bench.send(CalendarCommand::TryAgain { id: change.id });
    bench.changes(<[_]>::is_empty).await;
    bench.stop().await;
}

/// Who tells the guests of the old meeting was answered, and only at the server it turns out that the other one leaves it open too. "Nobody"
/// takes back the first answer: a meeting that is called off without a new invitation is not what the user meant.
#[tokio::test]
async fn nobody_said_later_of_a_move_silences_both_accounts() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    for fake in [&first, &second] {
        fake.fail("OPTIONS", "", Fault::status(403), usize::MAX);
    }
    let (mut bench, key, to) = between(&first, &second).await;
    let (_, call) = moved(&mut bench, key, to).await;
    let open = MoveCall {
        telling: Telling::People,
        called_off: Some(Telling::Chosen(TellingChoice::ByMail)),
        ..call
    };
    let changed = bench.database().execute(
        "UPDATE item_changes SET call = ?1",
        [open.to_stored().unwrap()],
    );
    assert_eq!(changed.unwrap(), 1);
    let change = bench.stopped().await;
    assert!(matches!(change.stands, Stands::Asks(Asks::WhoTells { .. })));
    bench.send(CalendarCommand::Decide {
        id: change.id,
        decision: Decision::Tell {
            choice: TellingChoice::Nobody,
            always: false,
        },
        knows: change.told,
    });
    for _ in 0..200 {
        if bench.store.waiting_items().await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.clock.pass(20_000, false);
        bench.send(CalendarCommand::Refresh);
    }
    assert_eq!(bench.store.waiting_items().await.unwrap(), []);
    assert_eq!(bench.sent().await, []);
    assert_eq!(first.names("work"), [] as [String; 0]);
    assert_eq!(second.names("work").len(), 1);
    bench.stop().await;
}

impl Bench {
    async fn telling(
        &mut self,
        wanted: impl Fn(Option<Invitations>, Option<TellingChoice>) -> bool,
    ) -> AccountId {
        self.hears(|event| match event {
            CalendarEvent::Telling {
                account,
                server,
                choice,
            } if wanted(server, choice) => Some(account),
            _ => None,
        })
        .await
    }
}

/// An account's page shows who sends its invitations, and changes what the user said of it once and for all.
#[tokio::test]
async fn who_sends_the_invitations_is_told_as_long_as_the_page_is_open() {
    let fake = dav().await;
    fake.fail("OPTIONS", "", Fault::status(403), usize::MAX);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let account = bench.account(0);
    bench.send(CalendarCommand::Telling {
        account: Some(account),
    });
    let undecided = Some(Invitations::Undecided);
    let of = bench.telling(|server, choice| server == undecided && choice.is_none());
    assert_eq!(of.await, account);
    for wanted in [
        Some(TellingChoice::ByMail),
        Some(TellingChoice::Nobody),
        None,
    ] {
        bench.send(CalendarCommand::SetTelling {
            account,
            choice: wanted,
        });
        bench
            .telling(|server, choice| server == undecided && choice == wanted)
            .await;
        let kept = bench.store.telling_choices().await.unwrap();
        let expected: Vec<_> = wanted.map(|choice| (account, choice)).into_iter().collect();
        assert_eq!(kept, expected);
    }
    // Closed, nothing more is said of it.
    bench.send(CalendarCommand::Telling { account: None });
    bench.send(CalendarCommand::SetTelling {
        account,
        choice: Some(TellingChoice::ByMail),
    });
    let quiet = bench.settle().await;
    let is_telling = |event: &CalendarEvent| matches!(event, CalendarEvent::Telling { .. });
    assert!(!quiet.iter().any(is_telling), "{quiet:?}");
    // An account that is not there any more has nothing.
    let gone = AccountId::random();
    bench.send(CalendarCommand::SetTelling {
        account: gone,
        choice: Some(TellingChoice::ByMail),
    });
    bench.send(CalendarCommand::Telling {
        account: Some(gone),
    });
    let of = bench.telling(|server, choice| server.is_none() && choice.is_none());
    assert_eq!(of.await, gone);
    bench.stop().await;
}

/// The server says by now that it sends them itself: what was chosen is remembered, and its page can say so.
#[tokio::test]
async fn a_choice_is_told_though_the_server_sends_them_itself_by_now() {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let account = bench.account(0);
    let kept = Some(TellingChoice::Nobody);
    bench.store.set_telling_choice(account, kept).await.unwrap();
    bench.send(CalendarCommand::Telling {
        account: Some(account),
    });
    let by_server = Some(Invitations::ByServer);
    bench
        .telling(|server, choice| server == by_server && choice == kept)
        .await;
    bench.stop().await;
}

/// What a search found stands so.
fn is_found(found: &EventsFound, saving: Saving) -> bool {
    let mut all = found.coming.iter().chain(&found.earlier);
    all.any(|one| one.row.saving == saving)
}

/// The one move that waits, as it is told.
fn only_move(all: &[WaitingChange]) -> Option<&Moving> {
    match all {
        [change] => change.moved.as_ref(),
        _ => None,
    }
}

/// The other server doesn't answer: the event is in one calendar at least, and nobody can say whether it is in both.
#[tokio::test]
async fn a_move_that_takes_a_day_is_said_until_the_user_knows() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    let (mut bench, key, to) = between(&first, &second).await;
    second.fail("PUT", "", Fault::status(503), usize::MAX);
    moved(&mut bench, key, to).await;
    bench.waits_out();
    let begun = |all: &[WaitingChange]| only_move(all).is_some_and(|moved| moved.has_begun);
    let all = bench.changes(begun).await;
    let id = all[0].id;
    let going = only_move(&all).unwrap();
    assert!(matches!(all[0].stands, Stands::OnItsWay { .. }));
    assert!(!going.is_late && !going.is_series && !going.begins_anew);
    let accounts = [&going.from, &going.to].map(|place| place.as_ref().unwrap().account);
    assert_eq!(accounts, [bench.account(0), bench.account(1)]);
    assert_eq!(going.to.as_ref().unwrap().calendar, to);
    bench.show(View::Day, Goal::Today);
    bench
        .view(|view| view.rows.iter().any(|row| row.saving == Saving::Moving))
        .await;
    bench.finds("review", EventDates::Any);
    bench.found(|found| is_found(found, Saving::Moving)).await;

    bench.clock.pass(24 * 60 * 60 * 1000, false);
    bench.send(CalendarCommand::Refresh);
    let is_late = |all: &[WaitingChange]| only_move(all).is_some_and(|moved| moved.is_late);
    let all = bench.changes(is_late).await;
    assert!(matches!(all[0].stands, Stands::OnItsWay { .. }));
    assert!(!only_move(&all).unwrap().is_said);
    // Said in passing, the event says it still. Both are kept in the store, for the next start.
    let is_said = |all: &[WaitingChange]| only_move(all).is_some_and(|moved| moved.is_said);
    bench.send(CalendarCommand::SaidLate { id });
    bench.changes(|all| is_said(all) && is_late(all)).await;
    bench.send(CalendarCommand::SeenLate { id });
    bench.changes(|all| begun(all) && !is_late(all)).await;
    let kept = bench.store.waiting_items().await.unwrap();
    assert_eq!(kept[0].late_told, Some(LateTold::Known));

    // It goes on by itself, and is said no more once it is there.
    second.recover();
    for _ in 0..200 {
        if bench.store.waiting_items().await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.clock.pass(20_000, false);
        bench.send(CalendarCommand::Refresh);
    }
    assert_eq!(bench.store.waiting_items().await.unwrap(), []);
    assert_eq!(first.names("work"), [] as [String; 0]);
    assert_eq!(second.names("work").len(), 1);
    bench.stop().await;
}

/// The other server refuses it. Trying again is a new move, under a new name, and all of it is asked again.
#[tokio::test]
async fn a_move_that_was_refused_begins_anew() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    let (mut bench, key, to) = between(&first, &second).await;
    second.fail("PUT", "", Fault::status(403), usize::MAX);
    let (_, call) = moved(&mut bench, key, to).await;
    let change = bench.stopped().await;
    assert!(matches!(change.stands, Stands::Failed(_)), "{change:?}");
    assert!(change.moved.as_ref().unwrap().begins_anew);
    assert_eq!(first.names("work").len(), 1);
    assert_eq!(second.names("work"), [] as [String; 0]);
    bench.show(View::Day, Goal::Today);
    bench
        .view(|view| view.rows.iter().any(|row| row.saving == Saving::NotMoved))
        .await;
    bench.finds("review", EventDates::Any);
    bench.found(|found| is_found(found, Saving::NotMoved)).await;

    second.recover();
    let act = Act::GoOn { id: change.id };
    let (mut agreed, mut was_shown) = (Agreed::default(), false);
    loop {
        match bench.acts(&act, agreed).await {
            Answer::Asks(Question::SecondMail { told, .. }, _) if agreed.knows == NOBODY => {
                agreed.knows = told;
            }
            Answer::Asks(Question::Move { .. }, _) if !was_shown => {
                (was_shown, agreed.losses) = (true, true);
            }
            Answer::Done { .. } => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(was_shown);
    let waiting = bench.store.waiting_items().await.unwrap();
    match &waiting[..] {
        [one] => match &one.call {
            ItemCall::Move(anew) => assert_ne!(anew.key, call.key),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    bench.goes().await;
    assert_eq!(first.names("work"), [] as [String; 0]);
    assert_eq!(second.names("work").len(), 1);
    bench.stop().await;
}

/// One server writes to people by itself. The user agrees to that, and the other account, which is to be silent for good, stays silent.
#[tokio::test]
async fn a_yes_to_one_server_is_none_to_an_account_that_is_always_silent() {
    for silent in [0, 1] {
        let mut manners = [Manner::default(), Manner::default()];
        manners[1 - silent].schedules = true;
        let [first, second] = manners;
        let (first, second) = (FakeDav::start(first).await, FakeDav::start(second).await);
        let (mut bench, key, to) = between(&first, &second).await;
        let account = bench.account(silent);
        let nobody = TellingChoice::Nobody;
        let kept = bench.store.set_telling_choice(account, Some(nobody));
        kept.await.unwrap();
        let act = Act::Move { key, to };
        bench.acts(&act, Agreed::default()).await;
        let agreed = Agreed {
            losses: true,
            tells: Some((nobody, false)),
            ..Agreed::default()
        };
        bench.does(&act, agreed).await;
        let change = bench.stopped().await;
        assert_eq!(change.stands, Stands::Asks(Asks::WouldTell));
        bench.send(CalendarCommand::Decide {
            id: change.id,
            decision: Decision::GoOn,
            knows: change.told,
        });
        for _ in 0..200 {
            if bench.store.waiting_items().await.unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            bench.clock.pass(20_000, false);
            bench.send(CalendarCommand::Refresh);
        }
        assert_eq!(bench.store.waiting_items().await.unwrap(), []);
        // This server knows the user by another address, so my-mail writes in its place; the silent account writes to nobody.
        let other = bench.account(1 - silent);
        let sent = bench.sent().await;
        assert!(sent.iter().all(|(from, ..)| *from == other), "{sent:?}");
        assert_eq!(first.names("work"), [] as [String; 0]);
        assert_eq!(second.names("work").len(), 1);
        bench.stop().await;
    }
}
