use std::io::Write as _;

use my_mail_model::{DeltaCursor, FolderRole, NewAccount, RemoteMessage};
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;

use super::*;
use crate::testing::{person, remote_folder, remote_message};
use crate::{FolderChange, FolderPage, MessageChange, MessagePage, NotOnServer};

async fn store() -> (TempDir, Store) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().join("data")).await.unwrap();
    (root, store)
}

async fn account(store: &Store, number: u8) -> AccountId {
    let new = NewAccount::microsoft(
        my_mail_model::IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: my_mail_model::ObjectId::from_bytes([number; 16]).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new("User"),
        my_mail_model::AppRegistration::MyMail,
    );
    store.add_account(new).await.unwrap().id
}

fn new(account: AccountId, key: &str) -> NewDraft {
    NewDraft {
        account,
        key: key.to_owned(),
        fields: "{}".to_owned(),
        body: "<p>Hello</p>".to_owned(),
        server: None,
    }
}

fn server(id: &str) -> ServerCopy {
    ServerCopy {
        id: id.parse().unwrap(),
        seen_at: Some(Timestamp::from_unix_millis(5)),
        seen: Some([7; 32]),
    }
}

fn file(name: &str) -> NewDraftFile {
    NewDraftFile {
        name: SafeFileName::new(name),
        media_type: "text/plain".to_owned(),
        size: 4,
        content_id: None,
        sealed_for: None,
        copy: None,
        server_id: None,
        origin: None,
        hidden: None,
    }
}

fn copied(store: &Store, text: &str) -> Copied {
    store
        .copy_for_draft(&mut text.as_bytes(), 100, &|| true)
        .unwrap()
}

fn copies_on_disk(store: &Store) -> usize {
    let directory = store.path().parent().unwrap().join("drafts");
    std::fs::read_dir(directory).map_or(0, Iterator::count)
}

fn queued(state: &str) -> OutboxRow {
    OutboxRow {
        state: state.to_owned(),
        attempts: 2,
        counted: 1,
        unanswered: false,
        uploads_pending: true,
        queued_at: Timestamp::from_unix_millis(9),
        agreed: Agreed {
            version: 3,
            account: AccountId::from_bytes([7; 16]).unwrap(),
            files: vec![4, 5],
            protection: Protection::Signed,
        },
    }
}

#[tokio::test]
async fn a_draft_counts_its_changes_and_what_the_server_has() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let (row, body) = store.whole_draft(id).await.unwrap().unwrap();
    assert_eq!((row.revision, row.saved_revision), (1, 0));
    assert_eq!(
        (body.as_str(), row.server, row.asked),
        ("<p>Hello</p>", None, false)
    );

    let written = store.write_draft(id, "{\"a\":1}".into(), Some("<p>Two</p>".into()));
    assert_eq!(written.await.unwrap(), Some(2));
    // Only the fields: the text stays.
    let written = store.write_draft(id, "{\"a\":2}".into(), None);
    assert_eq!(written.await.unwrap(), Some(3));
    store.draft_asked(id).await.unwrap();
    // The server has the second; the third was written meanwhile.
    store.draft_saved(id, server("s"), Some(2)).await.unwrap();
    let (row, body) = store.whole_draft(id).await.unwrap().unwrap();
    assert_eq!(
        (row.fields.as_str(), body.as_str()),
        ("{\"a\":2}", "<p>Two</p>")
    );
    assert_eq!((row.revision, row.saved_revision), (3, 2));
    assert_eq!(row.server, Some(server("s")));
    assert!(row.asked && row.saved_at.is_some());
    // Looking at the server's copy saves nothing.
    store.draft_saved(id, server("s"), None).await.unwrap();
    assert_eq!(store.draft(id).await.unwrap().unwrap().saved_revision, 2);
    assert!(store.renew_draft(id).await.unwrap());
    assert_eq!(store.draft(id).await.unwrap().unwrap().revision, 4);

    let found = store.draft_of_message(account, "s".parse().unwrap()).await;
    assert_eq!(found.unwrap(), Some(id));
    store.delete_draft(id).await.unwrap();
    assert_eq!(store.whole_draft(id).await.unwrap(), None);
    assert_eq!(
        store.write_draft(id, String::new(), None).await.unwrap(),
        None
    );
    assert!(!store.renew_draft(id).await.unwrap());
}

#[tokio::test]
async fn a_draft_from_the_server_is_saved_already() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let mut from_server = new(account, "k");
    from_server.server = Some(server("s"));
    let id = store.add_draft(from_server).await.unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!((row.revision, row.saved_revision), (1, 1));
    assert_eq!(row.server, Some(server("s")));
}

#[tokio::test]
async fn nothing_is_kept_for_an_account_that_is_not_there() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    store.add_draft_file(id, file("a")).await.unwrap().unwrap();
    store.write_outbox(id, queued("queued")).await.unwrap();
    store.remove_account(account).await.unwrap();
    assert_eq!(store.drafts().await.unwrap(), []);
    assert!(matches!(
        store.add_draft(new(account, "k")).await,
        Err(StoreError::NotFound { .. })
    ));
    assert!(matches!(
        store.part_draft(id, account, "l".into()).await,
        Err(StoreError::NotFound { .. })
    ));
    assert!(!store.write_outbox(id, queued("queued")).await.unwrap());
    let choice = SignatureChoice {
        account,
        for_new: None,
        for_answers: None,
    };
    assert!(matches!(
        store.choose_signatures(choice).await,
        Err(StoreError::NotFound { .. })
    ));
}

