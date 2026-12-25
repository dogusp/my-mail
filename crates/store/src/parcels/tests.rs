use my_mail_model::NewAccount;
use tempfile::TempDir;

use super::*;
use crate::{NewDraft, NewDraftFile};

struct Bench {
    _root: TempDir,
    store: Store,
    account: AccountId,
    draft: DraftId,
}

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn id(name: &str) -> InternetId {
    InternetId::new(&format!("{name}@example.com")).unwrap()
}

/// The outbox says this of what is `agreed`.
fn order(state: &str, agreed: &Agreed) -> OutboxRow {
    OutboxRow {
        state: state.to_owned(),
        attempts: 1,
        counted: 1,
        unanswered: false,
        uploads_pending: false,
        queued_at: at(9),
        agreed: agreed.clone(),
    }
}

impl Bench {
    /// A mail in the outbox, which goes as it is.
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let new = NewAccount::microsoft(
            my_mail_model::IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: my_mail_model::ObjectId::from_bytes([1; 16]).unwrap(),
            },
            "me@example.com".parse().unwrap(),
            my_mail_model::DisplayName::new("Me"),
            my_mail_model::AppRegistration::MyMail,
        );
        let account = store.add_account(new).await.unwrap().id;
        let draft = Self::draft_of(&store, account, "k").await;
        let bench = Self {
            _root: root,
            store,
            account,
            draft,
        };
        bench.queue("queued").await;
        bench
    }

    async fn draft_of(store: &Store, account: AccountId, key: &str) -> DraftId {
        let new = NewDraft {
            account,
            key: key.to_owned(),
            fields: "{}".to_owned(),
            body: "<p>Hello</p>".to_owned(),
            server: None,
        };
        store.add_draft(new).await.unwrap()
    }

    async fn agreed(&self) -> Agreed {
        self.store
            .draft(self.draft)
            .await
            .unwrap()
            .unwrap()
            .as_it_is()
    }

    async fn queue(&self, state: &str) {
        let row = order(state, &self.agreed().await);
        assert!(self.store.write_outbox(self.draft, row).await.unwrap());
    }

    fn bytes(&self, text: &str) -> NewBytes {
        let file = self
            .store
            .copy_for_draft(&mut text.as_bytes(), 1000, &|| true);
        NewBytes {
            file: file.unwrap(),
            sha256: [7; 32],
        }
    }

    fn parcel(&self, name: &str) -> NewParcel {
        NewParcel {
            protection: Protection::None,
            internet_id: id(name),
            written_at: at(5000),
            offset_minutes: -210,
            sender: "me@example.com".parse().unwrap(),
            recipients: vec![
                "bo@example.org".parse().unwrap(),
                "di@example.org".parse().unwrap(),
            ],
            bytes: self.bytes(name),
            is_8bit: true,
            is_international: false,
            for_sent: Some(self.bytes("with Bcc")),
        }
    }

    /// Sealed as these.
    async fn seal(&self, names: &[&str]) -> bool {
        let parcels = names.iter().map(|name| self.parcel(name)).collect();
        let agreed = self.agreed().await;
        self.store.seal(self.draft, agreed, parcels).await.unwrap()
    }

    async fn parcels(&self) -> Vec<ParcelRow> {
        self.store.draft(self.draft).await.unwrap().unwrap().parcels
    }

    /// Its first parcel is being sent, and nobody can know any more.
    async fn marked() -> (Self, i64) {
        Self::marked_at(Some("remote")).await
    }

    /// The same, where nothing or this was laid down at the provider.
    async fn marked_at(remote: Option<&str>) -> (Self, i64) {
        let bench = Self::new().await;
        assert!(bench.seal(&["one"]).await);
        let id = bench.parcels().await[0].id;
        bench.queue("sending:1").await;
        assert!(bench.mark_at(id, "sending:1", remote).await);
        (bench, id)
    }

    async fn mark(&self, id: i64, state: &str) -> bool {
        self.mark_at(id, state, Some("remote")).await
    }

    async fn mark_at(&self, id: i64, state: &str, remote: Option<&str>) -> bool {
        let order = order(state, &self.agreed().await);
        let end = SentEnd {
            folder: "sent".parse().unwrap(),
            numbers: Some((4, 19)),
        };
        let marked = self
            .store
            .mark_parcel(id, order, Some(end), remote.map(str::to_owned));
        marked.await.unwrap()
    }

    async fn settle(&self, state: &str, id: i64, end: ParcelEnd) {
        let order = order(state, &self.agreed().await);
        let settled = self
            .store
            .settle_parcels(self.draft, order, vec![(id, end)]);
        assert!(settled.await.unwrap());
    }

    fn files(&self) -> usize {
        let directory = self.store.path().parent().unwrap().join("drafts");
        std::fs::read_dir(directory).map_or(0, Iterator::count)
    }

    async fn sql(&self, sql: &'static str) -> Vec<String> {
        let rows = self
            .store
            .call(move |connection, path| Db::new(connection, path).all(sql, [], |row| row.get(0)));
        rows.await.unwrap()
    }

    async fn state(&self) -> Option<String> {
        let row = self.store.draft(self.draft).await.unwrap()?;
        row.outbox.map(|order| order.state)
    }

    async fn is_refused(&self) -> bool {
        let before = (self.parcels().await, self.state().await, self.files());
        let left = self.store.leave_outbox(self.draft).await;
        let is_refused = matches!(left, Err(StoreError::MayBeOut { draft }) if draft == self.draft);
        if is_refused {
            assert_eq!(
                (self.parcels().await, self.state().await, self.files()),
                before
            );
        }
        is_refused
    }
}

