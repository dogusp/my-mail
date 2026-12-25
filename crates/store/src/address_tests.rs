//! One address, written as it is read and as it is sent, in rows of today and of before 2026-12-25; and one that only looks like it.

use my_mail_model::{
    AccountId, ClaimedAddress, Classification, ConversationKey, ConversationPlace, DisplayName,
    FolderRole, ListFilter, ListScope, ListView, Mailbox, RemoteMessage, Timestamp,
};

use crate::actions::organise::{self, SenderResult};
use crate::actions::pace::Turn;
use crate::db::Db;
use crate::list::{self, WindowStart};
use crate::testing::{
    add_folders, add_messages, database, in_conversation, new_account, path, remote_folder,
    remote_message,
};
use crate::{Store, StoreError, accounts};

const READ: &str = "Me@M\u{fc}nchen.example";
const SENT: &str = "me@xn--mnchen-3ya.example";
const CAPITALS: &str = "ME@M\u{dc}NCHEN.example";
const LOOKS: &str = "me@munchen.example";

/// Every table as an older my-mail wrote it.
const BEFORE: &str = "UPDATE recipients SET address_key = lower(address);
     UPDATE sender_rules SET address_key = lower(address);
     UPDATE contact_addresses SET address_key = lower(address);
     UPDATE account_addresses SET address_key = (SELECT lower(address) FROM accounts WHERE id = account_id);";

fn who(address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new("Somebody"),
        address: ClaimedAddress::new(address),
    }
}

fn mail(id: &str, from: &str, to: &str) -> RemoteMessage {
    RemoteMessage {
        from: Some(who(from)),
        to: vec![who(to)],
        ..in_conversation(remote_message(id, 5), "c")
    }
}

fn new(address: &str) -> my_mail_model::NewAccount {
    my_mail_model::NewAccount {
        address: address.parse().unwrap(),
        ..new_account(1)
    }
}

/// A store with an account at `address`, and mail in its Inbox and in Sent.
async fn store(
    address: &'static str,
    inbox: Vec<RemoteMessage>,
    sent: Vec<RemoteMessage>,
) -> (tempfile::TempDir, Store, AccountId) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let account = store.add_account(new(address)).await.unwrap().id;
    store
        .call(move |connection, _| {
            let folders = vec![
                remote_folder("inbox", FolderRole::Inbox),
                remote_folder("sent", FolderRole::SentItems),
            ];
            let ids = add_folders(connection, account, folders);
            add_messages(connection, ids[0], inbox);
            add_messages(connection, ids[1], sent);
            Ok(())
        })
        .await
        .unwrap();
    (root, store, account)
}

async fn before(store: &Store) {
    store
        .call(|connection, _| {
            connection.execute_batch(BEFORE).unwrap();
            Ok(())
        })
        .await
        .unwrap();
}

#[test]
fn mail_to_and_from_ones_own_address_is_known_by_it() {
    for (own, other) in [(READ, SENT), (SENT, READ), (READ, CAPITALS)] {
        for old in ["none", "recipients", "account_addresses", "both"] {
            let mut connection = database();
            let account =
                accounts::add(&mut connection, path(), new(own), Timestamp::now(), false).unwrap();
            let folder = remote_folder("inbox", FolderRole::Inbox);
            let inbox = add_folders(&mut connection, account.id, vec![folder])[0];
            let messages = vec![
                mail("to-me", "ann@example.com", other),
                mail("from-me", other, "ann@example.com"),
                mail("looks", LOOKS, LOOKS),
            ];
            add_messages(&mut connection, inbox, messages);
            for (table, sql) in [
                ("recipients", BEFORE.lines().next().unwrap()),
                ("account_addresses", BEFORE.lines().last().unwrap()),
            ] {
                if old == table || old == "both" {
                    connection.execute_batch(sql).unwrap();
                }
            }
            let mut view = ListView::new(ListScope::Folder(inbox));
            view.filter = ListFilter::ToMe;
            let top = WindowStart::Offset(0);
            let window = list::window(&mut connection, path(), &view, &top, 9).unwrap();
            let shown = window.rows.iter().map(|row| row.message.server_id.as_str());
            assert_eq!(shown.collect::<Vec<_>>(), ["to-me"], "{own} {other} {old}");

            view.filter = ListFilter::All;
            let key = ConversationKey {
                place: ConversationPlace::Folder(inbox),
                conversation: "c".parse().unwrap(),
            };
            let window =
                list::conversation_window(&mut connection, path(), &view, &key, &top, 9).unwrap();
            let own_ones = window.rows.iter().filter(|row| row.own);
            let own_ones = own_ones.map(|row| row.message.server_id.as_str());
            assert_eq!(
                own_ones.collect::<Vec<_>>(),
                ["from-me"],
                "{own} {other} {old}"
            );
        }
    }
}