#[tokio::test]
async fn a_file_is_kept_until_neither_side_needs_it() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let mut plan = file("plan.txt");
    plan.copy = Some(copied(&store, "plan"));
    let plan = store.add_draft_file(id, plan).await.unwrap().unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    let stored = row.files[0].stored.clone().unwrap();
    let mut text = String::new();
    store
        .open_draft_file(&stored)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "plan");

    // Sent, and then taken out: the server's has to go first.
    store.draft_file_asked(plan).await.unwrap();
    store.drop_draft_file(plan).await.unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    assert!(row.files[0].dropped && row.files[0].asked);
    // It may arrive late, and is known by its content then.
    assert_eq!(
        (row.files[0].stored.as_ref(), copies_on_disk(&store)),
        (Some(&stored), 1)
    );
    store.delete_draft_file(plan).await.unwrap();
    assert_eq!(store.draft(id).await.unwrap().unwrap().files, []);
    assert_eq!(copies_on_disk(&store), 0);

    // Never sent: gone at once.
    let mut other = file("b");
    other.copy = Some(copied(&store, "b"));
    let other = store.add_draft_file(id, other).await.unwrap().unwrap();
    store.drop_draft_file(other).await.unwrap();
    assert_eq!(store.draft(id).await.unwrap().unwrap().files, []);
    assert_eq!(copies_on_disk(&store), 0);

    // With its draft.
    let mut third = file("c");
    third.copy = Some(copied(&store, "c"));
    store.add_draft_file(id, third).await.unwrap().unwrap();
    store.delete_draft(id).await.unwrap();
    assert_eq!(copies_on_disk(&store), 0);
    // A copy for a draft that is gone goes too.
    let mut late = file("d");
    late.copy = Some(copied(&store, "d"));
    assert_eq!(store.add_draft_file(id, late).await.unwrap(), None);
    assert_eq!(copies_on_disk(&store), 0);
}

/// A message that is to go without its files never goes without some of them.
#[tokio::test]
async fn several_files_are_taken_out_together_or_not_at_all() {
    let (root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let mut all = Vec::new();
    for name in ["a", "b", "c"] {
        let mut one = file(name);
        one.copy = Some(copied(&store, name));
        all.push(store.add_draft_file(id, one).await.unwrap().unwrap());
    }
    store.draft_file_asked(all[1]).await.unwrap();
    let beside = rusqlite::Connection::open(root.path().join("data").join("mail.db")).unwrap();
    beside
        .execute_batch(&format!(
            "CREATE TRIGGER full BEFORE DELETE ON draft_files WHEN old.id = {} \
             BEGIN SELECT RAISE(FAIL, 'full'); END",
            all[2]
        ))
        .unwrap();
    let without = async |files| {
        store
            .write_outbox_without(id, queued("queued"), files)
            .await
    };
    without(all.clone()).await.unwrap_err();
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!(row.outbox, None, "nor is what was agreed to");
    assert_eq!(row.files.len(), 3);
    assert!(row.files.iter().all(|file| !file.dropped));
    assert_eq!(copies_on_disk(&store), 3);

    beside.execute_batch("DROP TRIGGER full").unwrap();
    assert!(without(all.clone()).await.unwrap());
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!(row.outbox, Some(queued("queued")));
    assert_eq!(row.as_it_is().files, [0; 0]);
    // The server may have the second.
    assert_eq!(row.files.len(), 1);
    assert!(row.files[0].id == all[1] && row.files[0].dropped);
    assert_eq!(copies_on_disk(&store), 1);
    store.delete_draft(id).await.unwrap();
    assert!(!without(all).await.unwrap(), "it is gone");
}

/// What was agreed to is a version of the text: saving the same again is none, and changing it is.
#[tokio::test]
async fn only_a_change_makes_another_version() {
    let (root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let row = async || store.draft(id).await.unwrap().unwrap();
    let first = row().await;
    store.renew_draft(id).await.unwrap();
    let renewed = row().await;
    assert!(renewed.revision > first.revision);
    assert_eq!(renewed.as_it_is(), first.as_it_is());
    store.write_draft(id, "{}".to_owned(), None).await.unwrap();
    assert_ne!(row().await.as_it_is(), first.as_it_is());

    store.write_outbox(id, queued("queued")).await.unwrap();
    let beside = rusqlite::Connection::open(root.path().join("data").join("mail.db")).unwrap();
    for (column, value) in [("agreed_files", "4,x"), ("agreed_account", "nobody")] {
        beside
            .execute(&format!("UPDATE outbox SET {column} = ?1"), [value])
            .unwrap();
        let error = store.draft(id).await.unwrap_err();
        assert!(
            matches!(error, StoreError::InvalidRow { table: "outbox", column: found, .. } if found == column),
            "{error}"
        );
        store.write_outbox(id, queued("queued")).await.unwrap();
    }
}

/// A file whose upload had no answer may arrive in the draft that is left behind: both have the copy, and it goes
/// with the last of them.
#[tokio::test]
async fn a_copy_stays_while_a_draft_that_was_left_behind_needs_it() {
    for old_goes_first in [true, false] {
        let (_root, store) = store().await;
        let first = account(&store, 1).await;
        let second = account(&store, 2).await;
        let id = store.add_draft(new(first, "k")).await.unwrap();
        let mut plan = file("plan.txt");
        plan.copy = Some(copied(&store, "plan"));
        let plan = store.add_draft_file(id, plan).await.unwrap().unwrap();
        store.draft_asked(id).await.unwrap();
        store.draft_file_asked(plan).await.unwrap();
        let left = store.move_draft(id, second, "l".to_owned()).await.unwrap();
        let left = left.unwrap();
        let of = async |id| store.draft(id).await.unwrap().unwrap().files.remove(0);
        assert_eq!(of(left).await.stored, of(id).await.stored);
        if old_goes_first {
            store.finish_discard(left, None).await.unwrap();
        } else {
            store.delete_draft_file(plan).await.unwrap();
        }
        assert_eq!(copies_on_disk(&store), 1);
        if old_goes_first {
            store.delete_draft(id).await.unwrap();
        } else {
            store.finish_discard(left, None).await.unwrap();
        }
        assert_eq!(copies_on_disk(&store), 0);
    }
}

/// The place of a file that is being copied becomes the file; both or neither.
#[tokio::test]
async fn a_file_takes_the_place_that_was_held_for_it() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let place = store.add_draft_file(id, file("a")).await.unwrap().unwrap();
    let mut whole = file("a");
    whole.copy = Some(copied(&store, "whole"));
    let new = store.replace_draft_file(id, place, whole).await.unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!(new, Some(place), "it stays where it was");
    assert_eq!((row.files.len(), Some(row.files[0].id)), (1, new));
    assert!(row.files[0].stored.is_some());
    assert_eq!(copies_on_disk(&store), 1);
    // The draft is gone: nothing is left of it.
    store.delete_draft(id).await.unwrap();
    let mut late = file("a");
    late.copy = Some(copied(&store, "late"));
    let late = store.replace_draft_file(id, place, late).await.unwrap();
    assert_eq!((late, copies_on_disk(&store)), (None, 0));
}

/// What the server was asked to write is known until it is confirmed, and not for ever.
#[tokio::test]
async fn words_are_ours_until_they_are_confirmed() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let written = async || store.draft(id).await.unwrap().unwrap().written;
    assert_eq!(written().await, Vec::<[u8; 32]>::new());
    store.draft_writing(id, vec![[1; 32]]).await.unwrap();
    store.draft_writing(id, vec![[2; 32]]).await.unwrap();
    // The same again is known once.
    store.draft_writing(id, vec![[2; 32]]).await.unwrap();
    assert_eq!(written().await, [[1; 32], [2; 32]]);
    store.draft_confirmed(id, vec![[2; 32]]).await.unwrap();
    assert_eq!(written().await, [[1; 32]], "a late one may still arrive");
    for number in 10..30 {
        store.draft_writing(id, vec![[number; 32]]).await.unwrap();
    }
    let last = written().await;
    assert_eq!(last.len(), MAX_WRITTEN);
    assert_eq!(last.last(), Some(&[29; 32]));
}