#[tokio::test]
async fn what_is_sealed_is_read_as_it_was_written() {
    let bench = Bench::new().await;
    let agreed = bench.agreed().await;
    let (one, two) = (bench.parcel("one"), bench.parcel("two"));
    let files = [
        one.bytes.file.name().to_owned(),
        one.for_sent.as_ref().unwrap().file.name().to_owned(),
    ];
    assert!(
        bench
            .store
            .seal(bench.draft, agreed.clone(), vec![one, two])
            .await
            .unwrap()
    );
    let there = bench.parcels().await;
    assert_eq!(there.len(), 2);
    let first = &there[0];
    let expected = ParcelRow {
        id: first.id,
        made_of: agreed,
        internet_id: id("one"),
        written_at: at(5000),
        offset_minutes: -210,
        sender: "me@example.com".parse().unwrap(),
        recipients: vec![
            "bo@example.org".parse().unwrap(),
            "di@example.org".parse().unwrap(),
        ],
        bytes: ParcelBytes {
            file: files[0].clone(),
            size: 3,
            sha256: [7; 32],
        },
        is_8bit: true,
        is_international: false,
        for_sent: Some(ParcelBytes {
            file: files[1].clone(),
            size: 8,
            sha256: [7; 32],
        }),
        state: ParcelState::Waiting,
        marked_at: None,
        may_be_out: false,
        refused: None,
        sent_end: None,
        remote: None,
        looks: 0,
        next_look_at: None,
        copy: SentCopy {
            state: CopyState::None,
            tries: 0,
            id: None,
            is_ours: false,
        },
        told: false,
    };
    assert_eq!(*first, expected);
    assert!(first.is_certainly_here());
    assert_eq!(there[1].internet_id, id("two"));
    assert_eq!(bench.files(), 4);
    // An answer from somebody in Bcc leads to the mail; the first is found by its own name.
    let store = &bench.store;
    assert_eq!(
        store.first_id_of(bench.account, id("two")).await.unwrap(),
        Some(id("one"))
    );
    assert_eq!(
        store.first_id_of(bench.account, id("one")).await.unwrap(),
        None
    );
    let other = AccountId::random();
    assert_eq!(store.first_id_of(other, id("two")).await.unwrap(), None);
    let (draft, row) = store
        .parcel_by_internet_id(bench.account, id("two"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((draft, &row), (Some(bench.draft), &there[1]));
    assert_eq!(
        store.parcel_by_internet_id(other, id("two")).await.unwrap(),
        None
    );
    // Nothing of it is said by accident.
    let said = format!("{there:?} {:?}", bench.parcel("three"));
    for secret in ["example", "file-", "7, 7"] {
        assert!(!said.contains(secret), "{said}");
    }
}

#[tokio::test]
async fn nothing_is_sealed_that_is_not_agreed_to() {
    // Each of these, and what is agreed to is another thing.
    let changes: [fn(&mut Agreed); 4] = [
        |agreed| agreed.version += 1,
        |agreed| agreed.account = AccountId::random(),
        |agreed| agreed.files.push(77),
        |agreed| agreed.protection = Protection::Signed,
    ];
    for change in changes {
        let bench = Bench::new().await;
        let mut agreed = bench.agreed().await;
        change(&mut agreed);
        let mut parcel = bench.parcel("one");
        parcel.protection = agreed.protection;
        let sealed = bench
            .store
            .seal(bench.draft, agreed.clone(), vec![parcel])
            .await;
        assert!(!sealed.unwrap(), "{agreed:?}");
        assert_eq!((bench.parcels().await, bench.files()), (vec![], 0));
        // Also when only the outbox says so, and the draft is as it was.
        assert!(
            bench
                .store
                .write_outbox(bench.draft, order("queued", &agreed))
                .await
                .unwrap()
        );
        let sealed = bench
            .store
            .seal(bench.draft, bench.agreed().await, vec![bench.parcel("one")]);
        assert!(!sealed.await.unwrap(), "{agreed:?}");
        assert_eq!(bench.files(), 0);
    }
    let bench = Bench::new().await;
    let agreed = bench.agreed().await;
    // One that is protected otherwise than was said; none; after a change; thrown away; and out of the outbox.
    let mut signed = bench.parcel("one");
    signed.protection = Protection::Signed;
    assert!(
        !bench
            .store
            .seal(bench.draft, agreed.clone(), vec![signed])
            .await
            .unwrap()
    );
    assert!(
        !bench
            .store
            .seal(bench.draft, agreed.clone(), vec![])
            .await
            .unwrap()
    );
    bench.store.drop_draft(bench.draft, true).await.unwrap();
    assert!(!bench.seal(&["one"]).await);
    bench.store.drop_draft(bench.draft, false).await.unwrap();
    bench
        .store
        .write_draft(bench.draft, "{}".to_owned(), None)
        .await
        .unwrap();
    assert!(
        !bench
            .store
            .seal(bench.draft, agreed.clone(), vec![bench.parcel("one")])
            .await
            .unwrap()
    );
    bench.store.leave_outbox(bench.draft).await.unwrap();
    assert!(!bench.seal(&["one"]).await);
    assert_eq!((bench.parcels().await, bench.files()), (vec![], 0));
    // What was agreed to encrypted is sealed so.
    let encrypted = Agreed {
        protection: Protection::Encrypted,
        ..bench.agreed().await
    };
    bench
        .store
        .write_outbox(bench.draft, order("queued", &encrypted))
        .await
        .unwrap();
    let mut parcel = bench.parcel("one");
    parcel.protection = Protection::Encrypted;
    assert!(
        bench
            .store
            .seal(bench.draft, encrypted.clone(), vec![parcel])
            .await
            .unwrap()
    );
    assert_eq!(bench.parcels().await[0].made_of, encrypted);
}

/// A file that was attached is agreed to by its number; one that was taken out is not.
#[tokio::test]
async fn the_files_are_part_of_what_is_agreed_to() {
    let bench = Bench::new().await;
    let file = NewDraftFile {
        name: my_mail_model::SafeFileName::new("a.txt"),
        media_type: String::new(),
        size: 4,
        content_id: None,
        sealed_for: None,
        copy: None,
        server_id: None,
        origin: None,
        hidden: None,
    };
    let number = bench
        .store
        .add_draft_file(bench.draft, file)
        .await
        .unwrap()
        .unwrap();
    assert!(!bench.seal(&["one"]).await, "the outbox does not have it");
    bench.queue("queued").await;
    assert!(bench.seal(&["one"]).await);
    assert_eq!(bench.parcels().await[0].made_of.files, [number]);
}

/// Sealing once more leaves nothing of the first: not a file, not a name.
#[tokio::test]
async fn sealing_again_takes_the_place_of_what_did_not_leave() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one", "two"]).await);
    assert!(bench.seal(&["three", "four"]).await);
    let there = bench.parcels().await;
    let names: Vec<_> = there.iter().map(|one| one.internet_id.clone()).collect();
    assert_eq!((names, bench.files()), (vec![id("three"), id("four")], 4));
    assert_eq!(
        bench.sql("SELECT internet_id FROM parcel_ids").await,
        ["four@example.com"]
    );
    // One that may be out stays, and nothing takes its place.
    bench.queue("sending:1").await;
    assert!(bench.mark(there[0].id, "sending:1").await);
    assert!(!bench.seal(&["five"]).await);
    assert_eq!((bench.parcels().await.len(), bench.files()), (2, 4));
}

/// When the row is refused, the files go again.
#[tokio::test]
async fn a_disk_that_refuses_keeps_nothing_of_a_sealing() {
    let bench = Bench::new().await;
    bench
        .store
        .call(|connection, _| {
            let sql = "CREATE TRIGGER full BEFORE INSERT ON parcel_ids BEGIN SELECT RAISE(FAIL, 'full'); END";
            connection.execute_batch(sql).unwrap();
            Ok(())
        })
        .await
        .unwrap();
    let parcels = vec![bench.parcel("one"), bench.parcel("two")];
    let agreed = bench.agreed().await;
    assert!(
        bench
            .store
            .seal(bench.draft, agreed, parcels)
            .await
            .is_err()
    );
    assert_eq!((bench.parcels().await, bench.files()), (vec![], 0));
}

#[tokio::test]
async fn only_the_attempt_under_way_is_marked() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one"]).await);
    let id = bench.parcels().await[0].id;
    assert!(!bench.mark(id, "sending:1").await, "no attempt was begun");
    bench.queue("sending:1").await;
    assert!(!bench.mark(id, "sending:2").await, "another attempt");
    assert!(!bench.mark(id + 1, "sending:1").await, "no such parcel");
    let agreed = bench.agreed().await;
    let mut other = order("sending:1", &agreed);
    other.attempts = 2;
    assert!(
        !bench
            .store
            .mark_parcel(id, other, None, None)
            .await
            .unwrap()
    );
    // The text was changed behind it, or something else was agreed to.
    let old = order("sending:1", &agreed);
    bench
        .store
        .write_draft(bench.draft, "{}".to_owned(), None)
        .await
        .unwrap();
    assert!(
        !bench
            .store
            .mark_parcel(id, old.clone(), None, None)
            .await
            .unwrap()
    );
    let new = order("sending:1", &bench.agreed().await);
    bench
        .store
        .write_outbox(bench.draft, new.clone())
        .await
        .unwrap();
    for order in [old, new] {
        assert!(
            !bench
                .store
                .mark_parcel(id, order, None, None)
                .await
                .unwrap()
        );
    }
    assert_eq!(bench.parcels().await[0].marked_at, None);

    let (bench, id) = Bench::marked().await;
    let row = &bench.parcels().await[0];
    assert!(row.marked_at.is_some() && !row.is_certainly_here());
    let end = SentEnd {
        folder: "sent".parse().unwrap(),
        numbers: Some((4, 19)),
    };
    assert_eq!(
        (row.sent_end.as_ref(), row.remote.as_deref()),
        (Some(&end), Some("remote"))
    );
    assert!(
        !bench.mark(id, "sending:1").await,
        "nothing is marked twice"
    );
}

