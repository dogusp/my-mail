use my_mail_model::{NewAccount, SafeFileName};
use tempfile::TempDir;

use super::*;
use crate::{
    DraftRow, DraftText, DraftWriting, NewDraft, NewDraftFile, Origin, Protection, ServerCopy,
};

struct Bench {
    _root: TempDir,
    store: Store,
    account: AccountId,
}

fn name(of: &str) -> InternetId {
    InternetId::new(&format!("{of}@example.com")).unwrap()
}

fn at(id: &str) -> ServerId {
    id.parse().unwrap()
}

fn version(of: &str, revision: i64, files: &[i64]) -> NewDraftCopy {
    NewDraftCopy {
        internet_id: name(of),
        size: 40,
        revision,
        files: files.to_vec(),
        is_readable: true,
        remote: None,
    }
}

fn seen(id: &str) -> SeenDraftCopy {
    SeenDraftCopy {
        server_id: at(id),
        size: 44,
        remote: None,
    }
}

impl Bench {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let account = Self::account(&store, 1).await;
        Self {
            _root: root,
            store,
            account,
        }
    }

    async fn account(store: &Store, number: u8) -> AccountId {
        let new = NewAccount::microsoft(
            my_mail_model::IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: my_mail_model::ObjectId::from_bytes([number; 16]).unwrap(),
            },
            format!("me{number}@example.com").parse().unwrap(),
            my_mail_model::DisplayName::new("Me"),
            my_mail_model::AppRegistration::MyMail,
        );
        store.add_account(new).await.unwrap().id
    }

    fn new_draft(&self, key: &str, server: Option<&str>) -> NewDraft {
        NewDraft {
            account: self.account,
            key: key.to_owned(),
            fields: "{}".to_owned(),
            body: "<p>text</p>".to_owned(),
            server: server.map(|id| ServerCopy {
                id: at(id),
                seen_at: None,
                seen: None,
            }),
        }
    }

    async fn draft(&self) -> DraftId {
        let new = self.new_draft("k", None);
        self.store.add_draft(new).await.unwrap()
    }

    async fn row(&self, draft: DraftId) -> DraftRow {
        self.store.draft(draft).await.unwrap().unwrap()
    }

    async fn asks(&self, draft: DraftId, copy: NewDraftCopy) -> i64 {
        let asked = self.store.ask_draft_copy(draft, self.account, copy).await;
        asked.unwrap().unwrap()
    }

    async fn is_there(&self, copy: i64, id: &str, stays: bool) {
        let before = if stays {
            DraftBefore::Stays
        } else {
            DraftBefore::Done
        };
        let there = self.store.draft_copy_there(copy, seen(id), before);
        there.await.unwrap();
    }

    /// What is known of the versions: how far each is, and its id.
    async fn states(&self, draft: DraftId) -> Vec<(DraftCopyState, Option<String>)> {
        let copies = self.row(draft).await.copies;
        let copies = copies.into_iter();
        copies
            .map(|copy| (copy.state, copy.server_id.map(|id| id.as_str().to_owned())))
            .collect()
    }

    async fn is_not_on_server(&self, draft: DraftId) -> bool {
        let lost = self.store.not_on_server(self.account).await.unwrap();
        lost.drafts.contains(&draft)
    }
}

use DraftCopyState::{Asked, Leaving, There};

#[tokio::test]
async fn a_version_is_noted_before_it_is_there() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let copy = bench.asks(draft, version("one", 1, &[])).await;
    let row = bench.row(draft).await;
    assert_eq!((row.copies[0].state, &row.server), (Asked, &None));
    assert_eq!(row.copies[0].internet_id, name("one"));
    assert!(bench.is_not_on_server(draft).await);

    bench.is_there(copy, "m1", false).await;
    let row = bench.row(draft).await;
    assert_eq!(row.server.unwrap().id, at("m1"));
    assert_eq!(row.saved_revision, 1);
    assert!(row.saved_at.is_some());
    assert_eq!((row.copies[0].state, row.copies[0].size), (There, 44));
    assert!(!bench.is_not_on_server(draft).await);
}

