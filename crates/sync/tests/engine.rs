//! The engine against a fake mailbox and a real store: first sync, changes, moves, removals,
//! half updates, starting over, order, stopping and going on.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::Bench;
use my_mail_model::{FolderRole, ListFilter, ListScope, ListView};
use my_mail_store::WindowStart;
use my_mail_sync::{Activity, FirstLoad, Notice};
use serde_json::json;
use wiremock::ResponseTemplate;

fn is_messages(notice: &Notice) -> bool {
    matches!(notice, Notice::Messages(_))
}

#[tokio::test]
async fn the_first_sync_stores_the_folders_and_every_message() {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.fill("f-inbox", 10);
        mailbox.fill("f-sent", 4);
        mailbox.add_folder("f-work", "f-inbox");
        mailbox.fill("f-work", 2);
        mailbox.add_folder("f-hidden", "root");
        mailbox.change_folder("f-hidden", |folder| folder.hidden = true);
        mailbox.add_folder("f-under", "f-hidden");
        mailbox.fill("f-under", 2);
        mailbox.add_folder("f-search", "root");
        mailbox.change_folder("f-search", |folder| folder.search = true);
    }
    bench.start();
    let first = bench.status(|_| true).await;
    assert_eq!(first.activity, Activity::Syncing);
    assert_eq!(first.synced_at, None);
    assert_eq!(first.first_load, Some(FirstLoad::default()));
    let done = bench.up_to_date().await;
    assert_eq!(done.first_load, None);
    assert!(done.synced_at.is_some());
    bench.assert_same().await;
    assert_eq!(
        bench.messages("f-under").await,
        [],
        "hidden mail is not read"
    );
    // Nothing is asked twice, and the hidden and search folders are not read.
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.asked("f-hidden"), 0);
    assert_eq!(mailbox.asked("f-under"), 0);
    assert_eq!(mailbox.asked("f-search"), 0);
    assert_eq!(mailbox.asked("f-inbox/messages"), 4);
    assert_eq!(mailbox.asked("mailFolders/inbox?"), 1);
}

#[tokio::test]
async fn the_first_load_tells_how_far_it_is() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 7);
    bench.start();
    bench.up_to_date().await;
    let loads: Vec<FirstLoad> = bench
        .heard
        .iter()
        .filter_map(|notice| match notice {
            Notice::Status(status) => status.first_load,
            _ => None,
        })
        .collect();
    let inbox: Vec<u32> = loads.iter().map(|load| load.messages_done).collect();
    assert!(inbox.is_sorted(), "{inbox:?}");
    assert!(
        inbox.contains(&3) && inbox.contains(&6) && inbox.contains(&7),
        "{inbox:?}"
    );
    for load in &loads[1..] {
        assert_eq!((load.folders, load.messages), (6, 7));
    }
    assert_eq!(loads.last().unwrap().folders_done, 5);
}

#[tokio::test]
async fn later_rounds_bring_only_what_changed() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 5);
    bench.start();
    bench.up_to_date().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.requests.clear();
        mailbox.partial = true;
        mailbox.add_message("new", "f-inbox", 99);
        mailbox.read("f-inbox-0001", true);
        mailbox.flag("f-inbox-0002", true);
        mailbox.rename("f-inbox-0002", "Another subject");
        mailbox.delete("f-inbox-0003");
    }
    bench.heard.clear();
    bench.refresh().await;
    bench.assert_same().await;
    let changes = bench.heard.iter().find_map(|notice| match notice {
        Notice::Messages(changes) if !changes.added.is_empty() => Some(changes.clone()),
        _ => None,
    });
    let changes = changes.unwrap();
    assert_eq!(changes.folders, [bench.folder("f-inbox").await]);
    assert_eq!((changes.added.len(), changes.changed.len()), (1, 2));
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.asked("$select"), 0, "no round began from nothing");
    assert_eq!(
        mailbox.asked("/me/messages/"),
        0,
        "known messages are not fetched"
    );
}