/// Were it written in parts, my-mail could end with a copy that is one too many as a draft like any other.
#[tokio::test]
async fn a_copy_too_many_is_written_down_as_thrown_away_or_not_at_all() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let copy = || NewDraft {
        server: Some(server("m1")),
        ..new(account, "k")
    };
    let beside = rusqlite::Connection::open(store.path()).unwrap();
    for column in ["written", "dropped"] {
        beside
            .execute_batch(&format!(
                "CREATE TRIGGER full BEFORE UPDATE OF {column} ON drafts BEGIN SELECT RAISE(FAIL, 'full'); END;"
            ))
            .unwrap();
        let refused = store.add_dropped_draft(copy(), vec![[3; 32]], None).await;
        assert!(refused.is_err(), "{column}");
        beside.execute_batch("DROP TRIGGER full").unwrap();
        assert_eq!(store.drafts().await.unwrap().len(), 0, "{column}");
    }
    let next = store.add_draft(new(account, "next")).await.unwrap();
    let (id, _) = store
        .add_dropped_draft(copy(), vec![[3; 32]], Some(next))
        .await
        .unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    assert!(row.dropped);
    assert_eq!(row.left_for, Some(next));
    assert_eq!(
        (row.written, row.server),
        (vec![[3; 32]], Some(server("m1")))
    );
}

#[tokio::test]
async fn a_file_is_filled_once() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let mut logo = file("logo.png");
    logo.origin = Some(Origin {
        account,
        message: "m".parse().unwrap(),
        attachment: "a".parse().unwrap(),
    });
    let logo = store.add_draft_file(id, logo).await.unwrap().unwrap();
    assert!(
        store
            .fill_draft_file(logo, copied(&store, "logo!"))
            .await
            .unwrap()
    );
    assert!(
        !store
            .fill_draft_file(logo, copied(&store, "again"))
            .await
            .unwrap()
    );
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!((row.files[0].size, copies_on_disk(&store)), (5, 1));
    assert_eq!(
        row.files[0].origin.as_ref().unwrap().attachment.as_str(),
        "a"
    );
}

#[tokio::test]
async fn parting_from_the_server_keeps_the_way_to_its_files() {
    let (_root, store) = store().await;
    let first = account(&store, 1).await;
    let second = account(&store, 2).await;
    let id = store.add_draft(new(first, "k")).await.unwrap();
    store.draft_saved(id, server("old"), Some(1)).await.unwrap();
    let mut here = file("here");
    here.copy = Some(copied(&store, "here"));
    here.server_id = Some("h".parse().unwrap());
    store.add_draft_file(id, here).await.unwrap();
    let mut there = file("there");
    there.server_id = Some("t".parse().unwrap());
    store.add_draft_file(id, there).await.unwrap();
    let mut gone = file("gone");
    gone.server_id = Some("g".parse().unwrap());
    let gone = store.add_draft_file(id, gone).await.unwrap().unwrap();
    store.drop_draft_file(gone).await.unwrap();

    store.part_draft(id, second, "new".into()).await.unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!((row.account, row.key.as_str()), (second, "new"));
    assert_eq!(
        (row.server, row.saved_revision, row.asked),
        (None, 0, false)
    );
    assert_eq!(row.files.len(), 2, "what was taken out stays out");
    assert!(
        row.files
            .iter()
            .all(|file| file.server_id.is_none() && !file.asked)
    );
    assert_eq!(row.files[0].origin, None);
    let origin = row.files[1].origin.as_ref().unwrap();
    assert_eq!(
        (origin.message.as_str(), origin.attachment.as_str()),
        ("old", "t")
    );
    assert_eq!(origin.account, first, "the draft is another account's now");
    // Again, before it was fetched: the way stays.
    store.part_draft(id, second, "newer".into()).await.unwrap();
    let again = store.draft(id).await.unwrap().unwrap();
    assert_eq!(again.files[1].origin, row.files[1].origin);
}

