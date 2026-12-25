//! The numbers of labels, what the folder pane shows of them, and the date a category on a message has.

use my_mail_model::{
    Capabilities, CategoryColour, FolderRole, ListScope, ListView, MailAction, Tags,
};
use rusqlite::Connection;

use super::*;
use crate::actions::{self, RemoteCategory, act, organise, transaction, undo};
use crate::testing::{
    self, add_account, add_folders, database, path, remote_folder, remote_message,
};
use crate::{Chosen, list};

const NOW: my_mail_model::Timestamp = my_mail_model::Timestamp::from_unix_millis(1_000_000);

struct Bench {
    connection: Connection,
    account: AccountId,
}

impl Bench {
    /// An account whose categories are labels, with these.
    fn new(names: &[(&str, &str)]) -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let mut bench = Self {
            connection,
            account,
        };
        bench.tags(Tags::Labels);
        bench.server_has(names);
        bench
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn tags(&mut self, tags: Tags) {
        let account = self.account;
        let can = Capabilities {
            tags,
            ..Capabilities::MICROSOFT
        };
        self.db(|db| crate::providers::write_capabilities(db, account, &can));
    }

    fn server_has(&mut self, names: &[(&str, &str)]) {
        let list: Vec<RemoteCategory> = names
            .iter()
            .map(|(id, name)| RemoteCategory {
                server_id: id.parse().unwrap(),
                name: name_of(name),
                colour: CategoryColour::NONE,
            })
            .collect();
        let account = self.account.to_string();
        self.db(|db| organise::heard_categories(db, &account, &list));
    }

    fn all(&mut self) -> Vec<crate::ListedCategory> {
        let account = self.account.to_string();
        self.db(|db| organise::categories(db, &account))
    }

    fn id(&mut self, name: &str) -> LabelId {
        self.all()
            .into_iter()
            .find(|one| one.name.as_str() == name)
            .unwrap()
            .id
    }

    fn hide(&mut self, label: LabelId) {
        self.connection
            .execute("UPDATE labels SET shown = 0 WHERE id = ?1", [label.raw()])
            .unwrap();
    }

    fn names(&mut self) -> Vec<String> {
        let all = self.all();
        all.iter().map(|one| one.name.as_str().to_owned()).collect()
    }

    fn create(&mut self, name: &str) -> actions::Acted {
        let account = self.account;
        self.db(|db| actions::create_category(db, account, name, CategoryColour::NONE, None, NOW))
            .unwrap()
    }
}

fn name_of(name: &str) -> CategoryName {
    CategoryName::new(name).unwrap()
}

#[test]
fn a_label_with_another_name_is_the_same_one_and_stays_hidden() {
    let mut bench = Bench::new(&[("1", "Trips"), ("2", "Work")]);
    let trips = bench.id("Trips");
    bench.hide(trips);
    bench.server_has(&[("1", "Travel"), ("2", "Work")]);
    let all = bench.all();
    assert_eq!(all[0].name.as_str(), "Travel");
    assert_eq!((all[0].id, all[0].shown), (trips, false));
    assert!(all[1].shown);
    // One that takes the name of another is itself, not the other.
    bench.server_has(&[("1", "Work")]);
    let now = bench.all();
    assert_eq!(now.len(), 1);
    // Whatever is said of a name that went from one to another, there is one number for it, and no stale one.
    let numbers: i64 = bench
        .connection
        .query_row("SELECT count(*) FROM labels", [], |row| row.get(0))
        .unwrap();
    assert_eq!(numbers, 1);
}