#[tokio::test]
async fn a_message_moves_whichever_folder_is_read_first() {
    // The Inbox is read before the Archive: "out" is removed and then arrives, "in" arrives
    // before its removal is read.
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.add_message("out", "f-inbox", 1);
        mailbox.add_message("in", "f-archive", 2);
        mailbox.partial = true;
        mailbox.bare_arrivals = true;
    }
    bench.start();
    bench.up_to_date().await;
    let arrived = bench.messages("f-archive").await[0].id;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.move_message("out", "f-archive");
        mailbox.move_message("in", "f-inbox");
    }
    bench.refresh().await;
    bench.assert_same().await;
    let inbox = bench.messages("f-inbox").await;
    assert_eq!(inbox[0].id, arrived, "a message that moved keeps its id");
    for id in ["out", "in"] {
        let asked = bench.fake.mailbox().asked(&format!("/me/messages/{id}"));
        assert_eq!(
            asked, 1,
            "half of a message new to the folder is not enough"
        );
    }
    let moved = bench.heard.iter().any(
        |notice| matches!(notice, Notice::Messages(changes) if !changes.moved_from.is_empty()),
    );
    assert!(moved);
}

/// Found by the property test in `history.rs`: the folder it left only says that it left, so what
/// changed in it there is known from the whole message alone.
#[tokio::test]
async fn a_change_made_before_a_move_is_not_lost() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().add_message("m", "f-archive", 1);
    bench.start();
    bench.up_to_date().await;
    bench.fake.mailbox().rename("m", "Another subject");
    // The Inbox's last round is newer than the change, so its next one does not speak of it.
    let link = format!(
        "{}me/mailFolders/f-inbox/messages/delta?$deltatoken=99",
        bench.fake.config().endpoint.base()
    );
    let news = json!({"value": [{"id": "m", "isRead": false}], "@odata.deltaLink": link});
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.move_message("m", "f-inbox");
        mailbox.fail(
            "f-inbox/messages/delta",
            1,
            ResponseTemplate::new(200).set_body_json(news),
        );
    }
    bench.refresh().await;
    bench.assert_same().await;
    let inbox = bench.messages("f-inbox").await;
    assert_eq!(inbox[0].subject.as_str(), "Another subject");
}

/// A page may speak of a message twice. This one is in the Archive, and the Inbox still speaks of
/// it: it has to stay where it is, also when the Inbox says that it left.
#[tokio::test]
async fn repeated_updates_take_no_message_out_of_its_folder() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().add_message("m", "f-archive", 1);
    bench.start();
    bench.up_to_date().await;
    let link = format!(
        "{}me/mailFolders/f-inbox/messages/delta?$deltatoken=1000",
        bench.fake.config().endpoint.base()
    );
    for news in [
        json!([{"id": "m", "isRead": true}, {"id": "m", "isRead": false}]),
        json!([{"id": "m", "@removed": {"reason": "changed"}}]),
    ] {
        let page = json!({"value": news, "@odata.deltaLink": link});
        bench.fake.mailbox().fail(
            "f-inbox/messages/delta",
            1,
            ResponseTemplate::new(200).set_body_json(page),
        );
        bench.refresh().await;
        bench.assert_same().await;
    }
}

#[tokio::test]
async fn half_a_message_is_never_stored() {
    let mut bench = Bench::new().await;
    bench.start();
    bench.up_to_date().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.bare_arrivals = true;
        mailbox.add_message("whole", "f-inbox", 1);
        mailbox.add_message("gone", "f-inbox", 2);
        mailbox.add_message("elsewhere", "f-inbox", 3);
        // One is gone when it is fetched, and one is somewhere else by then.
        mailbox.fail(
            "/me/messages/gone",
            1,
            common::fake::error(404, "ErrorItemNotFound"),
        );
        let moved = json!({
            "id": "elsewhere", "subject": "x", "parentFolderId": "f-archive", "isRead": false
        });
        mailbox.fail(
            "/me/messages/elsewhere",
            1,
            ResponseTemplate::new(200).set_body_json(moved),
        );
    }
    bench.refresh().await;
    let inbox = bench.messages("f-inbox").await;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].subject.as_str(), "Subject whole");
}

#[tokio::test]
async fn a_message_said_to_be_elsewhere_is_not_kept_here() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().add_message("m", "f-inbox", 1);
    bench.start();
    bench.up_to_date().await;
    let moved = json!({"value": [
        {"id": "m", "isRead": true, "parentFolderId": "f-archive"},
        {"id": "unknown", "isRead": true, "parentFolderId": "f-archive"}
    ], "@odata.deltaLink": format!("{}me/mailFolders/f-inbox/messages/delta?$deltatoken=1",
        bench.fake.config().endpoint.base())});
    bench.fake.mailbox().fail(
        "f-inbox/messages/delta",
        1,
        ResponseTemplate::new(200).set_body_json(moved),
    );
    bench.refresh().await;
    assert_eq!(bench.ids("f-inbox").await, [""; 0]);
    assert_eq!(bench.fake.mailbox().asked("/me/messages/"), 0);
}