#[tokio::test]
async fn a_draft_that_moves_leaves_its_old_copy_to_be_thrown_away() {
    let (_root, store) = store().await;
    let first = account(&store, 1).await;
    let second = account(&store, 2).await;
    let id = store.add_draft(new(first, "k")).await.unwrap();
    assert_eq!(
        store.move_draft(id, second, "k2".into()).await.unwrap(),
        None
    );
    store.draft_saved(id, server("old"), Some(1)).await.unwrap();
    store.draft_writing(id, vec![[9; 32]]).await.unwrap();
    let there = store.add_draft_file(id, file("a")).await.unwrap().unwrap();
    store.add_draft_file(id, file("b")).await.unwrap().unwrap();
    let attachment = "x".parse::<ServerId>().unwrap();
    store
        .draft_file_saved(
            there,
            Some(attachment.clone()),
            Some("old".parse().unwrap()),
        )
        .await
        .unwrap();
    let before = store.draft(id).await.unwrap().unwrap();
    let left = store
        .move_draft(id, first, "k3".into())
        .await
        .unwrap()
        .unwrap();
    let moved = store.draft(id).await.unwrap().unwrap();
    assert_eq!(
        (moved.account, moved.key.as_str(), moved.server),
        (first, "k3", None)
    );
    let left = store.draft(left).await.unwrap().unwrap();
    assert_eq!(
        (left.account, left.key.as_str(), left.dropped),
        (second, "k2", true)
    );
    assert!(left.erase, "all of it is in the draft that moved");
    // How the server's copy was last seen stays with it, so that a change made there since is noticed.
    assert_eq!(left.server, before.server);
    assert_eq!((left.left_for, before.left_for), (Some(id), None));
    assert_eq!(
        (&left.written, &left.fields),
        (&before.written, &before.fields)
    );
    assert_eq!(left.files.len(), 1, "the server never had the other one");
    assert_eq!(left.files[0].server_id, Some(attachment));
    assert_eq!(moved.files.len(), 2);
    // A creation without an answer is looked for by its key.
    store.draft_asked(id).await.unwrap();
    let left = store
        .move_draft(id, second, "k4".into())
        .await
        .unwrap()
        .unwrap();
    assert!(store.draft(left).await.unwrap().unwrap().asked);
    // To an account that is gone it does not go.
    assert!(
        store
            .move_draft(id, AccountId::random(), "k5".into())
            .await
            .is_err()
    );
    assert_eq!(store.draft(id).await.unwrap().unwrap().account, second);
}

#[tokio::test]
async fn an_upload_to_a_parted_draft_is_not_taken_for_one_to_the_new() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let there = store.add_draft_file(id, file("a")).await.unwrap().unwrap();
    let (old, attachment) = ("old".parse().unwrap(), "x".parse::<ServerId>().unwrap());
    let server_id = async || {
        store.draft(id).await.unwrap().unwrap().files[0]
            .server_id
            .clone()
    };
    // Not written down yet: found while the draft is made.
    store
        .draft_file_saved(there, Some(attachment.clone()), None)
        .await
        .unwrap();
    assert_eq!(server_id().await.as_ref(), Some(&attachment));
    store.draft_saved(id, server("old"), None).await.unwrap();
    store
        .draft_file_saved(there, None, Some(old))
        .await
        .unwrap();
    assert_eq!(server_id().await, None);
    store.part_draft(id, account, "new".into()).await.unwrap();
    let old = "old".parse().unwrap();
    store
        .draft_file_saved(there, Some(attachment.clone()), Some(old))
        .await
        .unwrap();
    store.draft_saved(id, server("new"), None).await.unwrap();
    store
        .draft_file_saved(there, Some(attachment), None)
        .await
        .unwrap();
    assert_eq!(server_id().await, None);
}

#[tokio::test]
async fn the_outbox_holds_what_it_was_told() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    assert!(store.write_outbox(id, queued("held")).await.unwrap());
    assert!(store.write_outbox(id, queued("sending:2")).await.unwrap());
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!(row.outbox, Some(queued("sending:2")));
    assert_eq!(rowcount(&store).await, 1);
    store.leave_outbox(id).await.unwrap();
    assert_eq!(store.draft(id).await.unwrap().unwrap().outbox, None);
    store.drop_draft(id, true).await.unwrap();
    assert!(store.draft(id).await.unwrap().unwrap().dropped);
    store.drop_draft(id, false).await.unwrap();
    assert!(!store.draft(id).await.unwrap().unwrap().dropped);
}

async fn rowcount(store: &Store) -> u32 {
    store
        .call(|connection, path| Db::new(connection, path).count("SELECT count(*) FROM outbox", []))
        .await
        .unwrap()
}

#[tokio::test]
async fn only_what_the_server_has_whole_is_tidied_away() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let later = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 60_000);
    let mut kept = Vec::new();
    for key in ["unsaved", "sending", "dropped", "uploading"] {
        kept.push(store.add_draft(new(account, key)).await.unwrap());
    }
    let whole = store.add_draft(new(account, "whole")).await.unwrap();
    for (number, id) in kept.iter().skip(1).chain([&whole]).enumerate() {
        let copy = server(&format!("s{number}"));
        store.draft_saved(*id, copy, Some(1)).await.unwrap();
    }
    store.write_outbox(kept[1], queued("queued")).await.unwrap();
    store.drop_draft(kept[2], true).await.unwrap();
    let mut waiting = file("w");
    waiting.copy = Some(copied(&store, "w"));
    store.add_draft_file(kept[3], waiting).await.unwrap();
    // What a crash left.
    let mut left = copied(&store, "left");
    left.keep();
    drop(left);
    assert_eq!(copies_on_disk(&store), 2);

    store
        .tidy_drafts(Timestamp::from_unix_millis(0), Vec::new())
        .await
        .unwrap();
    assert_eq!(store.drafts().await.unwrap().len(), 5, "it is too young");
    assert_eq!(copies_on_disk(&store), 1);
    // Something of it is only here, as whoever asks says.
    store.tidy_drafts(later, vec![whole]).await.unwrap();
    assert_eq!(store.drafts().await.unwrap().len(), 5);
    store.tidy_drafts(later, Vec::new()).await.unwrap();
    let left: Vec<_> = store
        .drafts()
        .await
        .unwrap()
        .iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(left, kept);
    assert_eq!(copies_on_disk(&store), 1);
}

