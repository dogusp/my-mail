use my_mail_model::{AccountId, DisplayName, SafeFileName, ServerId};
use rusqlite::Connection;
use tempfile::TempDir;

use super::*;
use crate::{NewDraftFile, ServerCopy};

const SECRET: &str = "<p>the-secret-words</p>";

async fn draft(server: Option<&str>) -> (TempDir, Store, DraftId) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().join("data")).await.unwrap();
    let new = my_mail_model::NewAccount::microsoft(
        my_mail_model::IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: my_mail_model::ObjectId::from_bytes([1; 16]).unwrap(),
        },
        "user1@example.com".parse().unwrap(),
        DisplayName::new("User"),
        my_mail_model::AppRegistration::MyMail,
    );
    let account: AccountId = store.add_account(new).await.unwrap().id;
    let new = NewDraft {
        account,
        key: "k".to_owned(),
        fields: "{}".to_owned(),
        body: SECRET.to_owned(),
        server: server.map(|id| ServerCopy {
            id: id.parse().unwrap(),
            seen_at: None,
            seen: None,
        }),
    };
    let id = store.add_draft(new).await.unwrap();
    (root, store, id)
}

fn copy(store: &Store, bytes: &[u8]) -> Copied {
    store
        .copy_for_draft(&mut &bytes[..], 100, &|| true)
        .unwrap()
}

const FIRST: OwnKeyId = OwnKeyId::from_bytes([1; 16]);
const SECOND: OwnKeyId = OwnKeyId::from_bytes([2; 16]);

fn from(key: OwnKeyId) -> SealedFrom {
    SealedFrom { size: 6, key }
}

fn file(copy: Option<Copied>, is_sealed: bool) -> NewDraftFile {
    NewDraftFile {
        name: SafeFileName::new("a.txt"),
        media_type: "text/plain".to_owned(),
        size: 6,
        content_id: None,
        copy,
        sealed_for: is_sealed.then_some(FIRST),
        server_id: None,
        origin: None,
        hidden: None,
    }
}

fn sealed(text: &[u8], files: Vec<FileCopy>) -> DraftWriting {
    DraftWriting {
        fields: "{\"a\":1}".to_owned(),
        text: DraftText::Sealed(text.to_vec()),
        sealed_for: Some(FIRST),
        protection: Protection::Encrypted,
        files,
        key: "k2".to_owned(),
    }
}

fn sealed_file(store: &Store, file: i64, bytes: &[u8]) -> FileCopy {
    FileCopy {
        file,
        copy: copy(store, bytes),
        sealed_from: Some(from(FIRST)),
    }
}