#[tokio::test]
async fn folders_change_come_and_go() {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.remove_folder("f-archive");
        mailbox.add_folder("f-a", "root");
        mailbox.add_folder("f-b", "f-a");
        mailbox.add_folder("f-c", "f-b");
        mailbox.fill("f-c", 2);
        mailbox.fill("f-b", 2);
    }
    bench.start();
    bench.up_to_date().await;
    bench.assert_same().await;
    let kept = bench.folder("f-c").await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.requests.clear();
        mailbox.change_folder("f-c", |folder| "root".clone_into(&mut folder.parent));
        mailbox.change_folder("f-c", |folder| "Renamed".clone_into(&mut folder.name));
        // What was under it is not reported.
        mailbox.remove_folder("f-a");
        // The mailbox gets its Archive only now: its role is asked for then.
        mailbox.add_folder("f-archive", "root");
        mailbox.change_folder("f-archive", |folder| "Archive".clone_into(&mut folder.name));
    }
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.folder("f-c").await, kept);
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.asked("mailFolders/archive?"), 1);
    assert_eq!(
        mailbox.asked("mailFolders/inbox?"),
        0,
        "known roles are kept"
    );
}

#[tokio::test]
async fn half_a_folder_is_merged_or_fetched() {
    let mut bench = Bench::new().await;
    bench.start();
    bench.up_to_date().await;
    bench.fake.mailbox().add_folder("f-new", "f-inbox");
    let link = format!(
        "{}me/mailFolders/delta?$deltatoken=99",
        bench.fake.config().endpoint.base()
    );
    let half = json!({"value": [
        {"id": "f-sent", "displayName": "Renamed"},
        {"id": "f-new", "unreadItemCount": 0},
        {"id": "f-gone", "unreadItemCount": 0}
    ], "@odata.deltaLink": link});
    bench.fake.mailbox().fail(
        "/mailFolders/delta",
        1,
        ResponseTemplate::new(200).set_body_json(half),
    );
    bench.refresh().await;
    let folders = bench.folders().await;
    assert_eq!(folders["f-sent"].name.as_str(), "Renamed");
    assert_eq!(folders["f-sent"].role, common::role("f-sent"));
    assert_eq!(folders["f-sent"].parent.as_ref().unwrap().as_str(), "root");
    assert_eq!(folders["f-new"].name.as_str(), "Folder f-new");
    assert!(!folders.contains_key("f-gone"));
}

#[tokio::test]
async fn an_expired_round_starts_over_and_keeps_what_is_stored_meanwhile() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 7);
    bench.start();
    bench.up_to_date().await;
    let before = bench.messages("f-inbox").await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.expire(Some("f-inbox"));
        mailbox.expire(None);
        mailbox.delete("f-inbox-0000");
        mailbox.add_message("later", "f-inbox", 50);
        // Slow enough to look at the store between two pages.
        mailbox.delay = Duration::from_millis(20);
    }
    bench.heard.clear();
    bench.engine().refresh();
    // The first page of the new pass is in: everything stored before is still there.
    bench.until(is_messages).await;
    let middle = bench.ids("f-inbox").await;
    assert_eq!(middle.len(), before.len() + 1);
    bench.up_to_date().await;
    bench.assert_same().await;
    let after = bench.messages("f-inbox").await;
    assert_eq!(after[1].id, before[0].id, "messages keep their ids");
    let completed = bench.heard.iter().any(|notice| {
        matches!(notice, Notice::Messages(changes) if changes.completed && changes.removed.len() == 1)
    });
    assert!(completed);
    // What a pass started over finds may be old mail; what comes in after it is new.
    let passes = |heard: &[Notice]| -> Vec<bool> {
        heard
            .iter()
            .filter_map(|notice| match notice {
                Notice::Messages(changes) => Some(changes.in_full_pass),
                _ => None,
            })
            .collect()
    };
    assert!(passes(&bench.heard).iter().all(|full| *full));
    bench.fake.mailbox().add_message("new", "f-inbox", 60);
    bench.heard.clear();
    bench.engine().refresh();
    bench.until(is_messages).await;
    assert_eq!(passes(&bench.heard), [false]);
}