#[tokio::test]
async fn what_became_of_it_is_written_with_the_outbox() {
    let refused = || Some("they said no".to_owned());
    let (bench, id) = Bench::marked().await;
    // Not sent: it goes again, and nothing doubts it.
    bench
        .settle("queued", id, ParcelEnd::NotSent { refused: refused() })
        .await;
    let row = &bench.parcels().await[0];
    assert_eq!(
        (row.state, row.refused.clone(), row.remote.as_deref()),
        // What was laid down at the provider lies there still, for the next attempt.
        (ParcelState::Waiting, refused(), Some("remote"))
    );
    assert!(row.is_certainly_here());
    assert_eq!(bench.state().await.as_deref(), Some("queued"));

    let (bench, id) = Bench::marked().await;
    bench
        .settle(
            "failed:refused",
            id,
            ParcelEnd::Refused { refused: refused() },
        )
        .await;
    let row = &bench.parcels().await[0];
    assert_eq!(row.state, ParcelState::Refused);
    assert!(row.is_certainly_here());

    let (bench, id) = Bench::marked().await;
    bench.settle("unknown:1", id, ParcelEnd::Unknown).await;
    bench
        .store
        .parcel_looked_for(id, Some(at(10_000)))
        .await
        .unwrap();
    let row = &bench.parcels().await[0];
    assert_eq!(
        (row.state, row.looks, row.next_look_at),
        (ParcelState::Unknown, 1, Some(at(10_000)))
    );
    assert!(row.marked_at.is_some());
    bench
        .settle("sent", id, ParcelEnd::Sent(CopyState::Looking))
        .await;
    let row = &bench.parcels().await[0];
    assert_eq!(
        (row.state, row.looks, row.next_look_at),
        (ParcelState::Sent, 0, None)
    );
    assert_eq!(row.copy.state, CopyState::Looking);

    // One that is not in the outbox any more is not put there again, and another's parcel is not touched.
    let bench = Bench::new().await;
    let agreed = bench.agreed().await;
    bench.store.leave_outbox(bench.draft).await.unwrap();
    let settled = bench
        .store
        .settle_parcels(bench.draft, order("sent", &agreed), vec![]);
    assert!(!settled.await.unwrap());
    let again = bench
        .store
        .send_parcels_again(bench.draft, order("queued", &agreed));
    assert!(!again.await.unwrap());
    assert_eq!(bench.state().await, None);
}