/// What was noted of a file's bytes stays with it wherever it goes, and goes with its copy.
#[tokio::test]
async fn a_file_keeps_the_sum_of_its_bytes() {
    let sum = |bytes: &[u8]| Some(<[u8; 32]>::from(Sha256::digest(bytes)));
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "sums")).await.unwrap();
    let files = async |id| store.draft(id).await.unwrap().unwrap().files;

    // One that is copied, and one that comes from the network.
    let copy = store
        .copy_for_draft(&mut &b"a file"[..], 100, &|| true)
        .unwrap();
    assert_eq!(copy.sha256(), sum(b"a file"));
    assert!(copy.is_what_was_noted(None) && copy.is_what_was_noted(sum(b"a file")));
    assert!(!copy.is_what_was_noted(sum(b"a fire")));
    let mut here = file("a.txt");
    here.copy = Some(copy);
    store.add_draft_file(id, here).await.unwrap();
    let far = store.add_draft_file(id, file("b.txt")).await.unwrap();
    assert_eq!(files(id).await[1].sha256, None);
    let (copy, mut to) = store.begin_draft_copy().unwrap();
    to.write_all(b"from far").unwrap();
    let copy = store.seal_draft_file(copy, &to).unwrap();
    assert!(store.fill_draft_file(far.unwrap(), copy).await.unwrap());
    let sums: Vec<_> = files(id).await.iter().map(|file| file.sha256).collect();
    assert_eq!(sums, [sum(b"a file"), sum(b"from far")]);

    // One the server was asked to take, and may have: it is known there by its content only.
    store.draft_asked(id).await.unwrap();
    store.draft_file_asked(far.unwrap()).await.unwrap();
    let to = self::account(&store, 2).await;
    let left = store.move_draft(id, to, "new".to_owned()).await;
    let left = left.unwrap().expect("something is left behind");
    assert_eq!(files(left).await[0].sha256, sum(b"from far"));
}

/// A draft gives way to a newer one of the server's only as long as it is the one that was compared.
#[tokio::test]
async fn a_draft_gives_way_only_when_nothing_happened_to_it() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let from_server = async |key: &str| {
        let mut new = new(account, key);
        new.server = Some(server(key));
        let id = store.add_draft(new).await.unwrap();
        store.draft(id).await.unwrap().unwrap()
    };

    let written = from_server("written").await;
    store
        .write_draft(written.id, "{}".into(), Some("<p>More</p>".into()))
        .await
        .unwrap();
    // Also when the server has that by now.
    let saved = from_server("saved").await;
    store
        .write_draft(saved.id, "{}".into(), None)
        .await
        .unwrap();
    store
        .draft_saved(saved.id, server("saved"), Some(2))
        .await
        .unwrap();
    let dropped = from_server("dropped").await;
    store.drop_draft(dropped.id, true).await.unwrap();
    let waiting = from_server("waiting").await;
    store
        .write_outbox(waiting.id, queued("queued"))
        .await
        .unwrap();
    let with_file = from_server("with-file").await;
    store
        .add_draft_file(with_file.id, file("a.txt"))
        .await
        .unwrap();
    let parted = from_server("parted").await;
    store
        .draft_saved(parted.id, server("another"), None)
        .await
        .unwrap();
    for row in [&written, &saved, &dropped, &waiting, &with_file, &parted] {
        assert!(!store.give_way(row).await.unwrap(), "{row:?}");
        assert!(store.draft(row.id).await.unwrap().is_some());
    }

    let same = from_server("same").await;
    let mut copy = file("b.txt");
    copy.server_id = Some("b".parse().unwrap());
    copy.copy = Some(copied(&store, "data"));
    store.add_draft_file(same.id, copy).await.unwrap();
    assert_eq!(copies_on_disk(&store), 1);
    let earlier = store.give_way(&same).await.unwrap();
    assert!(!earlier, "a file came since it was read");
    let same = store.draft(same.id).await.unwrap().unwrap();
    assert!(store.give_way(&same).await.unwrap());
    assert_eq!(store.draft(same.id).await.unwrap(), None);
    assert_eq!(copies_on_disk(&store), 0);
    assert!(!store.give_way(&same).await.unwrap(), "it is gone");
}

#[tokio::test]
async fn a_row_nobody_can_read_does_not_hide_the_others() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let bad = store.add_draft(new(account, "bad")).await.unwrap();
    let good = store.add_draft(new(account, "good")).await.unwrap();
    store
        .call(move |connection, path| {
            Db::new(connection, path).run(
                "UPDATE drafts SET server_id = 'a b' WHERE id = ?1",
                [bad.raw()],
            )
        })
        .await
        .unwrap();
    let rows = store.drafts().await.unwrap();
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [good]);
    assert!(matches!(
        store.draft(bad).await,
        Err(StoreError::InvalidRow { .. })
    ));
}

#[tokio::test]
async fn what_must_last_is_flushed() {
    let mut connection = crate::testing::database();
    let level = lasting(&mut connection, crate::testing::path(), |db| {
        db.count("PRAGMA synchronous", [])
    });
    assert_eq!(level.unwrap(), 2, "FULL");
}