#[tokio::test]
async fn the_version_before_goes_or_is_still_to_be_removed() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let first = bench.asks(draft, version("one", 1, &[])).await;
    bench.is_there(first, "m1", false).await;
    let second = bench.asks(draft, version("two", 1, &[])).await;
    bench.is_there(second, "m2", true).await;
    let left = vec![
        (Leaving, Some("m1".to_owned())),
        (There, Some("m2".to_owned())),
    ];
    assert_eq!(bench.states(draft).await, left);
    // One that is still to be removed is something to do there.
    assert!(bench.is_not_on_server(draft).await);
    // Whoever opens it from a list that is a moment old gets the draft.
    let known = bench.store.draft_of_message(bench.account, at("m1")).await;
    assert_eq!(known.unwrap(), Some(draft));

    bench.store.forget_draft_copy(first).await.unwrap();
    assert!(!bench.is_not_on_server(draft).await);
    let third = bench.asks(draft, version("three", 1, &[])).await;
    bench.is_there(third, "m3", false).await;
    let there = vec![(There, Some("m3".to_owned()))];
    assert_eq!(bench.states(draft).await, there);
}

#[tokio::test]
async fn an_older_version_that_is_found_late_takes_no_place() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let old = bench.asks(draft, version("one", 1, &[])).await;
    assert!(bench.store.renew_draft(draft).await.unwrap());
    let new = bench.asks(draft, version("two", 2, &[])).await;
    bench.is_there(new, "m2", false).await;
    bench.is_there(old, "m1", true).await;
    let left = vec![
        (Leaving, Some("m1".to_owned())),
        (There, Some("m2".to_owned())),
    ];
    assert_eq!(bench.states(draft).await, left);
    let row = bench.row(draft).await;
    assert_eq!((row.saved_revision, row.server.unwrap().id), (2, at("m2")));
}

#[tokio::test]
async fn what_is_not_there_any_more_makes_it_a_draft_of_this_computer() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let copy = bench.asks(draft, version("one", 1, &[])).await;
    bench.is_there(copy, "m1", false).await;
    bench.store.forget_draft_copy(copy).await.unwrap();
    let row = bench.row(draft).await;
    assert_eq!(
        (row.server, row.saved_revision, row.saved_at),
        (None, 0, None)
    );
    // One that never arrived changes nothing.
    let copy = bench.asks(draft, version("two", 1, &[])).await;
    bench.is_there(copy, "m2", false).await;
    let lost = bench.asks(draft, version("three", 2, &[])).await;
    bench.store.forget_draft_copy(lost).await.unwrap();
    assert_eq!(bench.row(draft).await.server.unwrap().id, at("m2"));
}

#[tokio::test]
async fn nothing_is_asked_for_a_draft_that_is_gone_or_elsewhere() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let second = Bench::account(&bench.store, 2).await;
    let asked = bench
        .store
        .ask_draft_copy(draft, second, version("one", 1, &[]));
    assert_eq!(asked.await.unwrap(), None);
    bench.store.delete_draft(draft).await.unwrap();
    let asked = bench
        .store
        .ask_draft_copy(draft, bench.account, version("one", 1, &[]));
    assert_eq!(asked.await.unwrap(), None);
}

/// The server's copy has other files than the draft: it is not on the server as it is here, and not tidied up.
#[tokio::test]
async fn a_file_more_or_less_makes_the_version_an_old_one() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let file = |name: &str| NewDraftFile {
        name: SafeFileName::new(name),
        media_type: String::new(),
        size: 3,
        content_id: None,
        copy: None,
        sealed_for: None,
        server_id: None,
        origin: None,
        hidden: None,
    };
    let add = async |name| {
        let added = bench.store.add_draft_file(draft, file(name)).await;
        added.unwrap().unwrap()
    };
    let (one, two) = (add("a.txt").await, add("b.txt").await);
    let copy = bench.asks(draft, version("one", 1, &[one])).await;
    bench.is_there(copy, "m1", false).await;
    assert!(bench.is_not_on_server(draft).await);
    let late = Timestamp::from_unix_millis(i64::MAX);
    bench.store.tidy_drafts(late, Vec::new()).await.unwrap();
    let row = bench.row(draft).await;
    assert!(!bench.store.give_way(&row).await.unwrap());

    let copy = bench.asks(draft, version("two", 1, &[one, two])).await;
    bench.is_there(copy, "m2", false).await;
    assert_eq!(bench.row(draft).await.copies[0].files, [one, two]);
    assert!(!bench.is_not_on_server(draft).await);
    bench.store.delete_draft_file(two).await.unwrap();
    assert!(bench.is_not_on_server(draft).await);
    let copy = bench.asks(draft, version("three", 1, &[one])).await;
    bench.is_there(copy, "m3", false).await;
    bench.store.tidy_drafts(late, Vec::new()).await.unwrap();
    assert_eq!(bench.store.draft(draft).await.unwrap(), None);
}

