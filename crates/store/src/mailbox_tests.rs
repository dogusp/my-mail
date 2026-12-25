use std::collections::BTreeMap;
use std::num::NonZeroU16;

use my_mail_model::{
    Capabilities, ConfirmedFolders, DavOrigin, DavServer, DavServers, Encryption, MailServer,
    MailServers, Origin,
};
use rusqlite::Connection;

use super::*;
use crate::Store;
use crate::providers::tests::{mailbox, some_servers};
use crate::testing::path;

/// The tables of an account that stay.
const STAYS: [&str; 82] = [
    "account_addresses",
    "account_capabilities",
    "account_dav_hosts",
    "account_dav_servers",
    "account_permissions",
    "account_servers",
    "accounts",
    "action_steps",
    "collapsed_accounts",
    // `roles::forget` empties it.
    "confirmed_folders",
    "draft_answers",
    "draft_files",
    "drafts",
    "drafts_to_list",
    "entries_to_remove",
    // Stopped: what came in, and what could not.
    "export_files",
    "export_items",
    "export_losses",
    "export_shelves",
    "exports",
    "import_folders",
    "import_items",
    "import_losses",
    "import_made",
    "import_shelves",
    "import_targets",
    "import_there",
    "import_things",
    "imports",
    // What the user said to somebody by mail, whatever mailbox it came to; those on their way stay in the outbox.
    "meeting_replies",
    // On its way into a calendar, which stays.
    "meeting_takes",
    "offline_months",
    "outbox",
    "parcel_ids",
    "parcels",
    "picture_senders",
    "recent_event_searches",
    "recent_searches",
    // Those that run here; the ones of the old server go.
    "rule_steps",
    "rules",
    "signature_choices",
    "signatures",
    "sync_passes",
    // Only Microsoft and Google say it.
    "work_times",
    // The calendars are on a server of their own.
    "calendars",
    "calendar_windows",
    "events",
    "event_texts",
    "event_left_out",
    "occurrences",
    "handed_out",
    "item_changes",
    "change_own",
    "change_kept",
    "event_drafts",
    "event_files",
    "reminder_marks",
    "item_notices",
    "notice_mails",
    "event_index",
    "event_index_config",
    "event_index_data",
    "event_index_docsize",
    "event_index_idx",
    // And the contacts.
    "contact_accounts",
    "contact_places",
    "contacts",
    "contact_texts",
    "contact_addresses",
    "contact_groups",
    "contact_group_says",
    "group_members",
    "group_members_sought",
    "contacts_apart",
    "contact_deletions",
    "item_change_links",
    "contact_index",
    "contact_index_config",
    "contact_index_data",
    "contact_index_docsize",
    "contact_index_idx",
    // Whether it is on is for all accounts.
    "opened_text_rule",
];

/// Those that keep how to free space, not what is there.
const BOOKS: [&str; 3] = ["contents", "loose_contents", "space_freed"];