/// The user opens as a draft what may be out: it can be sealed anew, and the first stays noted by its name alone.
#[tokio::test]
async fn a_mail_that_may_be_out_becomes_a_draft_only_on_purpose() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one"]).await);
    let id = bench.parcels().await[0].id;
    bench.queue("sending:1").await;
    let agreed = bench.agreed().await;
    let marked = bench
        .store
        .mark_parcel(id, order("sending:1", &agreed), None, None);
    assert!(marked.await.unwrap());
    assert!(bench.is_refused().await);
    let part = |key: &str| bench.store.part_from_outbox(bench.draft, key.to_owned());
    assert!(part("another").await.unwrap());
    let row = bench.store.draft(bench.draft).await.unwrap().unwrap();
    assert!(row.outbox.is_none() && row.key == "another");
    assert_eq!((row.parcels.len(), bench.files()), (0, 0));
    let noted = "SELECT internet_id FROM parcels WHERE done_at NOT NULL AND draft_id IS NULL";
    assert_eq!(bench.sql(noted).await.len(), 1);
    // It is in the outbox no more.
    assert!(!part("a third").await.unwrap());
    let row = bench.store.draft(bench.draft).await.unwrap().unwrap();
    assert_eq!(row.key, "another");
    bench.queue("queued").await;
    assert!(bench.seal(&["two"]).await);
}

