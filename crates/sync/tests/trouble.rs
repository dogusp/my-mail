//! The engine when something is wrong: throttling, a failing server, no network, a refused
//! sign-in, a mailbox that cannot be read, and other accounts and folders meanwhile.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::fake::{FakeGraph, FakeTokens, error};
use common::{Bench, PATIENCE, account, messages, on_demand};
use my_mail_graph::{GraphClient, TokenProblem};
use my_mail_model::{ListScope, Timestamp};
use my_mail_store::Store;
use my_mail_sync::{Activity, Backoff, Connectivity, Engine, Notice, Parts, ProblemKind};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use wiremock::ResponseTemplate;

fn problem(activity: &Activity) -> Option<ProblemKind> {
    match activity {
        Activity::Problem { kind, .. } => Some(*kind),
        _ => None,
    }
}

#[tokio::test]
async fn a_throttled_account_asks_nothing_until_microsoft_said() {
    let mut bench = Bench::new().await;
    bench.config.slow_after = Duration::from_millis(300);
    bench.fake.mailbox().fill("f-inbox", 5);
    // Longer than the client itself waits.
    let answer = error(429, "TooManyRequests").insert_header("Retry-After", "1");
    bench.fake.mailbox().fail("f-inbox/messages", 1, answer);
    let begun = Timestamp::now();
    bench.start();
    // Slow is said only once it has lasted.
    let status = bench
        .status(|activity| matches!(activity, Activity::Slow { retry_at: Some(_) }))
        .await;
    let Activity::Slow { retry_at } = status.activity else {
        unreachable!()
    };
    let wait = retry_at.unwrap().unix_millis() - begun.unix_millis();
    assert!((1_000..3_000).contains(&wait), "{wait}");
    assert!(status.first_load.is_some());
    // Neither the user nor another folder shortens the wait.
    bench.engine().refresh();
    let sent = bench.folder("f-sent").await;
    bench.engine().open(Some(ListScope::Folder(sent)));
    bench.up_to_date().await;
    bench.assert_same().await;
    let mailbox = bench.fake.mailbox();
    let at = mailbox
        .requests
        .iter()
        .position(|(_, request)| request.contains("f-inbox/messages"))
        .unwrap();
    let pause = mailbox.requests[at + 1].0 - mailbox.requests[at].0;
    assert!(pause >= Duration::from_secs(1), "{pause:?}");
}

#[tokio::test]
async fn a_server_that_fails_for_a_moment_is_asked_again() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 5);
    bench
        .fake
        .mailbox()
        .fail("", 12, error(503, "serviceNotAvailable"));
    bench.start();
    bench.up_to_date().await;
    bench.assert_same().await;
}

#[tokio::test]
async fn one_folder_that_fails_does_not_stop_the_others() {
    for (status, code, kind) in [
        (500, "generalException", ProblemKind::Unexpected),
        (403, "ErrorAccessDenied", ProblemKind::AccessDenied),
        (400, "ErrorInvalidRequest", ProblemKind::Unexpected),
    ] {
        let mut bench = Bench::new().await;
        {
            let mut mailbox = bench.fake.mailbox();
            mailbox.fill("f-inbox", 5);
            mailbox.fill("f-sent", 5);
            mailbox.fill("f-archive", 5);
            mailbox.fail("f-sent/messages", 100_000, error(status, code));
        }
        bench.start();
        // The first load ends without it, and the account is up to date.
        bench.up_to_date().await;
        assert_eq!(bench.ids("f-inbox").await.len(), 5);
        assert_eq!(bench.ids("f-archive").await.len(), 5);
        assert_eq!(bench.ids("f-sent").await.len(), 0);
        // Once the user looks at it, the status says what is wrong.
        let sent = bench.folder("f-sent").await;
        bench.engine().open(Some(ListScope::Folder(sent)));
        bench
            .status(|activity| problem(activity) == Some(kind))
            .await;
        bench.fake.mailbox().heal();
        bench.up_to_date().await;
        bench.assert_same().await;
    }
}

#[tokio::test]
async fn a_folder_gone_before_the_list_says_so_is_dropped() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().add_folder("f-short", "root");
    bench.start();
    bench.up_to_date().await;
    let short = bench.folder("f-short").await;
    bench.fake.mailbox().remove_folder("f-short");
    bench.engine().open(Some(ListScope::Folder(short)));
    bench
        .until(|notice| matches!(notice, Notice::Folders(changes) if changes.removed == [short]))
        .await;
    bench.assert_same().await;
}