fn counts(connection: &Connection) -> BTreeMap<String, i64> {
    let names: Vec<String> = connection
        .prepare(
            "SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table' \
             AND name NOT LIKE 'sqlite_%'",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let count = connection
                .query_row(&format!("SELECT count(*) FROM {name}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (name, count)
        })
        .collect()
}

#[test]
fn every_table_is_emptied_or_named_as_one_that_stays() {
    let connection = crate::migration_tests::filled(crate::schema::MIGRATIONS.len());
    // The last change of the index emptied them, and the reader hasn't been at work yet.
    connection
        .execute_batch("INSERT OR IGNORE INTO search_prints SELECT id, zeroblob(32) FROM messages;")
        .unwrap();
    let before = counts(&connection);
    let accounts: Vec<String> = connection
        .prepare("SELECT id FROM accounts")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let db = Db::new(&connection, path());
    for account in accounts {
        leave(db, account.parse().unwrap(), &Losses::default(), true).unwrap();
    }
    let after = counts(&connection);
    let mut wrong = Vec::new();
    for (table, count) in &before {
        if BOOKS.contains(&table.as_str()) {
            continue;
        }
        let stays = STAYS.contains(&table.as_str());
        // One without a row proves nothing.
        let proven = if stays {
            // Some rows of these go: the other names, and files that were taken out of a draft.
            *count == 0 || after[table] > 0
        } else {
            *count > 0 && after[table] == 0
        };
        if !proven {
            wrong.push((table, count, after[table]));
        }
    }
    assert!(
        wrong.is_empty(),
        "decide in `mailbox.rs` whether these go with the mailbox: {wrong:?}"
    );
}

fn servers_at(host: &str, port: u16, login: &str) -> MailServers {
    let server = |host: &str, port: u16, encryption| {
        MailServer::new(host, NonZeroU16::new(port).unwrap(), encryption, login).unwrap()
    };
    MailServers::new(
        server(host, port, Encryption::Tls),
        server("smtp.example.com", 465, Encryption::Tls),
        Origin::Typed,
    )
}

/// An account at a mail server with mail, a cursor and what the user confirmed, and nothing that would be lost.
async fn bench(provider: &'static str) -> (tempfile::TempDir, Store, AccountId) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store
        .call(move |connection, _| Ok(mailbox(connection, 1, provider, "imap")))
        .await
        .unwrap();
    let is_other = store
        .set_servers(
            account,
            servers_at("imap.example.com", 993, "me"),
            DavServers::default(),
            false,
        )
        .await
        .unwrap();
    assert!(is_other.mail);
    sql(
        &store,
        format!(
            "INSERT INTO folders (id, account_id, server_id, name, role, unread_count, total_count, is_hidden, sync_mark) \
                VALUES (1, '{account}', 'in', 'Inbox', 'inbox', 0, 1, 0, 1);
             INSERT INTO messages (id, account_id, folder_id, server_id, conversation_id, subject, preview, \
                correspondent_key, subject_key, received_at, is_read, is_draft, flag, importance, has_attachments, \
                classification, size, sync_mark) \
                VALUES (1, '{account}', 1, 'm', 'c', '', '', '', '', 1, 0, 0, 0, 1, 0, 0, 9, 1);
             INSERT INTO message_sync (folder_id, cursor_kind, cursor, pass, pass_open) VALUES (1, 'done', 'c', 1, 0);
             INSERT INTO confirmed_folders VALUES ('{account}', 'archive', 'old');
             INSERT INTO account_addresses VALUES ('{account}', 'me@example.com'), ('{account}', 'alias@example.com');"
        ),
    )
    .await;
    (directory, store, account)
}

async fn sql(store: &Store, sql: String) {
    store
        .call(move |connection, _| {
            connection.execute_batch(&sql).unwrap();
            Ok(())
        })
        .await
        .unwrap();
}

async fn count(store: &Store, sql: &'static str) -> u32 {
    store
        .call(move |connection, path| Db::new(connection, path).count(sql, []))
        .await
        .unwrap()
}

#[tokio::test]
async fn the_same_mailbox_keeps_everything_and_another_starts_anew() {
    for provider in ["mail_server", "google"] {
        let (_directory, store, account) = bench(provider).await;
        let more = Capabilities {
            push: true,
            ..Capabilities::IMAP
        };
        // Another port, and other encryption and pins and outgoing server.
        for same in [
            servers_at("imap.example.com", 1993, "me"),
            some_servers("me", Origin::Dns),
        ] {
            store.set_capabilities(account, more).await.unwrap();
            let is_other = store
                .set_servers(account, same, DavServers::default(), false)
                .await
                .unwrap();
            assert!(!is_other.mail);
            assert_eq!(count(&store, "SELECT count(*) FROM messages").await, 1);
            assert_eq!(count(&store, "SELECT count(*) FROM message_sync").await, 1);
            let confirmed = store.confirmed_folders(account).await.unwrap();
            assert_ne!(confirmed, ConfirmedFolders::default());
        }
        for other in [
            servers_at("other.example.com", 993, "me"),
            servers_at("other.example.com", 993, "you"),
        ] {
            store.set_capabilities(account, more).await.unwrap();
            let is_other = store
                .set_servers(account, other.clone(), DavServers::default(), false)
                .await
                .unwrap();
            assert!(is_other.mail);
            assert_eq!(store.mail_servers(account).await.unwrap(), Some(other));
        }
        for sql in [
            "SELECT count(*) FROM folders",
            "SELECT count(*) FROM messages",
            "SELECT count(*) FROM message_sync",
        ] {
            assert_eq!(count(&store, sql).await, 0, "{sql}");
        }
        let can = store.capabilities(account).await.unwrap();
        assert_eq!(can, Capabilities::IMAP);
        assert_eq!(
            store.confirmed_folders(account).await.unwrap(),
            ConfirmedFolders::default()
        );
        assert_eq!(
            store.account_addresses(account).await.unwrap(),
            ["me@example.com"]
        );
    }
}

/// Servers that cannot be read say nothing about the mailbox, but who the account is does.
#[tokio::test]
async fn servers_nobody_can_read_are_put_right_without_losing_the_mail() {
    let (_directory, store, account) = bench("mail_server").await;
    sql(
        &store,
        "PRAGMA ignore_check_constraints = ON; UPDATE account_servers SET origin = 'x'; \
         PRAGMA ignore_check_constraints = OFF"
            .to_owned(),
    )
    .await;
    let same = servers_at("imap.example.com", 993, "me");
    let is_other = store
        .set_servers(account, same, DavServers::default(), false)
        .await
        .unwrap();
    assert!(!is_other.mail);
    assert_eq!(count(&store, "SELECT count(*) FROM messages").await, 1);
}

const DRAFTS: &str = "INSERT INTO drafts (id, account_id, server_key, fields, body, revision, saved_revision, server_id, asked, \
        changed_at, dropped) VALUES \
     (1, '{account}', 'k1', '{}', 'never saved', 1, 0, NULL, 0, 1, 0), \
     (2, '{account}', 'k2', '{}', 'saved', 2, 2, 's2', 1, 1, 0), \
     (3, '{account}', 'k3', '{}', 'asked', 1, 0, NULL, 1, 1, 0);";

#[tokio::test]
async fn drafts_and_the_outbox_stay_and_are_of_this_computer() {
    let (_directory, store, account) = bench("mail_server").await;
    let outbox = |draft: u8, state: &str| {
        format!(
            "INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at, agreed_account) \
             VALUES ({draft}, '{state}', 0, 0, 0, 1, '{account}');"
        )
    };
    let all = DRAFTS.replace("{account}", &account.to_string())
        + &outbox(1, "held:5")
        + &outbox(2, "queued:sign_in")
        + &outbox(3, "failed:refused")
        + "INSERT INTO signatures (id, name, html, position) VALUES (1, 'S', '', 0);"
        + &format!("INSERT INTO signature_choices VALUES ('{account}', 1, NULL);");
    sql(&store, all).await;
    let other = servers_at("other.example.com", 993, "me");
    // None of them left, so nothing is lost.
    store
        .set_servers(account, other, DavServers::default(), false)
        .await
        .unwrap();
    let drafts = store.drafts().await.unwrap();
    assert_eq!(drafts.len(), 3);
    for draft in &drafts {
        assert!(draft.server.is_none(), "{draft:?}");
        assert!(draft.outbox.is_some());
        let (_, body) = store.whole_draft(draft.id).await.unwrap().unwrap();
        assert_ne!(body, "");
    }
    let mut keys: Vec<&str> = drafts.iter().map(|draft| draft.key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 3);
    assert!(keys.contains(&"k1"), "it was never at a server");
    assert!(!keys.contains(&"k2") && !keys.contains(&"k3"));
    assert_eq!(
        count(
            &store,
            "SELECT count(*) FROM drafts WHERE saved_revision = 0 AND asked = 0"
        )
        .await,
        3
    );
    assert_eq!(
        count(
            &store,
            "SELECT count(*) FROM signature_choices WHERE for_new = 1"
        )
        .await,
        1
    );
}

/// What was done with the account, and what of it is lost with its mailbox.
fn cases_of_losses() -> Vec<(String, Losses)> {
    let changed = "INSERT INTO action_steps (id, kind) VALUES (1, '{}');
        INSERT INTO message_shadows (message_id, folder_id, is_read, flag, classification, categories) \
            VALUES (1, 1, 0, 0, 0, '[]');
        INSERT INTO message_changes VALUES (1, 0, 1, '1');";
    let snoozed = "INSERT INTO snoozed_folders VALUES ('{account}', 1);
        INSERT INTO snoozes (account_id, server_id, until) VALUES ('{account}', 'm', 9);";
    let thrown_away = format!("{DRAFTS} UPDATE drafts SET dropped = 1;");
    let file = |origin: &str, more: &str| {
        format!(
            "{DRAFTS} INSERT INTO draft_files (draft_id, name, media_type, size, server_id, stored, dropped, \
                origin_account, origin_message, origin_attachment) VALUES (2, 'a', '', 1, {more}, {origin});"
        )
    };
    let from_here = "'{account}', 'm', 'a'";
    let elsewhere = "'00000000-0000-4000-8000-000000000099', 'm', 'a'";
    let nowhere = "NULL, NULL, NULL";
    let outbox = |state: &str, unanswered: u8| {
        format!(
            "{DRAFTS} INSERT INTO outbox (draft_id, state, attempts, counted, uploads, queued_at, unanswered, agreed_account) \
             VALUES (2, '{state}', 1, 0, 0, 1, {unanswered}, '{{account}}');"
        )
    };
    let of = |changes, maybe_sent, snoozed, files| Losses {
        changes,
        maybe_sent,
        snoozed,
        files,
        ..Losses::default()
    };
    let favourite = "INSERT INTO favourite_folders VALUES (1, 0);";
    let collapsed = "INSERT INTO collapsed_folders VALUES (1);";
    let pane = |favourites, collapsed| Losses {
        favourites,
        collapsed,
        ..Losses::default()
    };
    vec![
        (changed.to_owned(), of(1, 0, 0, 0)),
        (thrown_away, of(2, 0, 0, 0)),
        (outbox("sending:1", 0), of(0, 1, 0, 0)),
        (outbox("unknown:2", 0), of(0, 1, 0, 0)),
        (outbox("from a newer one", 0), of(0, 1, 0, 0)),
        (outbox("queued", 1), of(0, 1, 0, 0)),
        (outbox("failed:refused", 1), of(0, 1, 0, 0)),
        (outbox("sent", 1), of(0, 0, 0, 0)),
        (outbox("taken_back", 0), of(0, 0, 0, 0)),
        (snoozed.to_owned(), of(0, 0, 1, 0)),
        (favourite.to_owned(), pane(1, 0)),
        (format!("{favourite} {collapsed}"), pane(1, 1)),
        (collapsed.to_owned(), pane(0, 1)),
        (file(nowhere, "'f', NULL, 0"), of(0, 0, 0, 1)),
        (file(from_here, "NULL, NULL, 0"), of(0, 0, 0, 1)),
        (file(elsewhere, "'f', NULL, 0"), of(0, 0, 0, 0)),
        (file(nowhere, "'f', NULL, 1"), of(0, 0, 0, 0)),
        (file(nowhere, "'f', 'copy', 0"), of(0, 0, 0, 0)),
    ]
}

#[tokio::test]
async fn what_would_be_lost_is_told_and_nothing_changes_until_somebody_says_so() {
    for (what, lost) in cases_of_losses() {
        let (_directory, store, account) = bench("mail_server").await;
        sql(&store, what.replace("{account}", &account.to_string())).await;
        let other = servers_at("other.example.com", 993, "me");
        let dav = DavServers {
            calendars: Some(
                DavServer::new("https://example.com/", "me", DavOrigin::Typed).unwrap(),
            ),
            contacts: None,
        };
        // The same mailbox asks nothing.
        let same = servers_at("imap.example.com", 1993, "me");
        store
            .set_servers(account, same.clone(), DavServers::default(), false)
            .await
            .unwrap();
        let drafts = store.drafts().await.unwrap();
        assert_eq!(
            drafts.len(),
            if what.contains("INTO drafts") { 3 } else { 0 }
        );
        let anyway = lost.has_to_be_asked();
        if anyway {
            let error = store
                .set_servers(account, other.clone(), dav.clone(), false)
                .await;
            assert!(
                matches!(&error, Err(StoreError::MailboxNotDone { id, losses }) if *id == account && *losses == lost),
                "{what}: {error:?}"
            );
            assert_eq!(store.mail_servers(account).await.unwrap(), Some(same));
            assert_eq!(
                store.dav_servers(account).await.unwrap(),
                DavServers::default()
            );
            assert_eq!(store.drafts().await.unwrap(), drafts);
            assert_eq!(count(&store, "SELECT count(*) FROM messages").await, 1);
        }
        let is_other = store
            .set_servers(account, other.clone(), dav.clone(), anyway)
            .await
            .unwrap();
        assert!(is_other.mail && is_other.calendars, "{what}");
        assert_eq!(store.mail_servers(account).await.unwrap(), Some(other));
        assert_eq!(count(&store, "SELECT count(*) FROM messages").await, 0);
        // The drafts are all there, and what may have left is still told as such.
        let now = store.drafts().await.unwrap();
        assert_eq!(now.len(), drafts.len(), "{what}");
        for (now, before) in now.iter().zip(&drafts) {
            assert_eq!(now.outbox, before.outbox, "{what}");
            assert_eq!(now.dropped, before.dropped);
        }
    }
}