/// A mark is still under way when my-mail stops waiting for it: settling comes after it all the same.
#[tokio::test]
async fn settling_comes_after_a_mark_nobody_waits_for() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one"]).await);
    let id = bench.parcels().await[0].id;
    bench.queue("sending:1").await;
    let agreed = bench.agreed().await;
    // The store has something to do, so that the mark is asked for and not written yet.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let store = bench.store.clone();
    let busy = tokio::spawn(async move {
        let wait = store.call(move |_, _| {
            let _ = wait.recv();
            Ok(())
        });
        wait.await.unwrap();
    });
    tokio::task::yield_now().await;
    {
        let mark = bench
            .store
            .mark_parcel(id, order("sending:1", &agreed), None, None);
        let mut mark = std::pin::pin!(mark);
        let first = std::future::poll_fn(|context| {
            std::task::Poll::Ready(mark.as_mut().poll(context).is_pending())
        });
        assert!(first.await);
    }
    let ends = vec![(id, ParcelEnd::NotSent { refused: None })];
    let settle = bench
        .store
        .settle_parcels(bench.draft, order("queued", &agreed), ends);
    go.send(()).unwrap();
    assert!(settle.await.unwrap());
    busy.await.unwrap();
    assert!(bench.parcels().await[0].is_certainly_here());
}

#[tokio::test]
async fn in_another_mailbox_only_what_was_said_of_the_old_one_is_forgotten() {
    let (bench, id) = Bench::marked().await;
    let ids = "SELECT internet_id FROM parcel_ids ORDER BY 1";
    let names = bench.sql(ids).await;
    let mut before = bench.parcels().await.remove(0);
    assert!(before.sent_end.is_some() && before.remote.is_some());
    let account = bench.account;
    let left = bench.store.call(move |connection, path| {
        lasting(connection, path, |db| {
            crate::mailbox::leave(db, account, &crate::Losses::default(), true)
        })
    });
    left.await.unwrap();
    (before.sent_end, before.remote) = (None, None);
    let after = bench.parcels().await.remove(0);
    assert_eq!((after.id, after.made_of), (id, before.made_of));
    assert_eq!(
        (after.sent_end, after.remote, after.marked_at),
        (None, None, before.marked_at)
    );
    assert_eq!(after.bytes, before.bytes);
    assert_eq!(bench.sql(ids).await, names);
    // Whether it left is as unknown as before.
    assert!(bench.is_refused().await);
}

/// Otherwise the draft at Gmail would stay there, and nobody would know of it.
#[tokio::test]
async fn what_was_laid_down_at_the_provider_outlives_a_new_sealing() {
    let remotes = async |bench: &Bench| {
        let parcels = bench.parcels().await;
        let remotes = parcels.into_iter().map(|one| one.remote);
        remotes.collect::<Vec<_>>()
    };
    let noted = Some("remote".to_owned());
    let (bench, id) = Bench::marked().await;
    bench
        .settle("queued", id, ParcelEnd::NotSent { refused: None })
        .await;
    // It belongs to the first of them.
    assert!(bench.seal(&["two", "three"]).await);
    assert_eq!(remotes(&bench).await, [noted.clone(), None]);
    // An attempt that lays down nothing new says nothing else.
    let id = bench.parcels().await[0].id;
    bench.queue("sending:2").await;
    let agreed = bench.agreed().await;
    let marked = bench
        .store
        .mark_parcel(id, order("sending:2", &agreed), None, None);
    assert!(marked.await.unwrap());
    assert_eq!(remotes(&bench).await[0], noted);
    // Sent again it is the same draft that goes, as that goes once.
    bench.settle("unknown:2", id, ParcelEnd::Unknown).await;
    let again = bench
        .store
        .send_parcels_again(bench.draft, order("queued", &agreed));
    assert!(again.await.unwrap());
    assert_eq!(remotes(&bench).await[0], noted);
}

#[tokio::test]
async fn one_that_goes_again_stays_in_doubt() {
    let (bench, id) = Bench::marked().await;
    bench.settle("unknown:1", id, ParcelEnd::Unknown).await;
    let agreed = bench.agreed().await;
    let again = bench
        .store
        .send_parcels_again(bench.draft, order("queued", &agreed));
    assert!(again.await.unwrap());
    let row = &bench.parcels().await[0];
    assert_eq!(
        (row.state, row.marked_at, row.may_be_out),
        (ParcelState::Waiting, None, true)
    );
    assert_eq!(bench.state().await.as_deref(), Some("queued"));
    // A clear no to the second says nothing of the first.
    bench.queue("sending:2").await;
    assert!(bench.mark(id, "sending:2").await);
    bench
        .settle("failed:refused", id, ParcelEnd::Refused { refused: None })
        .await;
    assert!(bench.parcels().await[0].may_be_out);
    assert!(bench.is_refused().await);
    // It was found after all.
    bench
        .settle("sent", id, ParcelEnd::Sent(CopyState::There))
        .await;
    let row = &bench.parcels().await[0];
    assert_eq!(
        (row.state, row.may_be_out, row.marked_at.is_some()),
        (ParcelState::Sent, false, true)
    );

    // Those that went do not go again.
    let bench = Bench::new().await;
    assert!(bench.seal(&["one", "two"]).await);
    let ids: Vec<_> = bench.parcels().await.iter().map(|one| one.id).collect();
    bench
        .settle("unknown:1", ids[0], ParcelEnd::Sent(CopyState::Looking))
        .await;
    let again = bench
        .store
        .send_parcels_again(bench.draft, order("queued", &bench.agreed().await));
    assert!(again.await.unwrap());
    let states: Vec<_> = bench
        .parcels()
        .await
        .iter()
        .map(|one| (one.state, one.may_be_out))
        .collect();
    // The second never had a mark: nobody doubts it.
    assert_eq!(
        states,
        [(ParcelState::Sent, false), (ParcelState::Waiting, false)]
    );
}

