//! Another time for somebody else's meeting: what a drag of it says, what else is then, and the proposal on its way to the organiser.

use my_mail_model::{Reply, Timestamp};
use serde_json::Value;

use super::acting::{Answer, key, later};
use super::shared::{GRANTED, HOME, WORK};
use super::*;
use crate::calendar::{
    Act, Agreed, Asks, Cannot, Decision, Nudge, Pull, Shift, Stands, Step, WallTime, WhyNot,
};
use crate::mail::tests::fake::FakeGraph;
use crate::reading::BusyTime;

/// Priya's meeting at half past nine in Berlin, for half an hour, which the user did not answer yet, with this changed.
fn invitation(change: &Value) -> Value {
    let at = |hour: &str| json!({"dateTime": format!("2026-12-22T{hour}:00"), "timeZone": "Europe/Berlin"});
    let guest = json!({"name": "Mara", "address": "mara@example.org"});
    let mut event = json!({
        "subject": "planning", "start": at("09:30"), "end": at("10:00"), "isOrganizer": false,
        "organizer": {"emailAddress": {"name": "Priya", "address": "priya@example.org"}},
        "responseStatus": {"response": "notResponded", "time": "0001-01-01T00:00:00Z"},
        "attendees": [{"type": "required", "emailAddress": guest}],
    });
    for (name, value) in change.as_object().unwrap() {
        event[name] = value.clone();
    }
    event
}

/// The day with this meeting, at an account of this directory, and the meeting's key.
async fn opened(event: &Value, tenant: &str) -> (FakeGraph, Bench, Key) {
    let fake = FakeGraph::start().await;
    fake.mailbox().calendar().put("c-main", event);
    let mut bench = Bench::at_microsoft(&fake, tenant, GRANTED).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["planning"]).await;
    let key = key(&view, "planning");
    (fake, bench, key)
}

fn times(from: &str, until: &str) -> (Timestamp, Timestamp) {
    let at = |time: &str| local(&format!("2026-12-22T{time}"));
    (at(from), at(until))
}

impl Bench {
    /// What else is then, as it is told for the proposal.
    async fn busy(
        &mut self,
        key: &Key,
        (from, until): (Timestamp, Timestamp),
    ) -> Option<Vec<BusyTime>> {
        self.request += 1;
        let asked = self.request;
        self.send(CalendarCommand::QueryBusy {
            request: asked,
            key: key.clone(),
            from,
            until,
        });
        loop {
            if let CalendarEvent::Busy { request, busy } = self.event().await {
                assert_eq!(request, asked);
                return busy;
            }
        }
    }
}

#[tokio::test]
async fn a_meeting_that_is_dropped_at_another_time_can_be_proposed_there() {
    let (fake, mut bench, planning) = opened(&invitation(&json!({})), WORK).await;
    let moved = bench
        .acts(&later(planning.clone()), Agreed::default())
        .await;
    let now = times("09:30", "10:00");
    let priya = "Priya".to_owned();
    let wanted = times("11:30", "12:00");
    assert_eq!(moved, Answer::Proposes(now, wanted, priya.clone()));
    // Its end alone, for a longer one.
    let at = |minute| WallTime {
        day: tuesday(),
        minute,
    };
    let longer = Act::Shift {
        key: planning,
        by: Shift::Pulled(Pull {
            is_end: true,
            from: at(600),
            to: at(660),
            step: Step::Quarter,
        }),
    };
    let moved = bench.acts(&longer, Agreed::default()).await;
    assert_eq!(moved, Answer::Proposes(now, times("09:30", "11:00"), priya));
    // Nothing was done by that.
    bench.waits_out();
    bench.settle().await;
    {
        let mut mailbox = fake.mailbox();
        let book = mailbox.calendar();
        assert!(book.mails.is_empty() && book.proposed.is_empty());
    }
    bench.stop().await;
}

/// The keys take it there and back again: nothing is proposed, and nobody is told that it can't be.
#[tokio::test]
async fn a_meeting_that_is_back_at_its_own_time_is_not_proposed() {
    for change in [json!({}), json!({"allowNewTimeProposals": false})] {
        let (_fake, mut bench, planning) = opened(&invitation(&change), WORK).await;
        let nudges = |all| Act::Shift {
            key: planning.clone(),
            by: Shift::Nudged(all),
        };
        let back = nudges(vec![
            Nudge::Later,
            Nudge::DayAfter,
            Nudge::DayBefore,
            Nudge::Earlier,
        ]);
        assert_eq!(bench.acts(&back, Agreed::default()).await, Answer::Nothing);
        let away = nudges(vec![Nudge::Later]);
        assert_ne!(bench.acts(&away, Agreed::default()).await, Answer::Nothing);
        bench.stop().await;
    }
}

