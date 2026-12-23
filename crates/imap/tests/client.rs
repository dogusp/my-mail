//! The connections of a mailbox, and waiting for news. The clock is paused in all of these: it goes on
//! when nobody has anything to do, so no limit runs out because the machine is slow.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{BARE, EVERYTHING, Fake, PASSWORD, PLAIN, Passwords, Trick, at, inbox, named};
use my_mail_imap::{
    CredentialProblem, CredentialUnavailable, Credentials, ErrorKind, IdleEnd, IdlePeriod,
    ImapError, WatchEnd,
};
use my_mail_net::Credential;
use tokio::sync::oneshot;
use tokio::time::timeout;

const SOON: Duration = Duration::from_secs(10);

async fn until(what: impl Fn() -> bool) {
    timeout(SOON, async {
        while !what() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn connections_are_used_again_and_never_more_than_three() {
    let fake = Fake::new(PLAIN);
    let client = fake.client().await;
    client
        .connection()
        .await
        .unwrap()
        .open(&named("Trash"))
        .await
        .unwrap();
    client
        .connection()
        .await
        .unwrap()
        .keep_alive()
        .await
        .unwrap();
    assert_eq!(fake.state().sign_ins, 1);

    let first = client.connection_for(&named("Trash")).await.unwrap();
    assert_eq!(first.open_folder().unwrap().name, named("Trash"));
    let _second = client.connection().await.unwrap();
    let _third = client.connection().await.unwrap();
    assert_eq!(fake.state().connections, 3);
    let waits = client.clone();
    let mut fourth = tokio::spawn(async move { waits.connection().await.map(drop) });
    assert!(
        timeout(Duration::from_millis(100), &mut fourth)
            .await
            .is_err()
    );
    drop(first);
    timeout(SOON, fourth).await.unwrap().unwrap().unwrap();
    assert_eq!(fake.state().sign_ins, 3);
}

#[tokio::test(start_paused = true)]
async fn a_broken_or_interrupted_connection_is_not_used_again() {
    let fake = Fake::new(PLAIN);
    let client = fake.client().await;
    fake.trick("NOOP", Trick::Cut);
    assert!(
        client
            .connection()
            .await
            .unwrap()
            .keep_alive()
            .await
            .is_err()
    );
    client
        .connection()
        .await
        .unwrap()
        .keep_alive()
        .await
        .unwrap();
    assert_eq!(fake.state().sign_ins, 2);

    fake.trick("NOOP", Trick::Silence);
    let mut lease = client.connection().await.unwrap();
    assert!(
        timeout(Duration::from_millis(50), lease.keep_alive())
            .await
            .is_err()
    );
    drop(lease);
    client
        .connection()
        .await
        .unwrap()
        .keep_alive()
        .await
        .unwrap();
    assert_eq!(fake.state().sign_ins, 3);

    // After sleep or a change of the network.
    client.reset();
    client
        .connection()
        .await
        .unwrap()
        .keep_alive()
        .await
        .unwrap();
    assert_eq!(fake.state().sign_ins, 4);
    client.close_unused(Duration::ZERO).await;
    assert_eq!(fake.count("LOGOUT"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_allows_one_connection_gets_one() {
    let fake = Fake::new(PLAIN);
    fake.state().most_connections = 1;
    let client = fake.client().await;
    let first = client.connection().await.unwrap();
    let waits = client.clone();
    let second = tokio::spawn(async move { waits.connection().await.map(drop) });
    until(|| client.connection_limit() == 1).await;
    drop(first);
    timeout(SOON, second).await.unwrap().unwrap().unwrap();
    assert_eq!(client.connection_limit(), 1);

    // All of them taken by others: nothing to wait for.
    let fake = Fake::new(PLAIN);
    fake.state().most_connections = 0;
    let client = fake.client().await;
    let error = client.connection().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}

#[tokio::test(start_paused = true)]
async fn a_refused_password_is_tried_once() {
    let fake = Fake::new(PLAIN);
    let passwords = Arc::new(Passwords::new(&["wrong"]));
    let client = fake.client_with(Arc::clone(&passwords)).await;
    let (one, two) = tokio::join!(client.connection(), client.connection());
    for result in [one, two, client.connection().await] {
        assert_eq!(result.unwrap_err().kind(), ErrorKind::SignInAgain);
    }
    assert_eq!(fake.state().sign_ins, 1);
    passwords.set(PASSWORD);
    client.credentials_changed();
    client
        .connection()
        .await
        .unwrap()
        .keep_alive()
        .await
        .unwrap();
    assert_eq!(fake.state().sign_ins, 2);
}

#[tokio::test(start_paused = true)]
async fn a_stale_token_is_renewed_once() {
    let fake = Fake::new(PLAIN);
    let client = fake
        .client_with(Arc::new(Passwords::new(&["stale", PASSWORD])))
        .await;
    client.connection().await.unwrap();
    assert_eq!(fake.state().sign_ins, 2);
    let fake = Fake::new(PLAIN);
    let client = fake
        .client_with(Arc::new(Passwords::new(&["a", "b", PASSWORD])))
        .await;
    assert!(matches!(
        client.connection().await,
        Err(ImapError::SignInRefused(_))
    ));
    assert_eq!(fake.state().sign_ins, 2);
}

struct Locked;

#[allow(
    clippy::unused_async_trait_impl,
    reason = "a double has nothing to wait for"
)]
impl Credentials for Locked {
    async fn credential(&self) -> Result<Credential, CredentialUnavailable> {
        Err(CredentialUnavailable::new(
            CredentialProblem::KeyringLocked,
            None,
        ))
    }

    async fn refused(&self, _: &Credential) -> bool {
        false
    }
}

#[tokio::test(start_paused = true)]
async fn without_a_password_the_server_is_not_bothered() {
    let fake = Fake::new(PLAIN);
    let client = fake.client_with(Locked).await;
    assert!(matches!(
        client.connection().await,
        Err(ImapError::Credential(_))
    ));
    // It is no refusal by the server: later it may work.
    assert!(matches!(
        client.connection().await,
        Err(ImapError::Credential(_))
    ));
    assert_eq!(fake.state().sign_ins, 0);
}

#[tokio::test(start_paused = true)]
async fn watching_ends_with_news() {
    for capabilities in [EVERYTHING, PLAIN] {
        let fake = Fake::with_mails(capabilities, 2);
        let client = fake.client().await;
        let inbox = inbox();
        let watch = client.watch(at(&inbox), std::future::pending());
        let change = async {
            until(|| fake.count("IDLE") == 1).await;
            fake.inbox(|inbox| inbox.add(&common::mail(3)));
        };
        let (end, ()) = timeout(SOON, async { tokio::join!(watch, change) })
            .await
            .unwrap();
        let WatchEnd::News(hints) = end.unwrap() else {
            panic!()
        };
        assert!(hints.arrived && !hints.removed);

        let watch = client.watch(at(&inbox), std::future::pending());
        let change = async {
            until(|| fake.count("IDLE") == 2).await;
            fake.inbox(|inbox| inbox.remove(1));
        };
        let (end, ()) = timeout(SOON, async { tokio::join!(watch, change) })
            .await
            .unwrap();
        let WatchEnd::News(hints) = end.unwrap() else {
            panic!()
        };
        assert!(hints.removed && !hints.arrived);
        assert_eq!(fake.state().sign_ins, 1);
    }
}

#[tokio::test(start_paused = true)]
async fn watching_can_be_stopped_and_needs_idle() {
    let fake = Fake::new(PLAIN);
    let client = fake.client().await;
    let inbox = inbox();
    let (stop, stopped) = oneshot::channel::<()>();
    let watch = client.watch(at(&inbox), async {
        let _ = stopped.await;
    });
    let stopping = async {
        until(|| fake.count("IDLE") == 1).await;
        stop.send(()).unwrap();
    };
    let (end, ()) = timeout(SOON, async { tokio::join!(watch, stopping) })
        .await
        .unwrap();
    assert_eq!(end.unwrap(), WatchEnd::Stopped);
    // The connection is as good as before.
    client
        .connection()
        .await
        .unwrap()
        .keep_alive()
        .await
        .unwrap();
    assert_eq!(fake.state().sign_ins, 1);

    let client = Fake::new(BARE).client().await;
    let error = client
        .watch(at(&inbox), std::future::pending())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
}

#[tokio::test(start_paused = true)]
async fn with_one_connection_work_goes_before_news() {
    let fake = Fake::with_mails(PLAIN, 1);
    fake.state().most_connections = 1;
    let client = fake.client().await;
    let inbox = inbox();
    let watcher = client.clone();
    let watch = tokio::spawn(async move {
        let inbox = common::inbox();
        watcher.watch(at(&inbox), std::future::pending()).await
    });
    until(|| fake.count("IDLE") == 1).await;
    for round in 2..6 {
        let mut lease = timeout(SOON, client.connection()).await.unwrap().unwrap();
        lease.list_uids(at(&inbox)).await.unwrap();
        drop(lease);
        // Then it goes on waiting.
        until(|| fake.count("IDLE") >= round).await;
    }
    assert_eq!(client.connection_limit(), 1);
    fake.inbox(|inbox| inbox.add(&common::mail(2)));
    let end = timeout(SOON, watch).await.unwrap().unwrap().unwrap();
    assert!(matches!(end, WatchEnd::News(_)));
}

#[tokio::test(start_paused = true)]
async fn news_of_other_folders() {
    let fake = Fake::new(&format!("{PLAIN} NOTIFY"));
    let client = fake.client().await;
    let inbox = inbox();
    let watch = client.watch(at(&inbox), std::future::pending());
    let change = async {
        until(|| fake.count("IDLE") == 1).await;
        fake.tell("* STATUS \"Archive\" (MESSAGES 1 UIDNEXT 2 UIDVALIDITY 7)");
    };
    let (end, ()) = timeout(SOON, async { tokio::join!(watch, change) })
        .await
        .unwrap();
    let WatchEnd::News(hints) = end.unwrap() else {
        panic!()
    };
    assert_eq!(hints.folders[&named("Archive")].messages, Some(1));
    assert_eq!(fake.count("NOTIFY SET"), 1);
    fake.tell("* OK [NOTIFICATIONOVERFLOW] too much");
    let end = timeout(SOON, client.watch(at(&inbox), std::future::pending()))
        .await
        .unwrap();
    let WatchEnd::News(hints) = end.unwrap() else {
        panic!()
    };
    assert!(hints.everything);
    fake.tell("* LIST () \"/\" \"New\"");
    let end = timeout(SOON, client.watch(at(&inbox), std::future::pending()))
        .await
        .unwrap();
    assert!(matches!(end.unwrap(), WatchEnd::News(hints) if hints.folders_changed));
    assert_eq!(fake.count("NOTIFY SET"), 2);
}

#[tokio::test(start_paused = true)]
async fn idle_is_renewed_and_a_dead_connection_is_found_out() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let period = IdlePeriod::default();
    let before = tokio::time::Instant::now();
    let end = connection
        .idle(at(&inbox), period, std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, IdleEnd::Quiet);
    assert!(before.elapsed() >= Duration::from_mins(25));
    assert!(before.elapsed() < Duration::from_mins(26));
    connection.keep_alive().await.unwrap();

    // The router forgot the connection: nothing comes back, not even to DONE.
    fake.trick("IDLE", Trick::Say("+ idling\r\n".to_owned()));
    fake.trick("DONE", Trick::Silence);
    let error = connection
        .idle(at(&inbox), period.shorter(), std::future::pending())
        .await;
    assert!(matches!(error, Err(ImapError::Timeout)), "{error:?}");
    assert!(!connection.is_usable());
}

#[tokio::test(start_paused = true)]
async fn idle_that_the_server_refuses_or_ends() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let period = IdlePeriod::default();
    fake.trick("IDLE", Trick::Say("{tag} NO not now\r\n".to_owned()));
    let error = connection
        .idle(at(&inbox), period, std::future::pending())
        .await;
    assert!(matches!(error, Err(ImapError::Refused(_))));
    fake.trick(
        "IDLE",
        Trick::Say("+ x\r\n* 5 EXISTS\r\n{tag} OK enough\r\n".to_owned()),
    );
    let end = connection
        .idle(at(&inbox), period, std::future::pending())
        .await
        .unwrap();
    assert!(matches!(end, IdleEnd::News(hints) if hints.arrived));
    fake.trick("IDLE", Trick::Say("+ x\r\n{tag} OK enough\r\n".to_owned()));
    let end = connection
        .idle(at(&inbox), period, std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, IdleEnd::Quiet);
    // News that came with another command are not waited for again.
    fake.trick("NOOP", Trick::First("* 9 EXISTS\r\n".to_owned()));
    connection.keep_alive().await.unwrap();
    let end = connection
        .idle(at(&inbox), period, std::future::pending())
        .await
        .unwrap();
    assert!(matches!(end, IdleEnd::News(_)));
}

/// Compiles only when what the client does can move between threads.
#[tokio::test(start_paused = true)]
async fn a_client_can_be_used_from_any_task() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    let client = fake.client().await;
    tokio::spawn(async move {
        let inbox = inbox();
        let mut lease = client.connection().await?;
        lease.folders().await?;
        lease.list_uids(at(&inbox)).await?;
        lease
            .move_messages(at(&inbox), &common::uids([1]), &named("Trash"))
            .await?;
        drop(lease);
        client.watch(at(&inbox), std::future::ready(())).await
    })
    .await
    .unwrap()
    .unwrap();
}