#[tokio::test]
async fn a_mail_that_may_be_out_does_not_become_a_draft() {
    let (bench, id) = Bench::marked().await;
    assert!(bench.is_refused().await, "marked");
    let deleted = bench.store.delete_draft(bench.draft).await;
    assert!(matches!(deleted, Err(StoreError::MayBeOut { .. })));
    for end in [ParcelEnd::Unknown, ParcelEnd::Sent(CopyState::There)] {
        bench.settle("unknown:1", id, end.clone()).await;
        assert!(bench.is_refused().await, "{end:?}");
    }
    // One that certainly stayed here does, and nothing is left of what it was sealed as.
    let (bench, id) = Bench::marked_at(None).await;
    bench
        .settle("queued", id, ParcelEnd::NotSent { refused: None })
        .await;
    assert!(!bench.is_refused().await);
    assert_eq!((bench.state().await, bench.files()), (None, 0));
    assert_eq!(bench.sql("SELECT internet_id FROM parcels").await, [""; 0]);
}

/// The mail goes only when nothing is open of any of its parcels; what became of it is known for a day, its names for good.
#[tokio::test]
async fn a_mail_goes_when_all_of_it_is_settled() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one", "two"]).await);
    let ids: Vec<_> = bench.parcels().await.iter().map(|one| one.id).collect();
    let copy = |state| SentCopy {
        state,
        tries: 2,
        id: Some("c".parse().unwrap()),
        is_ours: true,
    };
    assert!(
        !bench
            .store
            .set_parcel_copy(ids[0], copy(CopyState::Putting), None)
            .await
            .unwrap()
    );
    bench
        .settle("sent", ids[0], ParcelEnd::Sent(CopyState::Looking))
        .await;
    bench
        .settle("sent", ids[1], ParcelEnd::Sent(CopyState::None))
        .await;
    let is_open = async || {
        let deleted = bench.store.delete_draft(bench.draft).await;
        matches!(deleted, Err(StoreError::MayBeOut { .. }))
    };
    assert!(is_open().await);
    assert!(
        bench
            .store
            .set_parcel_copy(ids[0], copy(CopyState::Putting), Some(at(7)))
            .await
            .unwrap()
    );
    assert!(is_open().await);
    assert_eq!(bench.parcels().await[0].next_look_at, Some(at(7)));
    assert!(
        bench
            .store
            .set_parcel_copy(ids[0], copy(CopyState::Missing), None)
            .await
            .unwrap()
    );
    bench.store.parcel_told(ids[0]).await.unwrap();
    let row = bench.parcels().await.remove(0);
    assert_eq!((row.copy, row.told), (copy(CopyState::Missing), true));
    let changes = async || {
        let lost = bench.store.not_on_server(row.made_of.account).await;
        lost.unwrap().changes
    };
    // Whether the only copy is here, and is lost with the account. A look has not found another yet.
    for (state, is_only_here) in [
        (CopyState::None, false),
        (CopyState::Looking, true),
        (CopyState::Putting, true),
        (CopyState::There, false),
        (CopyState::Left, false),
        (CopyState::Missing, true),
    ] {
        let written = bench.store.set_parcel_copy(ids[0], copy(state), None).await;
        assert!(written.unwrap());
        assert_eq!(changes().await, u32::from(is_only_here), "{state:?}");
    }
    let lost = bench
        .store
        .not_on_server(row.made_of.account)
        .await
        .unwrap();
    assert_eq!((lost.changes, lost.unsent), (1, 0));
    bench.store.delete_draft(bench.draft).await.unwrap();
    assert_eq!(bench.store.draft(bench.draft).await.unwrap(), None);
    assert_eq!(bench.files(), 0);
    assert_eq!(changes().await, 0, "the user let it go");
    let found = bench
        .store
        .parcel_by_internet_id(bench.account, id("one"))
        .await
        .unwrap();
    let (draft, row) = found.unwrap();
    assert_eq!((draft, row.state), (None, ParcelState::Sent));

    bench.store.tidy_drafts(at(0), Vec::new()).await.unwrap();
    assert_eq!(bench.sql("SELECT internet_id FROM parcels").await.len(), 2);
    bench
        .store
        .call(|connection, _| {
            connection
                .execute("UPDATE parcels SET done_at = done_at - 86400001", [])
                .unwrap();
            Ok(())
        })
        .await
        .unwrap();
    bench.store.tidy_drafts(at(0), Vec::new()).await.unwrap();
    assert_eq!(bench.sql("SELECT internet_id FROM parcels").await, [""; 0]);
    let first = bench
        .store
        .first_id_of(bench.account, id("two"))
        .await
        .unwrap();
    assert_eq!(first, Some(id("one")));
}