/// The files of the store that have these bytes anywhere.
fn with_bytes(store: &Store, bytes: &str) -> Vec<String> {
    let folder = store.path().parent().unwrap();
    let mut found = Vec::new();
    for folder in [folder.to_owned(), folder.join("drafts")] {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(read) = std::fs::read(entry.path()) else {
                continue;
            };
            if read
                .windows(bytes.len())
                .any(|some| some == bytes.as_bytes())
            {
                found.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    found
}

#[tokio::test]
async fn once_it_is_encrypted_nothing_readable_of_it_is_on_the_disk() {
    let (_root, store, id) = draft(None).await;
    let plain = file(Some(copy(&store, b"secret")), false);
    let one = store.add_draft_file(id, plain).await.unwrap().unwrap();
    assert_ne!(with_bytes(&store, "the-secret-words"), Vec::<String>::new());
    assert_ne!(with_bytes(&store, "secret"), Vec::<String>::new());

    let new = sealed(b"closed", vec![sealed_file(&store, one, b"shut")]);
    let written = store.write_protected(id, new).await.unwrap().unwrap();
    assert_eq!(written, DraftWritten { id, left: None });
    assert_eq!(with_bytes(&store, "secret"), Vec::<String>::new());
    let (row, text) = store.draft_and_text(id).await.unwrap().unwrap();
    assert_eq!(text, DraftText::Sealed(b"closed".to_vec()));
    assert_eq!(row.protection, Protection::Encrypted);
    assert_eq!(row.as_it_is().protection, Protection::Encrypted);
    assert_eq!((row.files[0].size, row.files[0].sealed_size), (6, Some(4)));
    assert_eq!(
        (row.sealed_for, row.files[0].sealed_for),
        (Some(FIRST), Some(FIRST))
    );
    // Nobody reads it as if it were readable.
    let read = store.whole_draft(id).await;
    assert!(matches!(read, Err(StoreError::DraftIsSealed)), "{read:?}");
}

/// It was saved many times before, longer and shorter: none of those versions is left either.
#[tokio::test]
async fn none_of_its_earlier_versions_is_on_the_disk_either() {
    let (_root, store, id) = draft(None).await;
    for times in [1, 3, 2, 40, 1, 2] {
        let text = "<p>the-secret-words</p>".repeat(times);
        let written = store.write_draft(id, "{}".to_owned(), Some(text));
        assert!(written.await.unwrap().is_some());
    }
    assert_ne!(with_bytes(&store, "the-secret-words"), Vec::<String>::new());
    let new = sealed(b"closed", Vec::new());
    store.write_protected(id, new).await.unwrap().unwrap();
    assert_eq!(with_bytes(&store, "the-secret-words"), Vec::<String>::new());
}

#[tokio::test]
async fn the_table_takes_nothing_readable_into_an_encrypted_draft() {
    let (_root, store, id) = draft(None).await;
    let one = store.add_draft_file(id, file(Some(copy(&store, b"secret")), false));
    let one = one.await.unwrap().unwrap();
    // A file was forgotten: all of it is as before.
    let forgotten = store
        .write_protected(id, sealed(b"closed", Vec::new()))
        .await;
    assert!(matches!(forgotten, Err(StoreError::DraftIsSealed)));
    assert_eq!(store.whole_draft(id).await.unwrap().unwrap().1, SECRET);

    let new = sealed(b"closed", vec![sealed_file(&store, one, b"shut")]);
    store.write_protected(id, new).await.unwrap().unwrap();
    let written = store.write_draft(id, "{}".to_owned(), Some("<p>open</p>".to_owned()));
    assert!(written.await.is_err());
    let added = store.add_draft_file(id, file(Some(copy(&store, b"plain!")), false));
    assert!(matches!(added.await, Err(StoreError::DraftIsSealed)));
    let missing = store.add_draft_file(id, file(None, false)).await.unwrap();
    let missing = missing.unwrap();
    let filled = store.fill_draft_file(missing, copy(&store, b"plain!"));
    assert!(matches!(filled.await, Err(StoreError::DraftIsSealed)));
    let filled = store.fill_sealed_file(missing, copy(&store, b"shut!"), from(FIRST));
    assert!(filled.await.unwrap());
    let again = store.fill_sealed_file(missing, copy(&store, b"shut!"), from(FIRST));
    assert!(!again.await.unwrap());
    // The fields alone are written as ever, and the text stays closed.
    let fields = store.write_draft(id, "{\"b\":2}".to_owned(), None);
    assert!(fields.await.unwrap().is_some());
    let (row, text) = store.draft_and_text(id).await.unwrap().unwrap();
    assert_eq!(row.fields, "{\"b\":2}");
    assert_eq!(text, DraftText::Sealed(b"closed".to_vec()));
    // Back to readable needs its files readable, too.
    let open = |files| DraftWriting {
        fields: "{}".to_owned(),
        text: DraftText::Readable(SECRET.to_owned()),
        sealed_for: None,
        protection: Protection::None,
        files,
        key: "k3".to_owned(),
    };
    let refused = store.write_protected(id, open(Vec::new())).await;
    assert!(matches!(refused, Err(StoreError::DraftIsSealed)));
    let files = [one, missing].map(|file| FileCopy {
        file,
        copy: copy(&store, b"secret"),
        sealed_from: None,
    });
    let files = files.into_iter().collect();
    store
        .write_protected(id, open(files))
        .await
        .unwrap()
        .unwrap();
    let (row, text) = store.whole_draft(id).await.unwrap().unwrap();
    assert_eq!(text, SECRET);
    assert!(
        row.files
            .iter()
            .all(|file| file.sealed_size.is_none() && file.sealed_for.is_none())
    );
    assert_eq!(row.sealed_for, None);
}

#[tokio::test]
async fn the_readable_copy_at_the_server_is_left_to_be_deleted_for_good_once() {
    let (_root, store, id) = draft(Some("m1")).await;
    let mut there = file(Some(copy(&store, b"secret")), false);
    there.server_id = Some("a1".parse::<ServerId>().unwrap());
    let one = store.add_draft_file(id, there).await.unwrap().unwrap();
    let new = sealed(b"closed", vec![sealed_file(&store, one, b"shut")]);
    let written = store.write_protected(id, new).await.unwrap().unwrap();
    let left = store.draft(written.left.unwrap()).await.unwrap().unwrap();
    assert!(left.dropped && left.erase);
    assert_eq!(left.left_for, Some(id));
    assert_eq!(left.server.unwrap().id.as_str(), "m1");
    assert!(left.files.iter().all(|file| file.stored.is_none()));
    let row = store.draft(id).await.unwrap().unwrap();
    assert_eq!(
        (row.server, row.asked, row.key.as_str()),
        (None, false, "k2")
    );
    // The next writing leaves nothing behind.
    let again = store.write_protected(id, sealed(b"closed 2", Vec::new()));
    assert_eq!(again.await.unwrap().unwrap().left, None);
}

#[tokio::test]
async fn a_new_one_can_be_encrypted_before_anything_was_written() {
    let (_root, store, id) = draft(None).await;
    let account = store.draft(id).await.unwrap().unwrap().account;
    let new = |body: &str| NewDraft {
        account,
        key: "n".to_owned(),
        fields: "{}".to_owned(),
        body: body.to_owned(),
        server: None,
    };
    let added = store.add_protected_draft(new(""), DraftText::NotYet, Protection::Encrypted);
    let new_id = added.await.unwrap();
    let (row, text) = store.draft_and_text(new_id).await.unwrap().unwrap();
    assert_eq!(
        (row.protection, text),
        (Protection::Encrypted, DraftText::NotYet)
    );
    let mut signed = sealed(b"", Vec::new());
    signed.text = DraftText::Readable("<p>x</p>".to_owned());
    signed.protection = Protection::Signed;
    let written = store
        .write_protected(new_id, signed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.whole_draft(written.id).await.unwrap().unwrap().1,
        "<p>x</p>"
    );
    assert_eq!(
        store
            .write_protected(DraftId::from_raw(99).unwrap(), sealed(b"x", Vec::new()))
            .await
            .unwrap(),
        None
    );
}

#[test]
fn no_combination_that_is_readable_and_encrypted_is_taken() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(
            "CREATE TABLE drafts (id INTEGER PRIMARY KEY, body TEXT NOT NULL DEFAULT ''); \
             CREATE TABLE draft_files (id INTEGER PRIMARY KEY);",
        )
        .unwrap();
    connection.execute_batch(SCHEMA).unwrap();
    let takes = |body: &str, sealed: Option<&[u8]>, protection: &str| {
        connection
            .execute(
                "INSERT INTO drafts (body, sealed, protection) VALUES (?1, ?2, ?3)",
                params![body, sealed, protection],
            )
            .is_ok()
    };
    assert!(takes("a", None, "none") && takes("a", None, "signed"));
    assert!(takes("", Some(b"x"), "encrypted") && takes("", None, "encrypted"));
    assert!(!takes("a", Some(b"x"), "encrypted") && !takes("a", None, "encrypted"));
    assert!(!takes("", Some(b""), "encrypted"));
    assert!(!takes("", Some(b"x"), "none") && !takes("a", Some(b"x"), "signed"));
}

/// Signed first, and encrypted after that: what the first left behind is as readable.
#[tokio::test]
async fn what_a_signed_one_left_behind_keeps_nothing_readable_once_it_is_encrypted() {
    let (_root, store, id) = draft(Some("m1")).await;
    // Its upload had no answer, so its content is kept to know it by.
    let one = store.add_draft_file(id, file(Some(copy(&store, b"secret")), false));
    let one = one.await.unwrap().unwrap();
    store.draft_file_asked(one).await.unwrap();
    let signed = DraftWriting {
        fields: "{}".to_owned(),
        text: DraftText::Readable(SECRET.to_owned()),
        sealed_for: None,
        protection: Protection::Signed,
        files: Vec::new(),
        key: "k2".to_owned(),
    };
    let written = store.write_protected(id, signed).await.unwrap().unwrap();
    let left = written.left.unwrap();
    let row = store.draft(left).await.unwrap().unwrap();
    assert!(row.dropped && row.erase, "nobody finds it in Deleted Items");
    assert!(row.files[0].stored.is_some());

    let new = sealed(b"closed", vec![sealed_file(&store, one, b"shut")]);
    store.write_protected(id, new).await.unwrap().unwrap();
    let row = store.draft(left).await.unwrap().unwrap();
    assert!(row.dropped && row.erase);
    assert!(row.files[0].stored.is_none() && row.files[0].sha256.is_none());
    assert_eq!(with_bytes(&store, "secret"), Vec::<String>::new());
}

#[tokio::test]
async fn a_file_that_is_added_sealed_is_known_as_that() {
    let (_root, store, id) = draft(None).await;
    store
        .write_protected(id, sealed(b"closed", Vec::new()))
        .await
        .unwrap()
        .unwrap();
    let added = store.add_draft_file(id, file(Some(copy(&store, b"shut")), true));
    added.await.unwrap().unwrap();
    // Without a copy nothing of it is sealed, and nobody's key opens it.
    let missing = store.add_draft_file(id, file(None, true));
    missing.await.unwrap().unwrap();
    let row = store.draft(id).await.unwrap().unwrap();
    let known: Vec<_> = row
        .files
        .iter()
        .map(|file| (file.size, file.sealed_size, file.sealed_for))
        .collect();
    assert_eq!(known, [(6, Some(4), Some(FIRST)), (6, None, None)]);
}

#[tokio::test]
async fn closed_anew_for_another_key_it_is_the_same_draft() {
    let (_root, store, id) = draft(None).await;
    let one = store.add_draft_file(id, file(Some(copy(&store, b"secret")), false));
    let one = one.await.unwrap().unwrap();
    let new = sealed(b"closed", vec![sealed_file(&store, one, b"shut")]);
    store.write_protected(id, new).await.unwrap().unwrap();
    let before = store.draft(id).await.unwrap().unwrap();
    let anew = |version, files| {
        store.reseal_draft(id, version, Some((b"closed 2".to_vec(), SECOND)), files)
    };
    let other = |bytes: &[u8]| FileCopy {
        file: one,
        copy: copy(&store, bytes),
        sealed_from: Some(from(SECOND)),
    };
    // It was written meanwhile: nothing changes, and the copy that isn't wanted goes.
    let late = anew(before.version - 1, vec![other(b"too late")]);
    assert!(!late.await.unwrap());
    assert_eq!(with_bytes(&store, "too late"), Vec::<String>::new());
    assert_eq!(store.draft(id).await.unwrap().unwrap(), before);
    // Nothing readable gets in this way either.
    let open = FileCopy {
        sealed_from: None,
        ..other(b"open")
    };
    let refused = anew(before.version, vec![open]).await;
    assert!(matches!(refused, Err(StoreError::DraftIsSealed)));

    assert!(
        anew(before.version, vec![other(b"shut two")])
            .await
            .unwrap()
    );
    let (row, text) = store.draft_and_text(id).await.unwrap().unwrap();
    assert_eq!(text, DraftText::Sealed(b"closed 2".to_vec()));
    assert_eq!(
        (row.sealed_for, row.files[0].sealed_for),
        (Some(SECOND), Some(SECOND))
    );
    assert_eq!((row.files[0].size, row.files[0].sealed_size), (6, Some(8)));
    assert_eq!(
        row.as_it_is(),
        before.as_it_is(),
        "what was agreed to is still that"
    );
    assert!(row.revision > before.revision, "the server's is an old one");
    // Only one of the two is left on the disk.
    let folder = store.path().parent().unwrap().join("drafts");
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
}

fn version(is_readable: bool) -> NewDraftCopy {
    NewDraftCopy {
        internet_id: my_mail_model::InternetId::new("v1@example.com").unwrap(),
        size: 40,
        revision: 7,
        files: vec![99],
        is_readable,
        remote: Some("seen".to_owned()),
    }
}

/// An encrypted draft at a server, opened on another computer.
#[tokio::test]
async fn one_that_was_opened_from_the_server_is_never_here_readable() {
    let (_root, store, id) = draft(None).await;
    let account = store.draft(id).await.unwrap().unwrap().account;
    let new = |body: &str| NewDraft {
        account,
        key: "n".to_owned(),
        fields: "{}".to_owned(),
        body: body.to_owned(),
        server: Some(ServerCopy {
            id: "m1".parse().unwrap(),
            seen_at: None,
            seen: None,
        }),
    };
    let text = || (b"closed".to_vec(), FIRST);
    let count = async || store.drafts().await.unwrap().len();
    let before = count().await;
    // Something of it is readable, or without its content: nothing is written, and no copy stays.
    for (body, files, is_readable) in [
        ("<p>x</p>", Vec::new(), false),
        ("", Vec::new(), true),
        ("", vec![file(Some(copy(&store, b"plain!")), false)], false),
        ("", vec![file(None, true)], false),
    ] {
        let added =
            store.add_opened_sealed_draft(new(body), text(), files, version(is_readable), |_| {
                String::new()
            });
        assert!(matches!(added.await, Err(StoreError::DraftIsSealed)));
    }
    assert_eq!(count().await, before);
    assert_eq!(with_bytes(&store, "plain!"), Vec::<String>::new());

    let files = vec![
        file(Some(copy(&store, b"shut")), true),
        file(Some(copy(&store, b"shut two")), true),
    ];
    let added = store.add_opened_sealed_draft(new(""), text(), files, version(false), |files| {
        format!("{files:?}")
    });
    let id = added.await.unwrap();
    let (row, text) = store.draft_and_text(id).await.unwrap().unwrap();
    assert_eq!(text, DraftText::Sealed(b"closed".to_vec()));
    assert_eq!(
        (row.protection, row.sealed_for),
        (Protection::Encrypted, Some(FIRST))
    );
    let sizes: Vec<_> = row
        .files
        .iter()
        .map(|file| (file.size, file.sealed_size, file.sealed_for))
        .collect();
    assert_eq!(
        sizes,
        [(6, Some(4), Some(FIRST)), (6, Some(8), Some(FIRST))]
    );
    // The server has all of it: this revision and these files.
    let ids: Vec<_> = row.files.iter().map(|file| file.id).collect();
    assert_eq!(row.fields, format!("{ids:?}"));
    let there = &row.copies[0];
    assert_eq!((&there.files, there.revision), (&ids, row.revision));
    assert!(!there.is_readable && row.saved_revision == row.revision);
    // Tidying leaves it, by which it is known that its key is needed.
    let later = Timestamp::from_unix_millis(i64::MAX);
    store.tidy_drafts(later, Vec::new()).await.unwrap();
    assert!(store.draft(id).await.unwrap().is_some());

    // Nobody knows the account: the copies go again.
    let stranger = NewDraft {
        account: AccountId::random(),
        ..new("")
    };
    let files = vec![file(Some(copy(&store, b"lost words")), true)];
    let text = (b"closed".to_vec(), FIRST);
    let added =
        store.add_opened_sealed_draft(stranger, text, files, version(false), |_| String::new());
    assert!(matches!(added.await, Err(StoreError::NotFound { .. })));
    assert_eq!(with_bytes(&store, "lost words"), Vec::<String>::new());
}

#[tokio::test]
async fn one_that_is_readable_is_not_closed_that_way() {
    let (_root, store, id) = draft(None).await;
    let version = store.draft(id).await.unwrap().unwrap().version;
    let anew = store.reseal_draft(id, version, Some((b"closed".to_vec(), SECOND)), Vec::new());
    assert!(!anew.await.unwrap());
    assert_eq!(store.whole_draft(id).await.unwrap().unwrap().1, SECRET);
}

#[tokio::test]
async fn one_that_was_held_back_stays_until_the_user_heard_of_it() {
    let (_root, store, id) = draft(None).await;
    let row = async || store.draft(id).await.unwrap().unwrap();
    assert!(!row().await.held_back);
    let version = row().await.version;
    store.draft_was_held_back(id).await.unwrap();
    assert!(row().await.held_back);
    assert_eq!(row().await.version, version, "it is the same draft");
    let written = store.write_draft(id, "{}".to_owned(), Some("<p>more</p>".to_owned()));
    written.await.unwrap();
    assert!(row().await.held_back);
    store.draft_held_back_was_told(id).await.unwrap();
    assert!(!row().await.held_back);
}

/// The server has all of it and nobody changed it for long: it would be tidied up, and the button that opens it would find nothing.
#[tokio::test]
async fn one_that_was_held_back_is_not_tidied_up() {
    let (_root, store, id) = draft(Some("m1")).await;
    let revision = store.draft(id).await.unwrap().unwrap().revision;
    store
        .call(move |connection, path| {
            Db::new(connection, path)
                .run("UPDATE drafts SET saved_revision = ?1", [revision])
                .map(|_| ())
        })
        .await
        .unwrap();
    store.draft_was_held_back(id).await.unwrap();
    let later = Timestamp::from_unix_millis(i64::MAX);
    store.tidy_drafts(later, Vec::new()).await.unwrap();
    assert!(store.draft(id).await.unwrap().is_some());
    store.draft_held_back_was_told(id).await.unwrap();
    store.tidy_drafts(later, Vec::new()).await.unwrap();
    assert!(store.draft(id).await.unwrap().is_none());
}