#[tokio::test]
async fn a_server_that_never_accepts_its_own_links_is_asked_less_and_less() {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.fill("f-inbox", 4);
        mailbox.fill("f-sent", 2);
        mailbox.fail(
            "f-inbox/messages/delta?$skiptoken",
            1_000,
            common::fake::error(410, "syncStateNotFound"),
        );
    }
    bench.start();
    // The other folders are read in the meantime.
    let sent = loop {
        if let Notice::Messages(changes) = bench.notice().await
            && changes.completed
        {
            break changes.folders[0];
        }
    };
    assert_ne!(sent, bench.folder("f-inbox").await);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let asked = bench.fake.mailbox().asked("f-inbox/messages");
    assert!(asked < 30, "{asked} requests in less than half a second");
    assert_eq!(
        bench.ids("f-inbox").await.len(),
        3,
        "what was read is there"
    );
    bench.fake.mailbox().heal();
    bench.up_to_date().await;
    bench.assert_same().await;
}

#[tokio::test]
async fn a_round_that_does_not_end_is_given_up() {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.fill("f-inbox", 5);
    }
    bench.start();
    bench.up_to_date().await;
    bench.fake.mailbox().endless = true;
    bench.engine().refresh();
    // The folder list does not end either.
    let status = bench
        .status(|activity| matches!(activity, Activity::Problem { .. }))
        .await;
    let Activity::Problem { details, .. } = status.activity else {
        unreachable!()
    };
    assert_ne!(details, "");
    bench.fake.mailbox().endless = false;
    bench.up_to_date().await;
    bench.assert_same().await;
}

#[tokio::test]
async fn the_inbox_comes_first_and_an_opened_folder_jumps_the_queue() {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.fill("f-inbox", 60);
        mailbox.fill("f-sent", 30);
        mailbox.add_folder("f-zoo", "root");
        mailbox.fill("f-zoo", 9);
        mailbox.delay = Duration::from_millis(10);
    }
    bench.start();
    bench.until(is_messages).await;
    let zoo = bench.folder("f-zoo").await;
    bench.engine().open(Some(ListScope::Folder(zoo)));
    bench
        .until(|notice| {
            matches!(notice, Notice::Messages(changes) if changes.folders == [zoo] && changes.completed)
        })
        .await;
    {
        let mailbox = bench.fake.mailbox();
        let inbox = mailbox.asked("f-inbox/messages");
        assert!(
            inbox < 8,
            "{inbox} pages of the Inbox came before the opened folder"
        );
        assert_eq!(mailbox.asked("f-sent/messages"), 0);
        let first = mailbox
            .requests
            .iter()
            .find(|(_, request)| request.contains("/messages/delta"));
        assert!(first.unwrap().1.contains("f-inbox"));
    }
    bench.up_to_date().await;
    let mailbox = bench.fake.mailbox();
    let position = |part: &str, last: bool| {
        let mut at = mailbox
            .requests
            .iter()
            .enumerate()
            .filter(|(_, (_, request))| request.contains(part))
            .map(|(index, _)| index);
        if last { at.next_back() } else { at.next() }.unwrap()
    };
    // The opened folder is checked again whenever it is due, which here is never.
    assert!(position("f-inbox/messages", true) < position("f-sent/messages", false));
}

#[tokio::test]
async fn a_stopped_engine_goes_on_where_it_was() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 30);
    bench.fake.mailbox().delay = Duration::from_millis(10);
    bench.start();
    bench.until(is_messages).await;
    bench.until(is_messages).await;
    bench.stop().await;
    let stored = bench.ids("f-inbox").await.len();
    assert!((6..30).contains(&stored), "{stored}");
    let asked = bench.fake.mailbox().asked("f-inbox/messages");

    // The next run, over the database as it was closed.
    bench.store.clone().close().await.unwrap();
    bench.store = my_mail_store::Store::open(bench.dir.path()).await.unwrap();
    bench.fake.mailbox().requests.clear();
    bench.start();
    let status = bench.status(|_| true).await;
    let load = status.first_load.unwrap();
    assert_eq!(usize::try_from(load.messages_done).unwrap(), stored);
    assert_eq!(load.messages, 30);
    bench.up_to_date().await;
    bench.assert_same().await;
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.asked("f-inbox/messages/delta?$select"), 0);
    assert_eq!(mailbox.asked("mailFolders/inbox?"), 0, "the roles are kept");
    // Ten pages in all; the one in flight at the stop is asked for again.
    assert!(asked + mailbox.asked("f-inbox/messages") <= 11);
}

