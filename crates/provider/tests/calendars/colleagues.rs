//! The calendar of a colleague at Microsoft: all of it, only when they are busy, or nothing.

use std::sync::Arc;

use my_mail_graph::GraphClient;
use my_mail_model::{
    AccountKind, Changeable, Description, EventNews, EventRecord, RemoteId, ShowAs, StoredEvent,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{
    CalendarRound, Calendars, Colleague, Opened, Refusal, colleague, whose,
};
use serde_json::json;

use crate::graph::{FakeGraph, FakeTokens};
use crate::world::{BEN, Fake, LENA, World, at, spring};

fn fake(world: &World) -> &FakeGraph {
    let Fake::Microsoft(fake) = &world.fake else {
        panic!("Microsoft");
    };
    fake
}

/// Lena is away in the evening of 16 March, and at the same time perhaps busy.
fn make_lena_busy(world: &World) {
    let (from, until) = (at("2027-03-16T18:00:00Z"), at("2027-03-16T20:00:00Z"));
    let time = |status: &str| (from.unix_millis(), until.unix_millis(), status.to_owned());
    let mut mailbox = fake(world).mailbox();
    let busy = &mut mailbox.calendar().busy;
    busy.insert(
        LENA.to_owned(),
        vec![time("tentative"), time("oof"), time("busy"), time("free")],
    );
}

fn blocks(round: &CalendarRound) -> Vec<&EventRecord> {
    round
        .news
        .iter()
        .map(|one| match one {
            EventNews::Event(stored) => {
                let StoredEvent { event, kept, .. } = &**stored;
                assert!(kept.is_none());
                event
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn a_shared_calendar_is_opened_with_its_events() {
    let world = World::microsoft().await;
    for (who, can_edit) in [(LENA, false), (BEN, true)] {
        fake(&world)
            .mailbox()
            .calendar()
            .add_colleague(who, can_edit);
        let who = who.parse().unwrap();
        let Opened::Calendar(record) = world.client.open(&who).await.unwrap() else {
            panic!("{who}");
        };
        let calendar = &record.calendar;
        assert_eq!(calendar.id, colleague(&who).unwrap());
        let theirs = Colleague {
            who: who.clone(),
            only_busy: false,
        };
        assert_eq!(whose(&calendar.id), Some(theirs));
        // Their name: every main calendar is called "Calendar".
        assert_eq!(calendar.name, who.as_str());
        let rights = calendar.rights;
        assert!(!calendar.is_main && rights.see_details && !rights.see_private);
        assert_eq!((rights.add, rights.change), (can_edit, can_edit));
        assert!(!rights.rename && !rights.remove);
        // It is read like any other, by the id it was given.
        let time =
            |hour: u8| json!({"dateTime": format!("2027-03-16T{hour}:00:00"), "timeZone": "UTC"});
        let event = json!({"subject": "Their day", "start": time(10), "end": time(11)});
        let of = format!("c-of-{who}");
        fake(&world).mailbox().calendar().put(&of, &event);
        let round = world.client.round(&calendar.id, None, spring()).await;
        assert_eq!(round.unwrap().news.len(), 1);
    }
    assert_eq!(world.told(), 0);
}

#[tokio::test]
async fn where_only_busy_times_are_shared_they_are_the_calendar() {
    // Either there is no calendar to be seen, or there is one and its events are refused.
    for is_seen in [false, true] {
        let world = World::microsoft().await;
        if is_seen {
            let mut mailbox = fake(&world).mailbox();
            let book = mailbox.calendar();
            book.add_colleague(LENA, false);
            book.closed.insert(format!("c-of-{LENA}"));
        }
        make_lena_busy(&world);
        let who = LENA.parse().unwrap();
        let Opened::OnlyBusy(record) = world.client.open(&who).await.unwrap() else {
            panic!("{is_seen}");
        };
        let calendar = &record.calendar;
        assert_eq!(calendar.name, LENA);
        let theirs = Colleague {
            who: LENA.parse().unwrap(),
            only_busy: true,
        };
        assert_eq!(whose(&calendar.id), Some(theirs));
        let rights = calendar.rights;
        assert!(!rights.see_details && !rights.see_private && !rights.add && !rights.change);
        assert!(!rights.delete && !rights.rename && !rights.remove && !calendar.is_main);

        let round = world.client.round(&calendar.id, None, spring()).await;
        let round = round.unwrap();
        assert!(round.is_full && !round.has_more && round.unnamed == 0);
        // One block for the same time, and it says the most certain.
        let [block] = blocks(&round)[..] else {
            panic!("{round:?}");
        };
        assert_eq!(block.show_as, ShowAs::Away);
        assert_eq!(
            block.moments,
            Some((at("2027-03-16T18:00:00Z"), at("2027-03-16T20:00:00Z")))
        );
        assert_eq!(block.title.as_str(), "");
        assert_eq!(block.description, Some(Description::Plain(String::new())));
        assert_eq!(block.changeable, Changeable::Nothing);
        // There is nothing behind a block that could be read, and it is not gone either.
        let one = world.client.event(&calendar.id, &block.id).await;
        assert_eq!(one.unwrap(), []);

        // The next round is whole again, so that a time that is free now goes.
        let cursor = round.cursor;
        let id = block_ids(&world, &calendar.id).await;
        fake(&world)
            .mailbox()
            .calendar()
            .busy
            .insert(LENA.to_owned(), Vec::new());
        let next = world
            .client
            .round(&calendar.id, Some(&cursor), spring())
            .await;
        let next = next.unwrap();
        assert!(next.is_full && next.news.is_empty() && id.len() == 1);
    }
}

/// The ids of the blocks, which stay the same from round to round.
async fn block_ids(world: &World, calendar: &RemoteId) -> Vec<RemoteId> {
    let ids = async || {
        let round = world.client.round(calendar, None, spring()).await.unwrap();
        let ids = blocks(&round).into_iter().map(|one| one.id.clone());
        ids.collect::<Vec<_>>()
    };
    let first = ids().await;
    assert_eq!(first, ids().await);
    first
}

#[tokio::test]
async fn who_shares_nothing_is_nobody() {
    let world = World::microsoft().await;
    let opened = world.client.open(&LENA.parse().unwrap()).await;
    assert_eq!(opened.unwrap(), Opened::No);
    // They stop sharing later: what was seen of them does not become an empty calendar.
    make_lena_busy(&world);
    let Opened::OnlyBusy(record) = world.client.open(&LENA.parse().unwrap()).await.unwrap() else {
        panic!("her times");
    };
    fake(&world).mailbox().calendar().busy.clear();
    let round = world
        .client
        .round(&record.calendar.id, None, spring())
        .await;
    assert_eq!(round.unwrap_err().refusal(), Some(Refusal::NotShared));
}

/// A colleague whose mailbox Microsoft Graph doesn't reach, as in a company that keeps some at home, shares nothing with its events; when
/// they are busy can be known all the same.
#[tokio::test]
async fn a_mailbox_that_is_kept_elsewhere_can_still_say_when_they_are_busy() {
    let world = World::microsoft().await;
    let elsewhere = || {
        let error = json!({"error": {"code": "MailboxNotEnabledForRESTAPI", "message": "A made-up message."}});
        wiremock::ResponseTemplate::new(404).set_body_json(error)
    };
    fake(&world).mailbox().fail("/users/", 100, elsewhere());
    let who = LENA.parse().unwrap();
    assert_eq!(world.client.open(&who).await.unwrap(), Opened::No);
    make_lena_busy(&world);
    let opened = world.client.open(&who).await.unwrap();
    assert!(matches!(opened, Opened::OnlyBusy(_)), "{opened:?}");
}

#[test]
fn no_other_calendar_is_anybodys() {
    for id in [
        "AAMkAD-made-up",
        "colleague:",
        "colleague:nobody",
        "busy:",
        "lena@example.com",
    ] {
        assert_eq!(whose(&id.parse::<RemoteId>().unwrap()), None, "{id}");
    }
}

/// A server in trouble has not said that nothing is shared.
#[tokio::test]
async fn trouble_is_not_a_no() {
    let world = World::microsoft().await;
    fake(&world).mailbox().calendar().add_colleague(LENA, false);
    let trouble = wiremock::ResponseTemplate::new(500);
    fake(&world).mailbox().fail("/users/", 100, trouble);
    let error = world.client.open(&LENA.parse().unwrap()).await.unwrap_err();
    assert_eq!(error.refusal(), None);
    assert_ne!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn elsewhere_nobodys_calendar_is_opened() {
    let mut worlds = World::all().await;
    // A personal account at Microsoft has no colleagues.
    let home = {
        let tokens = Arc::new(FakeTokens::default());
        let client = GraphClient::new(fake(&worlds[0]).config(), tokens).unwrap();
        Calendars::microsoft(client, AccountKind::Personal)
    };
    worlds[0].client = home;
    for world in worlds {
        let can = world.client.abilities().await.unwrap();
        assert!(!can.colleagues_calendars, "{}", world.name);
        let before = world.writes();
        let error = world.client.open(&LENA.parse().unwrap()).await.unwrap_err();
        assert_eq!(error.refusal(), Some(Refusal::NotOffered), "{}", world.name);
        if world.is_microsoft() {
            // Nor are others' times asked for, though the server would say them.
            make_lena_busy(&world);
            let answers = world.client.busy(&[LENA.parse().unwrap()], spring()).await;
            assert!(!can.free_busy && answers.unwrap()[0].busy.is_none());
        }
        assert_eq!(world.writes(), before);
    }
}