#[tokio::test]
async fn signatures_and_who_starts_with_which() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let work = store.add_signature("Work".into()).await.unwrap();
    let mut short = store.add_signature("Short".into()).await.unwrap();
    assert_eq!((work.position, short.position), (0, 1));
    short.html = "<p>A.</p>".into();
    store.write_signature(short.clone()).await.unwrap();
    let choice = SignatureChoice {
        account,
        for_new: Some(work.id),
        for_answers: Some(short.id),
    };
    store.choose_signatures(choice).await.unwrap();
    let (all, choices) = store.signatures().await.unwrap();
    assert_eq!(
        (all, choices),
        (vec![work.clone(), short.clone()], vec![choice])
    );

    store.remove_signature(work.id).await.unwrap();
    let (all, choices) = store.signatures().await.unwrap();
    assert_eq!((all.len(), choices[0].for_new), (1, None));
    // Undo.
    store.write_signature(work.clone()).await.unwrap();
    store.choose_signatures(choice).await.unwrap();
    let (all, choices) = store.signatures().await.unwrap();
    assert_eq!((all, choices), (vec![work, short], vec![choice]));
    let nobodys = SignatureChoice {
        for_new: Some(99),
        ..choice
    };
    store.choose_signatures(nobodys).await.unwrap();
    assert_eq!(store.signatures().await.unwrap().1[0].for_new, None);
}

async fn folder(store: &Store, account: AccountId, role: FolderRole, mail: Vec<RemoteMessage>) {
    let page = FolderPage {
        changes: vec![FolderChange::Upsert(remote_folder(
            &format!("{role:?}"),
            role,
        ))],
        cursor: DeltaCursor::Done("f".parse().unwrap()),
    };
    let id = store.apply_folder_page(account, page).await.unwrap().added[0];
    let page = MessagePage {
        changes: mail.into_iter().map(MessageChange::Upsert).collect(),
        cursor: DeltaCursor::Done("m".parse().unwrap()),
    };
    store.apply_message_page(id, page).await.unwrap();
}

#[tokio::test]
async fn people_come_from_the_mail_with_those_written_to_first() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let from = |id: &str, name: &str, at| {
        let mut message = remote_message(id, at);
        message.from = Some(person(name));
        message
    };
    let to = |id: &str, names: &[&str], at| {
        let mut message = remote_message(id, at);
        message.to = names.iter().map(|name| person(name)).collect();
        message.cc = vec![my_mail_model::Mailbox::default()];
        message
    };
    let mut renamed = from("r", "Mara", 50);
    renamed.from.as_mut().unwrap().name = DisplayName::new("Mara Weber");
    let mut forged = from("x", "Mara", 60);
    forged.from.as_mut().unwrap().name = DisplayName::new("ceo@example.com");
    let own = from("o", "User1", 70);
    let inbox = vec![
        from("a", "Often", 1),
        from("b", "Often", 2),
        renamed,
        forged,
        own,
    ];
    folder(&store, account, FolderRole::Inbox, inbox).await;
    let sent = vec![to("c", &["Sam", "Mara"], 3), to("d", &["Sam"], 4)];
    folder(&store, account, FolderRole::SentItems, sent).await;
    folder(
        &store,
        account,
        FolderRole::JunkEmail,
        vec![from("j", "Spam", 5)],
    )
    .await;

    let people = store.known_people(10).await.unwrap();
    let seen: Vec<_> = people
        .iter()
        .map(|who| {
            (
                who.address.as_str(),
                who.name.as_str(),
                who.written,
                who.received,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("sam@example.com", "Sam", 2, 0),
            ("mara@example.com", "Mara Weber", 1, 2),
            ("often@example.com", "Often", 0, 2),
        ]
    );
    assert_eq!(store.known_people(1).await.unwrap().len(), 1);
    // Nothing of an account that is being removed.
    store.set_removal_pending(account, true).await.unwrap();
    assert_eq!(store.known_people(10).await.unwrap(), []);
    let own = store.account_addresses(account).await.unwrap();
    assert_eq!(own, ["user1@example.com"]);
}

#[test]
fn debug_says_nothing_of_what_was_written() {
    let shown = format!(
        "{:?} {:?}",
        new("00000000-0000-4000-8000-000000000001".parse().unwrap(), "k"),
        file("plan.txt").copy
    );
    assert!(!shown.contains("Hello"), "{shown}");
}

/// What only this computer has of an account outlasts its removal's Undo, and goes with the account.
#[tokio::test]
async fn what_the_server_lacks_is_counted_for_each_account() {
    let (_root, store) = store().await;
    let (one, two) = (account(&store, 1).await, account(&store, 2).await);
    let facts = |changes, drafts: &[DraftId], unsent| NotOnServer {
        changes,
        drafts: drafts.to_vec(),
        event_drafts: 0,
        unsent,
        snoozed: 0,
    };
    assert_eq!(store.not_on_server(one).await.unwrap(), facts(0, &[], 0));
    for (account, key) in [(one, "a"), (one, "b"), (two, "c")] {
        let id = store.add_draft(new(account, key)).await.unwrap();
        store
            .write_outbox(id, queued("failed:refused"))
            .await
            .unwrap();
    }
    // Nor is one that was sent and waits only for its copy in Sent.
    let sent = store.add_draft(new(one, "sent")).await.unwrap();
    store.write_outbox(sent, queued("sent")).await.unwrap();
    // A draft that is not to be sent is no unsent mail.
    let d = store.add_draft(new(one, "d")).await.unwrap();
    for name in ["Red", "Blue"] {
        let colour = my_mail_model::CategoryColour::NONE;
        let made = store.create_category(one, name.to_owned(), colour, None);
        made.await.unwrap().unwrap();
    }
    assert_eq!(store.not_on_server(one).await.unwrap(), facts(2, &[d], 2));
    assert_eq!(store.not_on_server(two).await.unwrap(), facts(0, &[], 1));
    assert_eq!(store.waiting_steps().await.unwrap(), 2);

    store.set_removal_pending(one, true).await.unwrap();
    assert_eq!(store.not_on_server(one).await.unwrap(), facts(2, &[d], 2));
    assert_eq!(store.waiting_steps().await.unwrap(), 0, "nobody sends them");
    store.set_removal_pending(one, false).await.unwrap();
    assert_eq!(store.not_on_server(one).await.unwrap(), facts(2, &[d], 2));
    assert_eq!(store.waiting_steps().await.unwrap(), 2);

    store.remove_account(one).await.unwrap();
    assert_eq!(store.not_on_server(one).await.unwrap(), facts(0, &[], 0));
    assert_eq!(store.not_on_server(two).await.unwrap(), facts(0, &[], 1));
}