#[test]
fn a_label_is_itself_after_it_was_deleted_and_that_was_undone() {
    let mut bench = Bench::new(&[("1", "Trips")]);
    let trips = bench.id("Trips");
    bench.hide(trips);
    let account = bench.account;
    let gone = bench
        .db(|db| actions::change_category(db, account, &name_of("Trips"), None))
        .unwrap();
    assert_eq!(gone.done.as_ref().unwrap().account, Some(account));
    assert_eq!(bench.db(|db| get(db, trips)), None);
    assert_eq!(bench.all().len(), 0);
    bench.db(|db| undo(db, None)).unwrap();
    let back = bench.db(|db| get(db, trips)).unwrap();
    assert_eq!((back.name.as_str(), back.shown), ("Trips", false));
    assert_eq!(back.account, account);
    // When the server's list has it no more, it is gone for good: one of that name is another.
    bench.server_has(&[]);
    bench.server_has(&[("7", "Trips")]);
    let new = bench.all().remove(0);
    assert!(new.id != trips && new.shown);
}

#[test]
fn a_label_in_a_label_brings_the_one_above_it() {
    let mut bench = Bench::new(&[("1", "Travel")]);
    let made = bench.create("Travel/Norway/2026");
    assert_eq!(
        bench.names(),
        ["Travel", "Travel/Norway", "Travel/Norway/2026"]
    );
    // It is one step: taken back, all of what it made is gone, and what was there stays.
    let step = made.done.unwrap().step;
    bench.db(|db| undo(db, Some(step))).unwrap();
    assert_eq!(bench.names(), ["Travel"]);
    // A stroke with nothing before it is no label above.
    bench.create("/Odd//One");
    assert_eq!(bench.names(), ["/Odd", "/Odd//One", "Travel"]);
}

/// At Outlook a stroke is a letter like any other.
#[test]
fn a_category_with_a_stroke_is_one_category() {
    let mut bench = Bench::new(&[]);
    bench.tags(Tags::Categories);
    bench.create("Travel/Norway");
    assert_eq!(bench.names(), ["Travel/Norway"]);
}