#[tokio::test]
async fn offline_waits_for_the_network_and_goes_on_by_itself() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 5);
    bench.network.send_replace(Connectivity::Offline);
    bench.start();
    let status = bench.status(|_| true).await;
    assert_eq!(status.activity, Activity::Offline { retry_at: None });
    bench.quiet().await;
    assert_eq!(bench.fake.mailbox().requests.len(), 0);
    bench.network.send_replace(Connectivity::Online);
    bench.up_to_date().await;
    bench.assert_same().await;

    bench.network.send_replace(Connectivity::Offline);
    let status = bench
        .status(|activity| matches!(activity, Activity::Offline { .. }))
        .await;
    assert!(status.synced_at.is_some(), "the last time is kept");
    bench.fake.mailbox().add_message("new", "f-inbox", 9);
    // The portal can be wrong: a refresh tries all the same.
    bench.engine().refresh();
    bench.up_to_date().await;
    bench.assert_same().await;
    // The network came back: what the user watches is checked at once.
    bench.fake.mailbox().add_message("newer", "f-inbox", 10);
    bench.network.send_replace(Connectivity::Online);
    bench
        .until(|notice| matches!(notice, Notice::Messages(_)))
        .await;
    bench.assert_same().await;
}

#[tokio::test]
async fn without_a_portal_the_engine_tries_again_by_itself() {
    let mut bench = Bench::new().await;
    *bench.tokens.problem.lock().unwrap() = Some(TokenProblem::Offline);
    bench.start();
    let status = bench
        .status(|activity| matches!(activity, Activity::Offline { .. }))
        .await;
    assert!(matches!(
        status.activity,
        Activity::Offline { retry_at: Some(_) }
    ));
    *bench.tokens.problem.lock().unwrap() = None;
    bench.up_to_date().await;
    bench.assert_same().await;
}

#[tokio::test]
async fn a_portal_that_goes_away_does_not_leave_the_engine_waiting() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.start();
    bench.status(|_| true).await;
    bench.network.send_replace(Connectivity::Unknown);
    bench.up_to_date().await;
}