#[tokio::test]
async fn a_draft_is_on_the_server_when_all_of_it_is() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let lacks = async || store.not_on_server(account).await.unwrap().drafts == [id];
    assert!(lacks().await, "never saved");
    // Being saved: its copy is known, but not yet that this text is in it.
    store.draft_saved(id, server("s"), None).await.unwrap();
    assert!(lacks().await, "not confirmed");
    store.draft_saved(id, server("s"), Some(1)).await.unwrap();
    assert!(!lacks().await, "saved");

    let written = store.write_draft(id, "{}".to_owned(), None).await.unwrap();
    assert_eq!(written, Some(2));
    // The answer to the text before arrives late.
    store.draft_saved(id, server("s"), Some(1)).await.unwrap();
    assert!(lacks().await, "newer words");
    store.draft_saved(id, server("s"), Some(2)).await.unwrap();
    assert!(!lacks().await, "saved again");

    let waiting = file("a.txt");
    store.add_draft_file(id, waiting).await.unwrap();
    assert!(lacks().await, "a file on its way");
    let other = store.add_draft(new(account, "l")).await.unwrap();
    store
        .draft_saved(other, server("t"), Some(1))
        .await
        .unwrap();
    let mut there = file("b.txt");
    there.server_id = Some("b".parse().unwrap());
    let there = store.add_draft_file(other, there).await.unwrap().unwrap();
    assert!(lacks().await, "the other has all of it");
    store.drop_draft_file(there).await.unwrap();
    let both = store.not_on_server(account).await.unwrap().drafts;
    assert_eq!(both, [id, other], "a file still to be taken out there");

    // In the outbox it is unsent mail, and nothing else.
    store.write_outbox(other, queued("queued")).await.unwrap();
    let facts = store.not_on_server(account).await.unwrap();
    assert_eq!((facts.drafts, facts.unsent), (vec![id], 1));

    // Thrown away: the server is still to be told, unless it never heard of it.
    store.drop_draft(id, true).await.unwrap();
    assert!(lacks().await, "still there");
    store.delete_draft(id).await.unwrap();
    let never = store.add_draft(new(account, "m")).await.unwrap();
    store.drop_draft(never, true).await.unwrap();
    assert_eq!(store.not_on_server(account).await.unwrap().drafts, []);
}

/// The messages Drafts shows, the count beside it and the one of the favourite.
async fn in_the_drafts_list(store: &Store, account: AccountId) -> (Vec<String>, u32, u32) {
    let folders = store.folders(account).await.unwrap();
    let drafts = folders.iter().find(|one| one.role == FolderRole::Drafts);
    let view = my_mail_model::ListView::new(my_mail_model::ListScope::Folder(drafts.unwrap().id));
    let window = store.list_window(view, crate::WindowStart::Offset(0), 10);
    let window = window.await.unwrap();
    let ids = window.rows.iter();
    let ids: Vec<_> = ids.map(|row| row.message.server_id.to_string()).collect();
    let counts = store.account_counts(account).await.unwrap().folders;
    let count = counts.iter().find(|one| one.folder == drafts.unwrap().id);
    let favourites = store.favourite_counts().await.unwrap();
    assert_eq!(store.list_count(view).await.unwrap() as usize, ids.len());
    (ids, count.unwrap().total, favourites.drafts)
}

#[tokio::test]
async fn a_draft_that_was_thrown_away_is_out_of_the_list_until_that_is_undone() {
    let (root, store) = store().await;
    let account = account(&store, 1).await;
    // One conversation: the older one stands for it when the newer one is hidden.
    let mail = ["older", "mine"].into_iter().zip(1..);
    let mail = mail.map(|(id, at)| crate::testing::in_conversation(remote_message(id, at), "talk"));
    folder(&store, account, FolderRole::Drafts, mail.collect()).await;
    let id = store
        .add_draft(NewDraft {
            server: Some(server("mine")),
            ..new(account, "k")
        })
        .await
        .unwrap();
    assert_eq!(
        in_the_drafts_list(&store, account).await,
        (vec!["mine".to_owned()], 2, 2)
    );

    let hidden = store.drop_draft(id, true).await.unwrap();
    assert_eq!((hidden.removed.len(), hidden.messages.len()), (1, 0));
    assert!(hidden.accounts.contains(&account));
    let without = (vec!["older".to_owned()], 1, 1);
    assert_eq!(in_the_drafts_list(&store, account).await, without);
    // my-mail ends before it is done: it is still to be done, and still hidden.
    store.close().await.unwrap();
    let store = Store::open(root.path().join("data")).await.unwrap();
    assert_eq!(in_the_drafts_list(&store, account).await, without);

    let back = store.drop_draft(id, false).await.unwrap();
    assert_eq!((back.removed.len(), back.messages.len()), (0, 1));
    assert_eq!(in_the_drafts_list(&store, account).await.1, 2);

    // Done: it does not come back while the server's list still has it.
    store.drop_draft(id, true).await.unwrap();
    let gone = store.finish_discard(id, Some("mine".parse().unwrap()));
    assert_eq!(gone.await.unwrap().removed, hidden.removed);
    assert_eq!(store.draft(id).await.unwrap(), None);
    assert_eq!(in_the_drafts_list(&store, account).await, without);
}