/// The user deletes a mail knowing that it may be out: the draft goes, and its name is known for a day.
#[tokio::test]
async fn one_that_is_thrown_away_leaves_its_name_when_it_may_be_out() {
    for is_marked in [false, true] {
        let (bench, id) = Bench::marked_at(None).await;
        if !is_marked {
            bench
                .settle("queued", id, ParcelEnd::NotSent { refused: None })
                .await;
        }
        bench.store.finish_discard(bench.draft, None).await.unwrap();
        assert_eq!(bench.store.draft(bench.draft).await.unwrap(), None);
        assert_eq!(bench.files(), 0);
        let left = bench
            .sql("SELECT internet_id FROM parcels WHERE done_at NOT NULL")
            .await;
        assert_eq!(left.len(), usize::from(is_marked));
    }
}

/// Whatever deletes a draft without a word about its parcels fails, and changes nothing.
#[tokio::test]
async fn a_draft_does_not_go_past_its_parcels() {
    let (bench, _) = Bench::marked().await;
    let gone = bench
        .store
        .call(|connection, path| Db::new(connection, path).run("DELETE FROM drafts", []));
    assert!(gone.await.is_err());
    assert_eq!(bench.parcels().await.len(), 1);
    // The account takes everything with it.
    let store = &bench.store;
    store.remove_account(bench.account).await.unwrap();
    for table in ["parcels", "parcel_ids", "drafts"] {
        let count = store.call(move |connection, path| {
            Db::new(connection, path).count(&format!("SELECT count(*) FROM {table}"), [])
        });
        assert_eq!(count.await.unwrap(), 0, "{table}");
    }
}

/// The start removes what a crash left, and not what a parcel names.
#[tokio::test]
async fn the_start_keeps_the_files_of_parcels() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one"]).await);
    // As a crash leaves it.
    std::mem::forget(bench.bytes("lost"));
    assert_eq!(bench.files(), 3);
    bench.store.tidy_drafts(at(0), Vec::new()).await.unwrap();
    assert_eq!(bench.files(), 2);
    let row = &bench.parcels().await[0];
    for bytes in [&row.bytes, row.for_sent.as_ref().unwrap()] {
        bench.store.open_draft_file(&bytes.file).unwrap();
    }
}

/// A message that is called otherwise from now on is so here too.
#[tokio::test]
async fn copies_follow_the_ids_of_their_messages() {
    let (bench, id) = Bench::marked().await;
    bench
        .settle("sent", id, ParcelEnd::Sent(CopyState::Looking))
        .await;
    let copy = SentCopy {
        state: CopyState::There,
        tries: 0,
        id: Some("old".parse().unwrap()),
        is_ours: false,
    };
    assert!(bench.store.set_parcel_copy(id, copy, None).await.unwrap());
    let (account, draft) = (bench.account.to_string(), bench.draft.raw());
    bench
        .store
        .call(move |connection, path| {
            let db = Db::new(connection, path);
            db.run(
                "INSERT INTO draft_copies (draft_id, account_id, server_id, internet_id, size, revision, is_readable, state, \
                 asked_at) VALUES (?1, ?2, 'old', 'd@example.com', 1, 1, 1, 'there', 1)",
                params![draft, account],
            )?;
            renamed(db, "somebody else", "old", "wrong")?;
            renamed(db, &account, "old", "new")
        })
        .await
        .unwrap();
    assert_eq!(
        bench.sql("SELECT server_id FROM draft_copies").await,
        ["new"]
    );
    assert_eq!(
        bench.parcels().await[0].copy.id,
        Some("new".parse().unwrap())
    );
}

impl Bench {
    /// What lies at the provider for a mail that is not to go any more.
    async fn left(&self) -> Vec<String> {
        let behind = self.store.laid_behind().await.unwrap();
        assert!(behind.iter().all(|one| one.account == self.account));
        behind.into_iter().map(|one| one.remote).collect()
    }

    /// More than that, and my-mail starts again.
    async fn a_day_passes(&self) {
        let sql = "UPDATE parcels SET done_at = 1 WHERE done_at IS NOT NULL";
        let write = move |connection: &mut _, path: &_| Db::new(connection, path).run(sql, []);
        self.store.call(write).await.unwrap();
        self.store.tidy_drafts(at(0), Vec::new()).await.unwrap();
    }

    async fn lies(&self, id: i64, remote: &str) -> bool {
        let noted = self.store.set_parcel_remote(id, remote.to_owned());
        noted.await.unwrap()
    }
}