/// Where it can't be proposed, the user hears whose meeting it is.
#[tokio::test]
async fn where_no_other_time_is_taken_the_meeting_stays() {
    let whole_days = json!({
        "isAllDay": true,
        "start": {"dateTime": "2026-12-22T00:00:00", "timeZone": "Europe/Berlin"},
        "end": {"dateTime": "2026-12-23T00:00:00", "timeZone": "Europe/Berlin"},
    });
    let series = json!({
        "recurrence": {
            "pattern": {"type": "daily", "interval": 1},
            "range": {"type": "numbered", "startDate": "2026-12-22", "numberOfOccurrences": 5,
                      "recurrenceTimeZone": "Europe/Berlin"},
        },
    });
    // It is eight o'clock.
    let over = json!({
        "start": {"dateTime": "2026-12-22T06:30:00", "timeZone": "Europe/Berlin"},
        "end": {"dateTime": "2026-12-22T07:00:00", "timeZone": "Europe/Berlin"},
    });
    for (tenant, change) in [
        (HOME, json!({})),
        (WORK, over),
        (WORK, json!({"allowNewTimeProposals": false})),
        (WORK, json!({"responseRequested": false})),
        (WORK, series),
        (WORK, whole_days),
    ] {
        let (_fake, mut bench, planning) = opened(&invitation(&change), tenant).await;
        bench.looks_at(1, Some(planning.clone()));
        let details = bench.details(1, |details| details.allowed.answers).await;
        assert!(!details.allowed.proposes, "{change}");
        let moved = bench.acts(&later(planning), Agreed::default()).await;
        assert_eq!(moved, Answer::Theirs("Priya".to_owned()), "{change}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_proposal_goes_to_the_organiser_with_the_answer() {
    let (fake, mut bench, planning) = opened(&invitation(&json!({})), WORK).await;
    bench.looks_at(1, Some(planning.clone()));
    bench.details(1, |details| details.allowed.proposes).await;
    // Far ahead, as a proposal for a time that is over is not sent, by this computer's own clock.
    let wanted = (local("2099-12-22T14:00"), local("2099-12-22T15:00"));
    let act = Act::Answer {
        key: planning,
        reply: Reply {
            note: "Could we start later?".to_owned(),
            proposes: Some(wanted),
            ..Reply::new(my_mail_model::Answer::Tentative)
        },
    };
    let done = bench.acts(&act, Agreed::default()).await;
    let Answer::Done { tells, undoes, .. } = done else {
        panic!("{done:?}")
    };
    assert!(undoes, "it can be taken back first");
    assert_eq!(tells, 1);
    assert_eq!(
        fake.mailbox().calendar().proposed,
        [] as [serde_json::Value; 0]
    );
    bench.waits_out();
    let sent = async {
        while fake.mailbox().calendar().proposed.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let sent = tokio::time::timeout(PATIENCE, sent).await;
    sent.expect("it is sent");
    {
        let mut mailbox = fake.mailbox();
        let book = mailbox.calendar();
        let [proposed] = &book.proposed[..] else {
            panic!("{:?}", book.proposed)
        };
        // Two o'clock in Berlin.
        let start = proposed["start"]["dateTime"].as_str().unwrap();
        let end = proposed["end"]["dateTime"].as_str().unwrap();
        assert!(start.starts_with("2099-12-22T13:00:00"), "{start}");
        assert!(end.starts_with("2099-12-22T14:00:00"), "{end}");
        let mails: Vec<_> = book
            .mails
            .iter()
            .map(|mail| (&*mail.to, &*mail.comment))
            .collect();
        assert_eq!(mails, [("priya@example.org", "Could we start later?")]);
    }
    bench.stop().await;
}

/// Two o'clock far ahead, with a Maybe.
fn proposal(key: Key) -> Act {
    Act::Answer {
        key,
        reply: Reply {
            note: "Could we start later?".to_owned(),
            proposes: Some((local("2099-12-22T14:00"), local("2099-12-22T15:00"))),
            ..Reply::new(my_mail_model::Answer::Tentative)
        },
    }
}

/// What the organiser was sent: mails, and other times.
fn sent(fake: &FakeGraph) -> (usize, usize) {
    let mut mailbox = fake.mailbox();
    let book = mailbox.calendar();
    (book.mails.len(), book.proposed.len())
}

#[tokio::test]
async fn a_proposal_that_is_taken_back_reaches_nobody() {
    let (fake, mut bench, planning) = opened(&invitation(&json!({})), WORK).await;
    let step = bench.does(&proposal(planning), Agreed::default()).await;
    assert!(bench.undoes(step).await);
    assert_eq!(bench.store.waiting_items().await.unwrap(), []);
    bench.waits_out();
    bench.settle().await;
    assert_eq!(sent(&fake), (0, 0));
    bench.stop().await;
}

/// The user proposed another time for what they saw: whether they still want that is asked, and the answer alone isn't sent either.
#[tokio::test]
async fn a_proposal_for_a_meeting_that_changed_meanwhile_is_not_just_sent() {
    let at = |hour: &str| json!({"dateTime": format!("2026-12-22T{hour}:00"), "timeZone": "Europe/Berlin"});
    let moved = json!({"start": at("13:00"), "end": at("13:30")});
    for (change, stays) in [(moved, true), (json!({"isCancelled": true}), false)] {
        let (fake, mut bench, planning) = opened(&invitation(&json!({})), WORK).await;
        bench.does(&proposal(planning), Agreed::default()).await;
        {
            let mut mailbox = fake.mailbox();
            let book = mailbox.calendar();
            let id = book.event_named("c-main", "planning").unwrap();
            book.change_elsewhere(&id, &change);
        }
        bench.waits_out();
        let stopped = bench.stopped_change().await;
        assert_eq!(
            stopped.stands,
            Stands::Asks(Asks::ChangedElsewhere),
            "{change}"
        );
        assert_eq!(sent(&fake), (0, 0), "{change}");
        // The user wants it all the same. For a meeting that was called off it can't be.
        bench.send(CalendarCommand::Decide {
            id: stopped.id,
            decision: Decision::GoOn,
            knows: stopped.told,
        });
        if stays {
            let arrives = async {
                while sent(&fake) == (0, 0) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            let in_time = tokio::time::timeout(PATIENCE, arrives).await;
            in_time.expect("it is sent");
            assert_eq!(sent(&fake), (1, 1));
        } else {
            // It stops once more, whatever is said of it then.
            bench.stopped_change().await;
            assert_eq!(sent(&fake), (0, 0));
        }
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_proposal_for_a_meeting_that_is_gone_says_so() {
    let (fake, mut bench, planning) = opened(&invitation(&json!({})), WORK).await;
    bench.does(&proposal(planning), Agreed::default()).await;
    {
        let mut mailbox = fake.mailbox();
        let book = mailbox.calendar();
        let id = book.event_named("c-main", "planning").unwrap();
        book.remove_elsewhere(&id);
    }
    bench.waits_out();
    let stopped = bench.stopped_change().await;
    assert_eq!(stopped.stands, Stands::Failed(WhyNot::Gone));
    assert_eq!(sent(&fake), (0, 0));
    bench.stop().await;
}

#[tokio::test]
async fn an_acceptance_has_no_other_time() {
    let (fake, mut bench, planning) = opened(&invitation(&json!({})), WORK).await;
    let act = Act::Answer {
        key: planning,
        reply: Reply {
            proposes: Some((local("2099-12-22T14:00"), local("2099-12-22T15:00"))),
            ..Reply::new(my_mail_model::Answer::Accepted)
        },
    };
    let refused = bench.acts(&act, Agreed::default()).await;
    assert_eq!(refused, Answer::Cannot(Cannot::NotOffered));
    assert_eq!(
        fake.mailbox().calendar().mails,
        [] as [crate::mail::tests::fake::Mail; 0]
    );
    bench.stop().await;
}

#[tokio::test]
async fn what_else_is_then_leaves_out_the_meeting_itself() {
    let fake = FakeGraph::start().await;
    let at = |hour: &str| json!({"dateTime": format!("2026-12-22T{hour}:00"), "timeZone": "Europe/Berlin"});
    let lunch = json!({"subject": "lunch", "start": at("12:00"), "end": at("13:00")});
    fake.mailbox()
        .calendar()
        .put("c-main", &invitation(&json!({})));
    fake.mailbox().calendar().put("c-main", &lunch);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["planning", "lunch"]).await;
    let planning = key(&view, "planning");
    // At its own time there is nothing but itself.
    let busy = bench.busy(&planning, times("09:30", "10:00")).await;
    assert_eq!(busy, Some(Vec::new()));
    let busy = bench.busy(&planning, times("12:30", "13:30")).await;
    let (start, end) = times("12:00", "13:00");
    let is_lunch = BusyTime {
        title: "lunch".to_owned(),
        start,
        end,
        all_day: false,
        tentative: false,
    };
    assert_eq!(busy, Some(vec![is_lunch]));
    // Nobody read these days, and one that isn't stored is in no calendar.
    let far = (local("2045-06-01T09:00"), local("2045-06-01T10:00"));
    assert_eq!(bench.busy(&planning, far).await, None);
    let nowhere = bench.busy(&Key::Draft(1), times("09:30", "10:00")).await;
    assert_eq!(nowhere, None);
    bench.stop().await;
}