#[tokio::test]
async fn a_request_on_a_dead_connection_is_sent_again_when_the_network_is_back() {
    let mut bench = Bench::new().await;
    bench.start();
    bench.up_to_date().await;
    bench.fake.mailbox().delay = Duration::from_secs(15);
    bench.engine().refresh();
    let begun = Instant::now();
    while bench.fake.mailbox().requests.len() < 8 {
        assert!(begun.elapsed() < PATIENCE, "nothing is asked");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    bench.fake.mailbox().delay = Duration::ZERO;
    let begun = Instant::now();
    bench.network.send_replace(Connectivity::Online);
    bench.up_to_date().await;
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_refused_sign_in_stops_the_engine_and_tells_the_claims() {
    let mut bench = Bench::new().await;
    bench.start();
    bench.up_to_date().await;
    let claims = "eyJhY2Nlc3NfdG9rZW4iOnt9fQ==";
    let challenge =
        format!("Bearer realm=\"\", error=\"insufficient_claims\", claims=\"{claims}\"");
    bench.fake.mailbox().fail(
        "/mailFolders/delta",
        1,
        error(401, "InvalidAuthenticationToken")
            .insert_header("WWW-Authenticate", challenge.as_str()),
    );
    bench.engine().refresh();
    let notice = bench
        .until(|notice| matches!(notice, Notice::SignInAgain { .. }))
        .await;
    assert_eq!(
        notice,
        Notice::SignInAgain {
            claims: Some(claims.to_owned())
        }
    );
    bench
        .status(|activity| *activity == Activity::NeedsSignIn)
        .await;
    // Nothing starts it again but a new engine.
    bench.fake.mailbox().requests.clear();
    bench.engine().refresh();
    bench.network.send_replace(Connectivity::Offline);
    bench.network.send_replace(Connectivity::Online);
    bench.quiet().await;
    assert_eq!(bench.fake.mailbox().requests.len(), 0);
    bench.stop().await;
    bench.start();
    bench.up_to_date().await;
}

#[tokio::test]
async fn a_token_refused_twice_needs_a_new_sign_in() {
    let mut bench = Bench::new().await;
    bench
        .fake
        .mailbox()
        .fail("", 1_000, error(401, "InvalidAuthenticationToken"));
    bench.start();
    let notice = bench
        .until(|notice| matches!(notice, Notice::SignInAgain { .. }))
        .await;
    assert_eq!(notice, Notice::SignInAgain { claims: None });
    assert_eq!(bench.fake.mailbox().requests.len(), 2);
}

#[tokio::test]
async fn an_account_that_cannot_be_read_says_why() {
    for (status, code, kind) in [
        (403, "ErrorAccessDenied", ProblemKind::AccessDenied),
        (507, "ErrorQuotaExceeded", ProblemKind::QuotaExceeded),
        (
            404,
            "MailboxNotEnabledForRESTAPI",
            ProblemKind::MailboxUnavailable,
        ),
    ] {
        let mut bench = Bench::new().await;
        bench
            .fake
            .mailbox()
            .fail("/mailFolders/delta", 100_000, error(status, code));
        bench.start();
        let found = bench.status(|activity| problem(activity).is_some()).await;
        let Activity::Problem {
            kind: found,
            details,
            retry_at,
        } = found.activity
        else {
            unreachable!()
        };
        assert_eq!(found, kind);
        assert!(retry_at.is_some());
        assert!(!details.contains("made-up"), "{details}");
        bench.fake.mailbox().heal();
        bench.up_to_date().await;
        bench.assert_same().await;
    }
}

#[tokio::test]
async fn a_locked_keyring_is_not_asked_again_until_the_user_wants_something() {
    let mut bench = Bench::new().await;
    *bench.tokens.problem.lock().unwrap() = Some(TokenProblem::KeyringLocked);
    bench.start();
    let status = bench.status(|activity| problem(activity).is_some()).await;
    assert!(matches!(
        status.activity,
        Activity::Problem {
            kind: ProblemKind::KeyringLocked,
            retry_at: None,
            ..
        }
    ));
    *bench.tokens.problem.lock().unwrap() = Some(TokenProblem::Other);
    bench.quiet().await;
    bench.engine().refresh();
    let status = bench
        .status(|activity| problem(activity) == Some(ProblemKind::Token))
        .await;
    assert!(matches!(
        status.activity,
        Activity::Problem {
            retry_at: Some(_),
            ..
        }
    ));
    *bench.tokens.problem.lock().unwrap() = None;
    bench.up_to_date().await;
}

#[tokio::test]
async fn one_accounts_trouble_is_not_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    let (sender, mut notices) = mpsc::unbounded_channel();
    let network = watch::Sender::new(Connectivity::Unknown);
    let mut accounts = Vec::new();
    for n in 1..=2 {
        let fake = FakeGraph::start().await;
        fake.mailbox().fill("f-inbox", 8);
        if n == 1 {
            let answer = error(429, "TooManyRequests").insert_header("Retry-After", "3600");
            fake.mailbox().fail("f-inbox/messages", 1, answer);
        }
        let id = account(&store, n).await;
        let engine = Engine::start(Parts {
            account: id,
            mailbox: GraphClient::new(fake.config(), Arc::new(FakeTokens::default()))
                .unwrap()
                .into(),
            store: store.clone(),
            network: network.subscribe(),
            notices: sender.clone(),
            opened: None,
            config: on_demand(),
        });
        accounts.push((id, fake, engine));
    }
    let healthy = accounts[1].0;
    tokio::time::timeout(PATIENCE, async {
        loop {
            let (id, notice) = notices.recv().await.unwrap();
            if let Notice::Status(status) = notice
                && status.activity == Activity::UpToDate
            {
                assert_eq!(id, healthy);
                break;
            }
        }
    })
    .await
    .unwrap();
    let mut stored = Vec::new();
    for (id, ..) in &accounts {
        let folders = store.folders(*id).await.unwrap();
        let inbox = folders
            .iter()
            .find(|folder| folder.server_id.as_str() == "f-inbox")
            .unwrap();
        stored.push(messages(&store, inbox.id).await.len());
    }
    assert_eq!(stored, [0, 8]);
    for (_, fake, engine) in accounts {
        engine.stop().await;
        drop(fake);
    }
}

/// "Come back in 0 seconds", or at a time that has passed, is no leave to ask in a loop.
#[tokio::test]
async fn a_wait_of_nothing_is_still_a_wait() {
    for (status, value) in [
        (429, "0"),
        (503, "0"),
        (429, "Wed, 21 Oct 2015 07:28:00 GMT"),
    ] {
        let mut bench = Bench::new().await;
        bench.config.backoff = Backoff {
            first: Duration::from_secs(30),
            longest: Duration::from_mins(15),
        };
        let answer = error(status, "TooManyRequests").insert_header("Retry-After", value);
        bench
            .fake
            .mailbox()
            .fail("f-inbox/messages", u32::MAX, answer);
        bench.start();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let asked = bench.fake.mailbox().asked("f-inbox/messages");
        assert!((1..=10).contains(&asked), "{status} {value}: {asked}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_round_that_never_ends_is_started_less_and_less_often() {
    let mut bench = Bench::new().await;
    bench.config.backoff = Backoff {
        first: Duration::from_millis(100),
        longest: Duration::from_secs(60),
    };
    bench.fake.mailbox().fill("f-inbox", 5);
    bench.start();
    bench.up_to_date().await;
    let link = format!(
        "{}me/mailFolders/f-inbox/messages/delta?$skiptoken=0-0",
        bench.fake.config().endpoint.base()
    );
    // The Inbox alone: each page is good, and leads to itself.
    let page = json!({"value": [], "@odata.nextLink": link});
    bench.fake.mailbox().requests.clear();
    bench.fake.mailbox().fail(
        "f-inbox/messages",
        u32::MAX,
        ResponseTemplate::new(200).set_body_json(page),
    );
    bench.engine().refresh();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let rounds = {
        let mailbox = bench.fake.mailbox();
        mailbox.asked("f-inbox/messages") - mailbox.asked("$skiptoken")
    };
    assert!((3..12).contains(&rounds), "{rounds} rounds began in 3 s");
    bench.fake.mailbox().heal();
    bench.stop().await;
}

/// One message the server cannot give does not keep the others of its folder out, and it is not
/// forgotten: not by a restart either.
#[tokio::test]
async fn a_message_that_cannot_be_read_is_left_for_later() {
    for (status, code) in [(500, "generalException"), (403, "ErrorAccessDenied")] {
        let mut bench = Bench::new().await;
        bench.start();
        bench.up_to_date().await;
        {
            let mut mailbox = bench.fake.mailbox();
            mailbox.page = 50;
            mailbox.bare_arrivals = true;
            mailbox.fail("/me/messages/bad", u32::MAX, error(status, code));
            mailbox.add_message("bad", "f-inbox", 1);
            mailbox.add_message("good-1", "f-inbox", 2);
            mailbox.add_message("good-2", "f-inbox", 3);
        }
        bench.engine().refresh();
        bench
            .until(|notice| matches!(notice, Notice::Messages(changes) if changes.added.len() == 2))
            .await;
        assert_eq!(bench.ids("f-inbox").await, ["good-2", "good-1"]);
        bench.up_to_date().await;
        bench.stop().await;

        bench.fake.mailbox().heal();
        bench.start();
        bench.up_to_date().await;
        for _ in 0..200 {
            if bench.ids("f-inbox").await.len() == 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            bench.refresh().await;
        }
        bench.assert_same().await;
        let asked = bench.fake.mailbox().asked("/me/messages/bad");
        bench.refresh().await;
        assert_eq!(
            bench.fake.mailbox().asked("/me/messages/bad"),
            asked,
            "once it is here, it is not fetched again"
        );
        bench.stop().await;
    }
}

/// The same for the folder list: one folder that cannot be read keeps no other out.
#[tokio::test]
async fn a_folder_that_cannot_be_read_is_left_for_later() {
    let mut bench = Bench::new().await;
    bench.start();
    bench.up_to_date().await;
    let base = bench.fake.config().endpoint.base().to_string();
    let half = json!({
        "value": [{"id": "f-bad", "displayName": "Bad"}, {"id": "f-inbox", "displayName": "Renamed"}],
        "@odata.deltaLink": format!("{base}me/mailFolders/delta?$deltatoken=1000"),
    });
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.add_folder("f-bad", "root");
        mailbox.change_folder("f-inbox", |folder| folder.name = "Renamed".to_owned());
        mailbox.fail(
            "mailFolders/f-bad?",
            u32::MAX,
            error(500, "generalException"),
        );
        mailbox.fail(
            "mailFolders/delta?$deltatoken",
            3,
            ResponseTemplate::new(200).set_body_json(half),
        );
    }
    bench.engine().refresh();
    bench
        .until(|notice| matches!(notice, Notice::Folders(changes) if changes.changed.len() == 1))
        .await;
    bench.up_to_date().await;
    bench.refresh().await;
    bench.assert_same().await;
    bench.stop().await;
}