#[tokio::test]
async fn where_a_mail_lies_is_noted_until_its_end_is_marked() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one"]).await);
    let id = bench.parcels().await[0].id;
    for remote in ["asked", "laid"] {
        assert!(bench.lies(id, remote).await);
        assert_eq!(bench.parcels().await[0].remote.as_deref(), Some(remote));
    }
    bench.queue("sending:1").await;
    assert!(bench.mark(id, "sending:1").await);
    assert!(!bench.lies(id, "late").await);
    assert_eq!(bench.parcels().await[0].remote.as_deref(), Some("remote"));
    assert!(!bench.lies(id + 1, "nothing").await);
    assert_eq!(bench.left().await, [""; 0], "it is still to go");
}

/// Whatever way it leaves the outbox without being sent, what lies there is known until it is gone, also after a day.
#[tokio::test]
async fn what_lies_at_the_provider_is_known_after_the_mail_is_not_to_go() {
    for is_thrown_away in [false, true] {
        let bench = Bench::new().await;
        assert!(bench.seal(&["one", "two"]).await);
        let id = bench.parcels().await[0].id;
        assert!(bench.lies(id, "laid").await);
        if is_thrown_away {
            bench.store.drop_draft(bench.draft, true).await.unwrap();
            bench.store.finish_discard(bench.draft, None).await.unwrap();
        } else {
            bench.store.leave_outbox(bench.draft).await.unwrap();
            assert_eq!(bench.parcels().await, []);
            // It is not in the way of another sealing.
            bench.queue("queued").await;
            assert!(bench.seal(&["three"]).await);
            assert!(bench.lies(bench.parcels().await[0].id, "other").await);
        }
        assert!(!bench.lies(id, "late").await);
        assert_eq!(bench.left().await, ["laid"], "{is_thrown_away}");
        // Its bytes are not needed for that.
        assert_eq!(bench.files(), if is_thrown_away { 0 } else { 2 });
        bench.a_day_passes().await;
        assert_eq!(bench.left().await, ["laid"]);
        bench.store.forget_laid(id).await.unwrap();
        assert_eq!(bench.left().await, [""; 0]);
        bench.a_day_passes().await;
        let ids = "SELECT CAST(count(*) AS TEXT) FROM parcels WHERE done_at IS NOT NULL";
        assert_eq!(bench.sql(ids).await, ["0"]);
    }
}

/// Of two there is one now: what the second laid down belongs to nobody. What the first did it goes on with.
#[tokio::test]
async fn what_lies_there_for_a_parcel_too_many_is_known() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one", "two"]).await);
    let ids: Vec<i64> = bench.parcels().await.iter().map(|one| one.id).collect();
    assert!(bench.lies(ids[0], "first").await && bench.lies(ids[1], "second").await);
    assert!(bench.seal(&["three"]).await);
    assert_eq!(bench.parcels().await[0].remote.as_deref(), Some("first"));
    assert_eq!(bench.left().await, ["second"]);
}

/// One that was sent used its draft up.
#[tokio::test]
async fn nothing_lies_there_of_a_mail_that_was_sent() {
    let (bench, id) = Bench::marked().await;
    let end = ParcelEnd::Sent(CopyState::None);
    bench.settle("sent", id, end).await;
    bench.store.delete_draft(bench.draft).await.unwrap();
    assert_eq!(bench.left().await, [""; 0]);
}

/// The draft that was saved at Gmail is the one the mail is laid into. Where a mail has a place already, that stays.
#[tokio::test]
async fn a_saved_draft_becomes_the_place_of_its_mail() {
    let bench = Bench::new().await;
    assert!(bench.seal(&["one"]).await);
    let id = bench.parcels().await[0].id;
    let saved = crate::NewDraftCopy {
        internet_id: crate::parcels::tests::id("saved"),
        size: 9,
        revision: 1,
        files: Vec::new(),
        is_readable: true,
        remote: Some("draft".to_owned()),
    };
    let (store, draft) = (&bench.store, bench.draft);
    let copy = store.ask_draft_copy(draft, bench.account, saved).await;
    let seen = crate::SeenDraftCopy {
        server_id: "m1".parse().unwrap(),
        size: 9,
        remote: Some("draft".to_owned()),
    };
    let there = store.draft_copy_there(copy.unwrap().unwrap(), seen, crate::DraftBefore::Done);
    there.await.unwrap();
    let give = async |remote: &str| store.draft_copies_to_parcel(id, remote.to_owned()).await;
    assert!(give("draft").await.unwrap());
    let row = store.draft(draft).await.unwrap().unwrap();
    assert_eq!((row.copies.len(), row.server), (0, None));
    assert_eq!(row.parcels[0].remote.as_deref(), Some("draft"));
    assert!(!give("another").await.unwrap());
    let parcels = bench.parcels().await;
    assert_eq!(parcels[0].remote.as_deref(), Some("draft"));
}