#[tokio::test]
async fn a_draft_that_moves_leaves_every_version_behind() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let second = Bench::account(&bench.store, 2).await;
    // Even one that nobody knows the fate of.
    assert!(bench.store.renew_draft(draft).await.unwrap());
    let copy = bench.asks(draft, version("one", 2, &[])).await;
    let moved = bench.store.move_draft(draft, second, "k2".to_owned()).await;
    let left = moved.unwrap().unwrap();
    assert_eq!(bench.states(draft).await, []);
    assert_eq!(bench.states(left).await, [(Asked, None)]);
    let row = bench.row(left).await;
    assert_eq!((row.left_for, row.dropped), (Some(draft), true));
    assert_eq!((row.copies[0].id, row.account), (copy, bench.account));
    // It is found there after all.
    bench.is_there(copy, "m1", true).await;
    assert_eq!(bench.states(left).await, [(There, Some("m1".to_owned()))]);
}

/// Another device's version stays as it is; what is ours and still to be removed is not forgotten with it.
#[tokio::test]
async fn a_draft_that_is_parted_forgets_only_what_is_there() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    for (name, id) in [("one", "m1"), ("two", "m2")] {
        let copy = bench.asks(draft, version(name, 1, &[])).await;
        bench.is_there(copy, id, true).await;
    }
    let parted = bench
        .store
        .part_draft(draft, bench.account, "k2".to_owned());
    parted.await.unwrap();
    let left = vec![(Leaving, Some("m1".to_owned()))];
    assert_eq!(bench.states(draft).await, left);
    assert_eq!(bench.row(draft).await.server, None);
}

#[tokio::test]
async fn a_sent_draft_leaves_its_versions_to_one_that_is_thrown_away() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let leave = async || {
        let left = bench.store.leave_draft_copies(
            draft,
            "k2".to_owned(),
            "{\"subject\":\"s\"}".to_owned(),
        );
        left.await.unwrap()
    };
    assert_eq!(leave().await, None);
    let copy = bench.asks(draft, version("one", 1, &[])).await;
    bench.is_there(copy, "m1", false).await;
    let left = leave().await.unwrap();
    let row = bench.row(left).await;
    assert!(row.dropped && row.left_for.is_none());
    assert_eq!(row.server.unwrap().id, at("m1"));
    assert_eq!(bench.states(left).await, [(There, Some("m1".to_owned()))]);
    let row = bench.row(draft).await;
    assert_eq!((row.server, row.copies.len()), (None, 0));
    assert!(bench.is_not_on_server(left).await);
}

#[tokio::test]
async fn an_opened_draft_is_kept_with_its_files_or_not_at_all() {
    let bench = Bench::new().await;
    let file = |name: &str| NewDraftFile {
        name: SafeFileName::new(name),
        media_type: String::new(),
        size: 3,
        content_id: None,
        copy: None,
        sealed_for: None,
        server_id: None,
        origin: Some(Origin {
            account: bench.account,
            message: at("m1"),
            attachment: at("2"),
        }),
        hidden: None,
    };
    let new = bench.new_draft("k", Some("m1"));
    let files = vec![file("a.txt"), file("b.txt")];
    let opened = bench
        .store
        .add_opened_draft(new, files, version("theirs", 0, &[]));
    let draft = opened.await.unwrap();
    let row = bench.row(draft).await;
    let ids: Vec<i64> = row.files.iter().map(|file| file.id).collect();
    assert_eq!((ids.len(), &row.copies[0].files), (2, &ids));
    assert_eq!((row.copies[0].state, row.copies[0].revision), (There, 1));
    assert!(!bench.is_not_on_server(draft).await);

    // The same message once more: nothing of the second stays.
    let new = bench.new_draft("k2", Some("m1"));
    let again = bench
        .store
        .add_opened_draft(new, vec![file("a.txt")], version("theirs", 0, &[]));
    assert!(again.await.is_err());
    assert_eq!(bench.store.drafts().await.unwrap().len(), 1);
}

