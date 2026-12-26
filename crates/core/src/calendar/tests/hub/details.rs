use my_mail_model::{Reply, Timestamp};

use super::acting::{Answer, *};
use super::*;
use crate::agenda::Phase;
use crate::calendar::{Act, Agreed, Cannot, Deletes, Details, Edits, Looked, Question, Which};

impl Bench {
    pub(super) fn looks_at(&self, look: u64, key: Option<Key>) {
        self.send(CalendarCommand::LookAt { look, key });
    }

    /// What is told of this look, once it is as wanted.
    async fn looked(&mut self, look: u64, wanted: impl Fn(&Looked) -> bool) -> Looked {
        loop {
            if let CalendarEvent::Looked { look: of, looked } = self.event().await
                && of == look
                && wanted(&looked)
            {
                return looked;
            }
        }
    }

    pub(super) async fn details(
        &mut self,
        look: u64,
        wanted: impl Fn(&Details) -> bool,
    ) -> Details {
        let is_wanted = |looked: &Looked| matches!(looked, Looked::At(details) if wanted(details));
        match self.looked(look, is_wanted).await {
            Looked::At(details) => *details,
            other => panic!("{other:?}"),
        }
    }
}

pub(super) fn invitation(uid: &str, more: &str) -> String {
    event(
        uid,
        &format!(
            "DTSTART:20261222T083000Z\r\nDTEND:20261222T093000Z\r\n{more}DESCRIPTION:Bring the numbers.\r\n\
             ORGANIZER:mailto:mara@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:mara@example.org\r\n\
             ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:me1@example.com"
        ),
    )
}

pub(super) fn yes(key: Key) -> Act {
    Act::Answer {
        key,
        reply: Reply::new(my_mail_model::Answer::Accepted),
    }
}

/// The user says it themselves, and nobody is told.
fn silently(which: Option<Which>) -> Agreed {
    Agreed {
        which,
        tells: Some((my_mail_model::TellingChoice::Nobody, false)),
        ..Agreed::default()
    }
}

#[tokio::test]
async fn an_event_that_is_looked_at_is_told_again_when_it_changes() {
    let fake = dav().await;
    fake.put("work", "plan.ics", invitation("plan", ""));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["plan", "stand-up"]).await;
    let (plan, stand_up) = (key(&view, "plan"), key(&view, "stand-up"));
    bench.looks_at(1, Some(plan.clone()));
    let details = bench.details(1, |details| details.allowed.answers).await;
    assert_eq!(details.key, plan);
    assert_eq!(details.event.title.as_str(), "plan");
    assert_eq!(details.words.as_deref(), Some("Bring the numbers."));
    assert_eq!(details.allowed.edits, Edits::OwnPart);
    assert_eq!(details.allowed.deletes, Deletes::Decline);
    assert_eq!(details.phase, Phase::Ahead);
    assert!(details.series.is_none() && !details.joins && !details.is_first_only);
    assert_eq!(details.overlaps.len(), 1);
    assert_eq!(details.overlaps[0].title, "stand-up");
    assert_eq!(details.is_free, Some(false));
    // Only a link of a service that is known, and only by https, is one to join by.
    let linked = |url: &str| {
        let mut details = details.clone();
        details.event.online = my_mail_model::Online::Link {
            url: url.to_owned(),
            service: None,
        };
        details.join_link().map(str::to_owned)
    };
    let teams = "https://teams.microsoft.com/l/meetup-join/1";
    assert_eq!(linked(teams).as_deref(), Some(teams));
    for url in [
        "http://teams.microsoft.com/l/1",
        "https://example.org/",
        "tel:+123",
        "teams",
    ] {
        assert_eq!(linked(url), None, "{url}");
    }
    assert_eq!(details.join_link(), None);
    let said = format!("{details:?}");
    for word in ["plan", "numbers", "stand-up", "mara"] {
        assert!(!said.contains(word), "{word}: {said}");
    }

    // The other one goes, and the time is free.
    bench.does(&delete(stand_up), Agreed::default()).await;
    let details = bench
        .details(1, |details| details.overlaps.is_empty())
        .await;
    assert_eq!(details.is_free, Some(true));
    // Time goes by.
    bench.clock.pass(100 * 60_000, false);
    bench
        .details(1, |details| details.phase == Phase::Now)
        .await;
    bench.clock.pass(60 * 60_000, false);
    let details = bench
        .details(1, |details| details.phase == Phase::Past)
        .await;
    assert_eq!(details.is_free, None, "it is over");

    fake.remove("work", "plan.ics");
    bench.send(CalendarCommand::Refresh);
    bench.looked(1, |looked| *looked == Looked::Gone).await;
    bench.looks_at(1, None);
    bench.looks_at(2, Some(Key::Draft(1)));
    bench.looked(2, |looked| *looked == Looked::Gone).await;
    bench.stop().await;
}