#[tokio::test]
async fn a_draft_that_stays_after_all_is_listed_again() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    folder(
        &store,
        account,
        FolderRole::Drafts,
        vec![remote_message("mine", 1)],
    )
    .await;
    let on_server = NewDraft {
        server: Some(server("mine")),
        ..new(account, "k")
    };
    let id = store.add_draft(on_server).await.unwrap();
    store.drop_draft(id, true).await.unwrap();
    assert_eq!(in_the_drafts_list(&store, account).await.1, 0);
    // Another device wrote on: it was not deleted there.
    let back = store.finish_discard(id, None).await.unwrap();
    assert_eq!(back.messages.len(), 1);
    assert_eq!(in_the_drafts_list(&store, account).await.1, 1);
    // One that was never on the server touches nothing.
    let never = store.add_draft(new(account, "never")).await.unwrap();
    assert!(store.drop_draft(never, true).await.unwrap().is_empty());
    assert!(store.finish_discard(never, None).await.unwrap().is_empty());
    assert_eq!(store.draft(never).await.unwrap(), None);
}

// ----- People in the Bcc of an attached message -----

fn naming(store: &Store, text: &str, fate: HiddenFate) -> NewDraftFile {
    NewDraftFile {
        copy: Some(copied(store, text)),
        hidden: Some(HiddenPeople { count: 2, fate }),
        ..file("offer.eml")
    }
}

async fn files_of(store: &Store, id: DraftId) -> Vec<DraftFile> {
    let files = store.draft(id).await.unwrap().unwrap().files;
    files.into_iter().filter(|file| !file.dropped).collect()
}

#[tokio::test]
async fn whom_an_attached_message_names_is_noted_with_what_becomes_of_them() {
    use HiddenFate::{Asks, AsksSigned, LeftIn, TakenOut};

    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let mut numbers = Vec::new();
    for fate in [Asks, AsksSigned, LeftIn, TakenOut] {
        let file = naming(&store, "with", fate);
        numbers.push(store.add_draft_file(id, file).await.unwrap().unwrap());
    }
    numbers.push(
        store
            .add_draft_file(id, file("a.txt"))
            .await
            .unwrap()
            .unwrap(),
    );
    let fates = async || {
        let files = files_of(&store, id).await;
        let fates = files.iter().map(|file| file.hidden.map(|one| one.fate));
        fates.collect::<Vec<_>>()
    };
    let all = [
        Some(Asks),
        Some(AsksSigned),
        Some(LeftIn),
        Some(TakenOut),
        None,
    ];
    assert_eq!(fates().await, all);
    assert!(Asks.is_open() && AsksSigned.is_open() && !LeftIn.is_open() && !TakenOut.is_open());
    // Only what was asked about is answered.
    store.leave_hidden_in(numbers).await.unwrap();
    let all = [
        Some(LeftIn),
        Some(LeftIn),
        Some(LeftIn),
        Some(TakenOut),
        None,
    ];
    assert_eq!(fates().await, all);
}

#[tokio::test]
async fn an_ordinary_file_names_nobody_and_a_question_is_whole() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let plain = store.add_draft_file(id, file("a.txt")).await.unwrap();
    let with = NewDraftFile {
        copy: Some(copied(&store, "text")),
        ..file("b.txt")
    };
    assert!(plain.is_some() && store.add_draft_file(id, with).await.unwrap().is_some());
    let files = files_of(&store, id).await;
    assert_eq!(files.len(), 2);
    assert!(
        files
            .iter()
            .all(|file| file.hidden.is_none() && !file.asks())
    );
    let asks = naming(&store, "with", HiddenFate::Asks);
    store.add_draft_file(id, asks).await.unwrap();
    assert_eq!(
        files_of(&store, id)
            .await
            .iter()
            .filter(|file| file.asks())
            .count(),
        1
    );

    // What becomes of them and how many they are stand together or not at all.
    for wrong in [
        "hidden = 'asks', hidden_count = NULL",
        "hidden = NULL, hidden_count = 2",
        "hidden = 'asks', hidden_count = 0",
        "hidden = 'other', hidden_count = 2",
    ] {
        let set = store.call(move |connection, path| {
            crate::db::Db::new(connection, path).run(&format!("UPDATE draft_files SET {wrong}"), [])
        });
        assert!(set.await.is_err(), "{wrong}");
    }
}

#[tokio::test]
async fn a_copy_without_them_takes_the_place_of_the_one_with_them() {
    let (_root, store) = store().await;
    let account = account(&store, 1).await;
    let id = store.add_draft(new(account, "k")).await.unwrap();
    let with = naming(&store, "with", HiddenFate::Asks);
    let old = store.add_draft_file(id, with).await.unwrap().unwrap();
    let stored = files_of(&store, id).await[0].stored.clone();

    let without = |text: &str| naming(&store, text, HiddenFate::TakenOut);
    // It has another copy by now, or is in no such draft: nothing changes, and nothing is left on the disk.
    let other = Some("another".to_owned());
    let put = store.put_without_hidden(id, (old, other), without("no"));
    assert_eq!(put.await.unwrap(), None);
    let put = store.put_without_hidden(id, (old + 1, stored.clone()), without("no"));
    assert_eq!(put.await.unwrap(), None);
    assert_eq!(
        (files_of(&store, id).await.len(), copies_on_disk(&store)),
        (1, 1)
    );

    let put = store.put_without_hidden(id, (old, stored.clone()), without("less"));
    let new = put.await.unwrap().unwrap();
    assert_ne!(new, old);
    let files = files_of(&store, id).await;
    assert_eq!((files.len(), files[0].id), (1, new));
    assert_eq!(files[0].hidden.unwrap().fate, HiddenFate::TakenOut);
    assert_ne!(files[0].stored, stored);
    // Nobody can read the old one any more.
    assert_eq!(copies_on_disk(&store), 1);
    let put = store.put_without_hidden(id, (old, stored), without("again"));
    assert_eq!(put.await.unwrap(), None);
    assert_eq!(copies_on_disk(&store), 1);
}