#[tokio::test]
async fn where_a_draft_stands_at_gmail_is_kept() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let copy = bench.asks(draft, version("one", 1, &[])).await;
    let set = bench.store.set_draft_copy_remote(copy, "asked".to_owned());
    assert!(set.await.unwrap());
    assert_eq!(
        bench.row(draft).await.copies[0].remote.as_deref(),
        Some("asked")
    );
    let set = bench
        .store
        .set_draft_copy_remote(copy + 1, "asked".to_owned());
    assert!(!set.await.unwrap());
    let there = SeenDraftCopy {
        remote: Some("there".to_owned()),
        ..seen("m1")
    };
    bench
        .store
        .draft_copy_there(copy, there, DraftBefore::Done)
        .await
        .unwrap();
    assert_eq!(
        bench.row(draft).await.copies[0].remote.as_deref(),
        Some("there")
    );
    // Without a parcel nothing goes over to one.
    let given = bench.store.draft_copies_to_parcel(1, "there".to_owned());
    assert!(!given.await.unwrap());
    assert_eq!(bench.row(draft).await.copies.len(), 1);
}

#[tokio::test]
async fn a_version_is_known_by_its_name_and_its_size() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let find = async |of: &str, size| {
        let known = bench.store.draft_of_version(bench.account, name(of), size);
        known.await.unwrap()
    };
    let copy = bench.asks(draft, version("one", 1, &[])).await;
    assert_eq!(
        find("one", 44).await,
        Some(draft),
        "nobody knows its size there"
    );
    bench.is_there(copy, "m1", false).await;
    assert_eq!(find("one", 44).await, Some(draft));
    // Another program changed it and left it its name.
    assert_eq!(find("one", 45).await, None);
    assert_eq!(find("two", 44).await, None);
}

/// Only what is gone is forgotten. What may still be there of others is looked after.
#[tokio::test]
async fn a_draft_that_is_gone_there_is_one_of_this_computer_and_that_is_known() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let first = bench.asks(draft, version("one", 1, &[])).await;
    bench.is_there(first, "m1", false).await;
    let second = bench.asks(draft, version("two", 1, &[])).await;
    bench.is_there(second, "m2", true).await;
    let third = bench.asks(draft, version("three", 1, &[])).await;
    bench.asks(draft, version("four", 1, &[])).await;
    assert!(!bench.row(draft).await.was_gone);
    let gone = bench.store.draft_copies_gone(draft, vec![second, third]);
    gone.await.unwrap();
    let row = bench.row(draft).await;
    assert!(row.was_gone);
    assert_eq!(
        (row.server, row.saved_revision, row.saved_at),
        (None, 0, None)
    );
    let left = vec![(Leaving, Some("m1".to_owned())), (Asked, None)];
    assert_eq!(bench.states(draft).await, left);
    assert!(bench.is_not_on_server(draft).await);
    bench.store.draft_gone_was_told(draft).await.unwrap();
    assert!(!bench.row(draft).await.was_gone);
}

#[tokio::test]
async fn that_the_one_before_was_gone_is_written_down_with_the_new_one() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let first = bench.asks(draft, version("one", 1, &[])).await;
    bench.is_there(first, "m1", false).await;
    let second = bench.asks(draft, version("two", 1, &[])).await;
    let there = bench
        .store
        .draft_copy_there(second, seen("m2"), DraftBefore::Gone);
    there.await.unwrap();
    assert!(bench.row(draft).await.was_gone);
    let there = vec![(There, Some("m2".to_owned()))];
    assert_eq!(bench.states(draft).await, there);
    // The server has all of it, and it stays here for what is to be said of it.
    let late = Timestamp::from_unix_millis(i64::MAX);
    bench.store.tidy_drafts(late, Vec::new()).await.unwrap();
    let row = bench.row(draft).await;
    assert!(!bench.store.give_way(&row).await.unwrap());
    // It goes with the draft, wherever that is.
    let account = Bench::account(&bench.store, 2).await;
    let moved = bench.store.move_draft(draft, account, "k2".to_owned());
    let left = moved.await.unwrap().unwrap();
    assert!(bench.row(draft).await.was_gone && !bench.row(left).await.was_gone);
    // The one that was left behind has none of these any more.
    let gone = bench.store.draft_copies_gone(left, vec![first]);
    gone.await.unwrap();
    assert!(!bench.row(left).await.was_gone);
    bench.store.draft_was_gone(left).await.unwrap();
    assert!(bench.row(left).await.was_gone);
}