#[test]
fn unread_messages_are_counted_where_the_list_has_them() {
    let mut bench = Bench::new(&[("1", "Trips"), ("2", "Work")]);
    let folders = add_folders(
        &mut bench.connection,
        bench.account,
        vec![
            remote_folder("in", FolderRole::Inbox),
            remote_folder("bin", FolderRole::DeletedItems),
            remote_folder("spam", FolderRole::JunkEmail),
        ],
    );
    for (number, (folder, read, names)) in [
        (0, false, vec!["Trips"]),
        (0, true, vec!["Trips"]),
        (0, false, vec!["Trips", "Work"]),
        (1, false, vec!["Trips"]),
        (2, false, vec!["Trips"]),
        (0, false, vec![]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut message = remote_message(&format!("m{number}"), 5);
        message.read = read;
        message.categories = names.into_iter().map(name_of).collect();
        testing::add_messages(&mut bench.connection, folders[folder], vec![message]);
    }
    let all = bench.all();
    let counts = |one: &crate::ListedCategory| (one.messages, one.unread);
    assert_eq!(all.iter().map(counts).collect::<Vec<_>>(), [(5, 2), (1, 1)]);
    for one in all {
        let mut view = ListView::new(ListScope::Label(one.id));
        view.grouping = my_mail_model::Grouping::Messages;
        view.filter = my_mail_model::ListFilter::Unread;
        assert_eq!(
            list::count(&bench.connection, path(), &view).unwrap(),
            one.unread
        );
    }
    // All of it is read at once, and nothing that comes later.
    let trips = bench.id("Trips");
    bench.db(|db| actions::mark_all_read(db, ListScope::Label(trips), NOW));
    assert_eq!(
        bench.all().iter().map(counts).collect::<Vec<_>>(),
        [(5, 0), (1, 0)]
    );
    let marks: i64 = bench
        .connection
        .query_row("SELECT count(*) FROM read_marks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(marks, 0);
}

/// A mail server tells no colours: those the user gave stay through every list, and one that is being changed is still sent. Any other server's
/// word on a colour counts.
#[test]
fn the_colours_of_a_mail_servers_labels_are_the_users() {
    for (access, stays) in [("imap", true), ("graph", false)] {
        let mut connection = database();
        let account = if stays {
            crate::providers::tests::mailbox(&connection, 1, "mail_server", access)
        } else {
            crate::testing::add_account(&mut connection, 1).id
        };
        let mut bench = Bench {
            connection,
            account,
        };
        let list = [("l-1", "Trips"), ("l-2", "Work")];
        bench.server_has(&list);
        bench
            .connection
            .execute_batch(
                "UPDATE categories SET colour = 3, server_colour = 3 WHERE name = 'Trips'",
            )
            .unwrap();
        // The user colours this one now.
        let (key, name) = (account.to_string(), name_of("Work"));
        bench.db(|db| {
            let kind = my_mail_model::ActionKind::Categories {
                added: Vec::new(),
                removed: Vec::new(),
            };
            let step = actions::steps::begin(db, &kind)?;
            let blue = organise::Coloured {
                name: "Work".to_owned(),
                colour: Some(5),
            };
            organise::set_category(db, &key, &name.key(), Some(blue), step)
        });
        bench.server_has(&list);
        let mut rows = bench
            .connection
            .prepare("SELECT colour, server_colour, step_id IS NULL FROM categories ORDER BY name")
            .unwrap();
        let rows: Vec<(Option<u8>, Option<u8>, bool)> = rows
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let trips = stays.then_some(3);
        assert_eq!(
            rows,
            [(trips, trips, true), (Some(5), None, false)],
            "{access}"
        );
    }
}

/// A category knows the account and the date of its message, whoever wrote it and whatever changes.
#[test]
fn a_category_on_a_message_has_the_messages_date() {
    let mut bench = Bench::new(&[("1", "Trips")]);
    let inbox = add_folders(
        &mut bench.connection,
        bench.account,
        vec![remote_folder("in", FolderRole::Inbox)],
    )[0];
    let mut message = remote_message("m", 5);
    message.categories = vec![name_of("Trips")];
    let id = testing::add_messages(&mut bench.connection, inbox, vec![message.clone()]).added[0];
    let action = MailAction::Categories {
        add: vec![name_of("Work")],
        remove: Vec::new(),
    };
    bench.db(|db| act(db, &Chosen::Messages(vec![id]), &action, NOW));
    message.received_at = my_mail_model::Timestamp::from_unix_millis(9);
    testing::add_messages(&mut bench.connection, inbox, vec![message]);
    let astray: i64 = bench
        .connection
        .query_row(
            "SELECT count(*) FROM message_categories AS c JOIN messages AS m ON m.id = c.message_id \
             WHERE c.account_id <> m.account_id OR c.received_at <> m.received_at",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let dates: Vec<i64> = bench
        .connection
        .prepare("SELECT received_at FROM message_categories")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!((astray, dates), (0, vec![9, 9]));
}

#[tokio::test]
async fn labels_are_shown_and_hidden_for_their_own_account_only() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let mut accounts = Vec::new();
    for number in 1..=2 {
        let account = store
            .add_account(testing::new_account(number))
            .await
            .unwrap()
            .id;
        let list = vec![RemoteCategory {
            server_id: "1".parse().unwrap(),
            name: name_of("Trips"),
            colour: CategoryColour::NONE,
        }];
        store.set_categories(account, list).await.unwrap();
        accounts.push((account, store.categories(account).await.unwrap()[0].id));
    }
    let [(one, trips), (two, theirs)] = accounts[..] else {
        panic!("two accounts");
    };
    store
        .show_labels(one, vec![(trips, false), (theirs, false)])
        .await
        .unwrap();
    assert!(!store.label(trips).await.unwrap().unwrap().shown);
    assert!(store.label(theirs).await.unwrap().unwrap().shown);
    assert!(store.categories(two).await.unwrap()[0].shown);
    store.show_labels(one, vec![(trips, true)]).await.unwrap();
    assert!(store.categories(one).await.unwrap()[0].shown);
    let nobody = AccountId::random();
    assert!(matches!(
        store.show_labels(nobody, Vec::new()).await,
        Err(StoreError::NotFound { .. })
    ));
    // Nobody lists the labels of an account that is on its way out.
    store.set_removal_pending(one, true).await.unwrap();
    assert_eq!(store.label(trips).await.unwrap(), None);
    store.close().await.unwrap();
}