#[tokio::test]
async fn pictures_allowed_for_an_address_are_allowed_however_it_is_written() {
    let (_root, store, account) = store(
        "user1@example.com",
        vec![
            mail("read", READ, "a@example.com"),
            mail("sent", SENT, "a@example.com"),
            mail("looks", LOOKS, "a@example.com"),
        ],
        vec![],
    )
    .await;
    let messages: Vec<my_mail_model::MessageId> = store
        .step(|db| {
            db.all(
                "SELECT id FROM messages ORDER BY server_id DESC",
                [],
                |row| Ok(my_mail_model::MessageId::from_raw(row.get(0)?).unwrap()),
            )
        })
        .await
        .unwrap();
    let allowed = async || {
        let mut all = Vec::new();
        for id in &messages {
            let read = store.message_to_read(*id).await.unwrap().unwrap();
            all.push((read.message.server_id.to_string(), read.pictures_allowed));
        }
        all.retain(|(_, allowed)| *allowed);
        all.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    for (one, other) in [(READ, SENT), (SENT, CAPITALS), (CAPITALS, READ)] {
        store.allow_pictures(account, who(one)).await.unwrap();
        store.allow_pictures(account, who(other)).await.unwrap();
        assert_eq!(allowed().await, ["sent", "read"]);
        // Once in the list, and as it was written.
        let listed = store.picture_senders().await.unwrap();
        let listed: Vec<_> = listed.iter().map(|one| one.address.as_str()).collect();
        assert_eq!(listed, [one.to_ascii_lowercase()]);
        let other = ClaimedAddress::new(other);
        store.block_pictures(account, other.clone()).await.unwrap();
        assert_eq!(allowed().await, Vec::<String>::new());
        store.allow_pictures(account, who(one)).await.unwrap();
        store.block_everywhere(other).await.unwrap();
        assert_eq!(allowed().await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_senders_choice_is_one_however_the_address_is_written() {
    let (_root, store, account) = store("user1@example.com", vec![], vec![]).await;
    let key = account.to_string();
    let other = Some(1);
    let set = async |address: &'static str, to: Option<i64>| {
        let key = key.clone();
        store
            .step(move |db| organise::set_sender(db, &key, address, "", to, 1))
            .await
            .unwrap()
            .is_some()
    };
    assert!(set(READ, other).await);
    assert!(!set(SENT, other).await, "that is what it is");
    before(&store).await;
    assert!(!set(SENT, other).await, "nor in an older row");
    assert!(set(CAPITALS, Some(0)).await);
    assert!(set(LOOKS, other).await, "somebody else");
    let done = key.clone();
    let left = store
        .step(move |db: Db<'_>| -> Result<i64, StoreError> {
            let now = Timestamp::from_unix_millis(1);
            for _ in 0..2 {
                let work = organise::sender_work(db, &done, now, Turn::New)?.unwrap();
                let result = SenderResult::Had(Some(Classification::Focused));
                organise::sender_done(db, &done, &work, result, now)?;
                organise::sender_done(db, &done, &work, SenderResult::Done, now)?;
            }
            assert_eq!(organise::sender_work(db, &done, now, Turn::New)?, None);
            let count = db.first("SELECT count(*) FROM sender_rules", [], |row| row.get(0))?;
            Ok(count.unwrap())
        })
        .await
        .unwrap();
    assert_eq!(left, 2);
}

#[tokio::test]
async fn somebody_is_one_person_however_their_address_is_written() {
    for is_old in [false, true] {
        let inbox = vec![
            mail("a", "Sam@M\u{fc}nchen.example", SENT),
            mail("b", "sam@munchen.example", SENT),
            mail("own", SENT, SENT),
        ];
        let sent = vec![mail("c", READ, "sam@xn--mnchen-3ya.example")];
        let (_root, store, account) = store(READ, inbox, sent).await;
        if is_old {
            before(&store).await;
        }
        let people = store.known_people(9).await.unwrap();
        let people: Vec<_> = people
            .iter()
            .map(|one| (one.written, one.received))
            .collect();
        assert_eq!(people, [(1, 1), (0, 1)], "{is_old}");
        assert_eq!(store.account_addresses(account).await.unwrap(), [SENT]);

        for address in ["SAM@xn--mnchen-3ya.example", "sam@M\u{dc}NCHEN.example"] {
            let lately = store
                .lately_with(vec![address.to_owned()], Timestamp::from_unix_millis(9), 9)
                .await
                .unwrap();
            let mut subjects: Vec<_> = lately
                .messages
                .iter()
                .map(|one| one.subject.as_str())
                .collect();
            subjects.sort_unstable();
            assert_eq!(subjects, ["Subject a", "Subject c"], "{is_old} {address}");
            assert!(lately.first_mail.is_some());
        }
    }
}