#[tokio::test]
async fn a_version_nobody_heard_of_is_somebody_elses_with_the_draft() {
    let bench = Bench::new().await;
    let draft = bench.draft().await;
    let first = bench.asks(draft, version("one", 1, &[])).await;
    bench.is_there(first, "m1", false).await;
    let second = bench.asks(draft, version("two", 1, &[])).await;
    bench.asks(draft, version("three", 1, &[])).await;
    let (account, key) = (bench.account, "k2".to_owned());
    let parted = bench
        .store
        .part_draft_from(draft, account, key, vec![second]);
    parted.await.unwrap();
    assert_eq!(bench.states(draft).await, [(Asked, None)]);
    let row = bench.row(draft).await;
    assert_eq!((row.server, row.was_gone), (None, false));
}

/// A draft that only has versions, as at a mail server, leaves them behind too, and gets no readable one while it is protected.
#[tokio::test]
async fn versions_are_left_behind_and_no_other_is_made_of_a_protected_draft() {
    for protection in [Protection::Signed, Protection::Encrypted] {
        let bench = Bench::new().await;
        let draft = bench.draft().await;
        let copy = bench.asks(draft, version("one", 1, &[])).await;
        bench.is_there(copy, "m1", true).await;
        let text = if protection == Protection::Encrypted {
            DraftText::Sealed(b"closed".to_vec())
        } else {
            DraftText::Readable("<p>x</p>".to_owned())
        };
        let new = DraftWriting {
            fields: "{}".to_owned(),
            text,
            sealed_for: None,
            protection,
            files: Vec::new(),
            key: "k2".to_owned(),
        };
        let written = bench.store.write_protected(draft, new).await;
        let left = written.unwrap().unwrap().left.unwrap();
        assert_eq!(bench.states(draft).await, []);
        assert_eq!(bench.states(left).await, [(There, Some("m1".to_owned()))]);
        let row = bench.row(left).await;
        assert!(row.erase && row.dropped && row.left_for == Some(draft));
        let asked = bench
            .store
            .ask_draft_copy(draft, bench.account, version("two", 2, &[]));
        assert_eq!(asked.await.unwrap(), None);
        // A signed one may be written while it is in the outbox, so it is only the version that is not noted.
        assert_eq!(bench.states(draft).await, []);
        // One that only its writer can read is for a draft that is encrypted, and for no other.
        let sealed = NewDraftCopy {
            is_readable: false,
            ..version("three", 2, &[])
        };
        let asked = bench.store.ask_draft_copy(draft, bench.account, sealed);
        assert_eq!(
            asked.await.unwrap().is_some(),
            protection == Protection::Encrypted
        );
    }
}

/// What is there encrypted is no version of a draft that isn't any more, and the other way round.
#[tokio::test]
async fn an_encrypted_version_is_left_behind_when_the_draft_is_not_encrypted_any_more() {
    for protection in [Protection::Signed, Protection::None] {
        let bench = Bench::new().await;
        let draft = bench.draft().await;
        let writing = |text, protection, key: &str| DraftWriting {
            fields: "{}".to_owned(),
            text,
            sealed_for: None,
            protection,
            files: Vec::new(),
            key: key.to_owned(),
        };
        let closed = DraftText::Sealed(b"closed".to_vec());
        let closed = writing(closed, Protection::Encrypted, "k2");
        let written = bench.store.write_protected(draft, closed).await;
        assert_eq!(written.unwrap().unwrap().left, None);
        let sealed = NewDraftCopy {
            is_readable: false,
            ..version("one", 2, &[])
        };
        let copy = bench.asks(draft, sealed).await;
        bench.is_there(copy, "m1", true).await;
        // Written again as it is protected, nothing is left behind.
        let closed = DraftText::Sealed(b"closed 2".to_vec());
        let closed = writing(closed, Protection::Encrypted, "k3");
        let written = bench.store.write_protected(draft, closed).await;
        assert_eq!(written.unwrap().unwrap().left, None);
        assert_eq!(bench.states(draft).await, [(There, Some("m1".to_owned()))]);

        let open = DraftText::Readable("<p>x</p>".to_owned());
        let open = writing(open, protection, "k4");
        let written = bench.store.write_protected(draft, open).await;
        let left = written.unwrap().unwrap().left.unwrap();
        assert_eq!(bench.states(draft).await, []);
        assert_eq!(bench.states(left).await, [(There, Some("m1".to_owned()))]);
        let row = bench.row(left).await;
        assert!(row.erase && row.dropped && row.left_for == Some(draft));
        assert!(!row.copies[0].is_readable);
        let row = bench.row(draft).await;
        assert_eq!((row.server, row.key.as_str()), (None, "k4"));
    }
}
