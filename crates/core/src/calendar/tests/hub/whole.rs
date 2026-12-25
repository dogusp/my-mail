//! What is done with a whole series at Microsoft, where the meetings that differ lose what is theirs, and what is said to its guests.

use my_mail_model::{EventWork, OccurrenceTime};
use my_mail_store::ItemCall;

use super::acting::{Answer, key, later, only};
use super::*;
use crate::calendar::{Act, Agreed, Asks, Deed, Question, Stands, WaitingChange, Which};
use crate::mail::tests::fake::FakeGraph;

/// Every day at half past nine in Berlin, from Monday 21 December on, five times; with a guest or without.
pub(super) async fn daily(with_guest: bool) -> (FakeGraph, String) {
    let fake = FakeGraph::start().await;
    let at = |hour: &str| json!({"dateTime": format!("2026-12-21T{hour}:00"), "timeZone": "Europe/Berlin"});
    let mut series = json!({
        "subject": "daily", "start": at("09:30"), "end": at("10:00"),
        "recurrence": {
            "pattern": {"type": "daily", "interval": 1},
            "range": {"type": "numbered", "startDate": "2026-12-21", "numberOfOccurrences": 5,
                      "recurrenceTimeZone": "Europe/Berlin"},
        },
    });
    if with_guest {
        let guest = json!({"name": "Mara", "address": "mara@example.org"});
        series["attendees"] = json!([{"type": "required", "emailAddress": guest}]);
    }
    let id = fake.mailbox().calendar().put("c-main", &series);
    (fake, id)
}

async fn opened(fake: &FakeGraph, day: Goal) -> (Bench, Key) {
    let mut bench = Bench::with(vec![Where::Microsoft], |_| {}, fake.config()).await;
    bench.show(View::Day, day);
    let view = bench.has(&["daily"]).await;
    let key = key(&view, "daily");
    (bench, key)
}

/// Somebody gives one of the meetings another title.
fn renamed(fake: &FakeGraph, series: &str, day: &str) {
    let id = format!("{series}_{day}");
    let words = json!({"subject": "theirs"});
    fake.mailbox().calendar().change_elsewhere(&id, &words);
}

fn losses(asked: &Answer) -> usize {
    match asked {
        Answer::Asks(Question::SeriesLoses(losses), _) => losses.changed.len(),
        other => panic!("{other:?}"),
    }
}

impl Bench {
    async fn stops(&mut self) -> WaitingChange {
        loop {
            if let CalendarEvent::Stopped(change) = self.event().await {
                return *change;
            }
        }
    }
}

#[tokio::test]
async fn what_somebody_changed_since_the_question_is_asked_about_again() {
    let (fake, series) = daily(false).await;
    renamed(&fake, &series, "2026-12-23");
    let (mut bench, key) = opened(&fake, Goal::Today).await;
    let act = later(key);
    let mut agreed = only(Which::All);
    assert_eq!(losses(&bench.acts(&act, agreed).await), 1);
    agreed.losses = true;
    bench.does(&act, agreed).await;
    // While it can still be taken back.
    renamed(&fake, &series, "2026-12-24");
    bench.waits_out();
    let change = bench.stops().await;
    assert_eq!(
        (change.deed, change.stands),
        (Deed::Change, Stands::Asks(Asks::LosesSomething))
    );
    // It goes on only with what is shown now.
    let act = Act::GoOn { id: change.id };
    assert_eq!(losses(&bench.acts(&act, Agreed::default()).await), 2);
    let agreed = Agreed {
        losses: true,
        ..Agreed::default()
    };
    bench.does(&act, agreed).await;
    loop {
        let view = bench.view(|view| view.known == Known::Current).await;
        let row = &view.rows[0];
        if matches!(row.time, OccurrenceTime::Timed(start, _) if start == local("2026-12-22T11:30"))
        {
            break;
        }
    }
    bench.stop().await;
}

/// "They hold for what was shown last, and for nothing else": agreeing before anything was shown is no answer.
#[tokio::test]
async fn nobody_agrees_to_what_they_were_not_shown() {
    let (fake, series) = daily(false).await;
    renamed(&fake, &series, "2026-12-23");
    let (mut bench, key) = opened(&fake, Goal::Today).await;
    let agreed = Agreed {
        losses: true,
        ..only(Which::All)
    };
    let asked = bench.acts(&later(key), agreed).await;
    assert_eq!(losses(&asked), 1);
    bench.stop().await;
}

/// A series is ended without a cancellation, so no message can go with it: none is offered, and one that comes all the same is not
/// dropped in silence. From the first meeting on it is the whole series, and the message goes along.
#[tokio::test]
async fn a_message_goes_with_all_later_ones_or_is_not_offered() {
    let words = "Sorry, no more of these";
    for (day, is_first) in [(tuesday().plus(-1), true), (tuesday(), false)] {
        let (fake, _) = daily(true).await;
        let (mut bench, key) = opened(&fake, Goal::Day(day)).await;
        let delete = |note: &str| Act::Delete {
            key: key.clone(),
            note: note.to_owned(),
        };
        let mut agreed = only(Which::ThisAndLater);
        let cancels = |with_message| {
            let guests = 1;
            Answer::Asks(
                Question::Cancel {
                    guests,
                    with_message,
                },
                false,
            )
        };
        let asked = bench.acts(&delete(""), agreed).await;
        assert_eq!(asked, cancels(is_first));
        agreed.cancels = true;
        let answer = bench.acts(&delete(words), agreed).await;
        if is_first {
            assert!(
                matches!(answer, Answer::Done { tells: 1, .. }),
                "{answer:?}"
            );
        } else {
            assert_eq!(answer, cancels(false));
            assert_eq!(bench.store.waiting_items().await.unwrap(), []);
            bench.does(&delete(" "), agreed).await;
        }
        let waiting = bench.store.waiting_items().await.unwrap();
        let ItemCall::Event(call) = &waiting[0].call else {
            panic!("a meeting")
        };
        match &call.work {
            EventWork::Delete { note, .. } => assert!(is_first && note == words),
            EventWork::End { .. } => assert!(!is_first),
            other => panic!("{other:?}"),
        }
        bench.stop().await;
    }
}