#[tokio::test]
async fn stopping_does_not_wait_for_the_server() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().delay = Duration::from_secs(10);
    bench.start();
    bench.status(|_| true).await;
    tokio::time::timeout(Duration::from_secs(2), bench.stop())
        .await
        .expect("stopped at once");
}

#[tokio::test]
async fn an_engine_ends_when_its_store_is_closed_or_its_account_is_gone() {
    for gone in [true, false] {
        let mut bench = Bench::new().await;
        bench.start();
        bench.up_to_date().await;
        if gone {
            bench.store.remove_account(bench.account).await.unwrap();
        } else {
            bench.store.clone().close().await.unwrap();
        }
        bench.engine().refresh();
        bench
            .status(|activity| *activity == Activity::Syncing)
            .await;
        // It is over: whatever it is asked, it asks the server nothing more.
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.fake.mailbox().requests.clear();
        bench.engine().refresh();
        bench.quiet().await;
        assert_eq!(bench.fake.mailbox().requests.len(), 0);
        bench.stop().await;
    }
}

#[tokio::test]
async fn regular_checks_stay_quiet_and_find_new_mail() {
    let mut bench = Bench::new().await;
    bench.config.watched_every = Duration::from_millis(30);
    bench.config.folders_every = Duration::from_millis(50);
    bench.start();
    bench.up_to_date().await;
    bench.fake.mailbox().add_message("new", "f-inbox", 1);
    // Another folder is not watched, but the folder list shows that its counts moved.
    bench.fake.mailbox().add_message("filed", "f-archive", 1);
    let mut found = Vec::new();
    while found.len() < 2 {
        match bench.notice().await {
            Notice::Messages(changes) => found.extend(changes.folders),
            Notice::Status(status) => assert_eq!(status.activity, Activity::UpToDate),
            _ => {}
        }
    }
    found.sort_unstable();
    let mut expected = [
        bench.folder("f-inbox").await,
        bench.folder("f-archive").await,
    ];
    expected.sort_unstable();
    assert_eq!(found, expected);
}

#[tokio::test]
async fn the_to_me_filter_knows_the_accounts_other_addresses() {
    let mut bench = Bench::new().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.addresses = json!({
            "mail": "me1@example.com",
            "proxyAddresses": ["SMTP:me1@example.com", "smtp:alias@example.com", "smtp:not an address"]
        });
        mailbox.add_message("mine", "f-inbox", 1);
        mailbox.add_message("not-mine", "f-inbox", 2);
        mailbox.messages.get_mut("mine").unwrap().to = "Alias@example.com".to_owned();
        mailbox.messages.get_mut("not-mine").unwrap().to = "list@example.com".to_owned();
    }
    bench.start();
    bench.up_to_date().await;
    assert!(bench.heard.contains(&Notice::Addresses));
    let mut view = ListView::new(ListScope::Folder(bench.folder("f-inbox").await));
    view.filter = ListFilter::ToMe;
    let window = bench
        .store
        .list_window(view, WindowStart::Offset(0), 10)
        .await
        .unwrap();
    let ids: Vec<&str> = window
        .rows
        .iter()
        .map(|row| row.message.server_id.as_str())
        .collect();
    assert_eq!(ids, ["mine"]);
    assert_eq!(bench.fake.mailbox().asked("proxyAddresses"), 1);
}

/// A draft was saved past the engine. The server's list of changes has it only later.
#[tokio::test]
async fn what_was_saved_elsewhere_shows_even_when_the_changes_lag() {
    let mut bench = Bench::new().await;
    bench.config.after_write = [Duration::from_secs(1), Duration::from_secs(2)];
    bench.start();
    bench.up_to_date().await;
    let asked = bench.fake.mailbox().requests.len();
    bench.engine().wrote(&[FolderRole::Drafts]);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while bench.fake.mailbox().requests.len() == asked {
        assert!(std::time::Instant::now() < deadline, "it looks at once");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(bench.ids("f-drafts").await, [] as [String; 0]);
    bench.fake.mailbox().add_message("late", "f-drafts", 7);
    bench
        .until(|notice| matches!(notice, Notice::Messages(changes) if changes.added.len() == 1))
        .await;
    assert_eq!(bench.ids("f-drafts").await, ["late"]);
}