#[tokio::test]
async fn an_event_can_be_looked_at_while_no_calendar_is_on_the_screen() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    let stand_up = key(&view, "stand-up");
    bench.send(CalendarCommand::Hide);
    bench.looks_at(7, Some(stand_up.clone()));
    let details = bench.details(7, |_| true).await;
    assert_eq!(details.allowed.edits, Edits::All);
    bench
        .does(&titled(stand_up, "coffee"), Agreed::default())
        .await;
    let details = bench
        .details(7, |details| details.event.title.as_str() == "coffee")
        .await;
    assert_eq!(details.saving, Saving::Waiting);
    bench.waits_out();
    bench
        .details(7, |details| details.saving == Saving::Saved)
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn an_invitation_is_answered() {
    let fake = dav().await;
    // It never says whether it writes to people.
    fake.fail("OPTIONS", "", Fault::status(403), 1000);
    fake.remove("work", "stand-up.ics");
    fake.put("work", "plan.ics", invitation("plan", ""));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["plan"]).await;
    let plan = key(&view, "plan");
    let asked = bench.acts(&yes(plan.clone()), Agreed::default()).await;
    assert_eq!(
        asked,
        Answer::Asks(
            Question::WhoTells {
                guests: 1,
                account: bench.account(0)
            },
            false
        )
    );
    for reply in [
        Reply::new(my_mail_model::Answer::None),
        Reply {
            proposes: Some((
                Timestamp::from_unix_millis(0),
                Timestamp::from_unix_millis(1),
            )),
            ..Reply::new(my_mail_model::Answer::Accepted)
        },
    ] {
        let act = Act::Answer {
            key: plan.clone(),
            reply,
        };
        let answer = bench.acts(&act, silently(None)).await;
        assert_eq!(answer, Answer::Cannot(Cannot::NotOffered));
    }
    bench.does(&yes(plan), silently(None)).await;
    bench.waits_out();
    text_has(
        &fake,
        "plan.ics",
        "PARTSTAT=ACCEPTED:mailto:me1@example.com",
    )
    .await;
    bench.stop().await;
}

#[tokio::test]
async fn the_first_answer_is_for_the_whole_series_and_a_later_one_is_asked_about() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put(
        "work",
        "plan.ics",
        invitation("plan", "RRULE:FREQ=DAILY;COUNT=5\r\n"),
    );
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["plan"]).await;
    let plan = key(&view, "plan");
    bench.does(&yes(plan.clone()), silently(None)).await;
    bench.waits_out();
    text_has(
        &fake,
        "plan.ics",
        "PARTSTAT=ACCEPTED:mailto:me1@example.com",
    )
    .await;
    bench.looks_at(1, Some(plan.clone()));
    let details = bench
        .details(1, |details| {
            details.saving == Saving::Saved
                && details.event.answer == Some(my_mail_model::Answer::Accepted)
        })
        .await;
    assert!(details.series.is_some());

    let no = Act::Answer {
        key: plan,
        reply: Reply::new(my_mail_model::Answer::Declined),
    };
    let asked = bench.acts(&no, silently(None)).await;
    let Answer::Asks(Question::Which { one, later, .. }, false) = asked else {
        panic!("{asked:?}")
    };
    assert!(one && !later);
    bench.does(&no, silently(Some(Which::OnlyThis))).await;
    bench.waits_out();
    text_has(&fake, "plan.ics", "RECURRENCE-ID").await;
    let text = fake.text("work", "plan.ics").unwrap();
    assert!(
        text.contains("PARTSTAT=DECLINED:mailto:me1@example.com"),
        "{text}"
    );
    assert!(
        text.contains("PARTSTAT=ACCEPTED:mailto:me1@example.com"),
        "{text}"
    );
    bench.stop().await;
}

/// Whoever looks at an event on its way to another calendar sees it where it stands: in the new one.
#[tokio::test]
async fn an_event_on_its_way_is_said_to_be_in_its_new_calendar() {
    let fake = dav().await;
    fake.add_collection(Kind::Calendars, "home", "Home");
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    let (key, from) = (key(&view, "stand-up"), view.rows[0].calendar.unwrap());
    let calendars = bench.store.calendars().await.unwrap();
    let to = calendars.iter().find(|one| one.id != from).unwrap().id;
    let is_in = |looked: &Looked, wanted| match looked {
        Looked::At(now) => {
            now.calendar == wanted && (now.calendar_name == "Home") == (wanted == to)
        }
        _ => false,
    };
    bench.looks_at(1, Some(key.clone()));
    bench.looked(1, |looked| is_in(looked, from)).await;
    let act = Act::Move { key, to };
    bench.does(&act, Agreed::default()).await;
    bench.looked(1, |looked| is_in(looked, to)).await;
    bench.waits_out();
    // It is there, and in no other.
    bench
        .looked(1, |looked| {
            let saved = |now: &Details| now.saving == crate::calendar::Saving::Saved;
            is_in(looked, to) && matches!(looked, Looked::At(now) if saved(now))
        })
        .await;
    bench.stop().await;
}
