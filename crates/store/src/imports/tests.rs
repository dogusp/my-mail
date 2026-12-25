use std::collections::BTreeMap;
use std::path::Path;

use my_mail_model::{Account, FolderRole, InternetId, ServerId};
use proptest::prelude::*;

use super::*;
use crate::testing::{add_account, add_folders, add_messages, remote_folder, remote_message};
use crate::{
    ExportChoice, ExportId, ExportKind, ExportOutcome, ExportPlace, ExportState, ExportSums,
};

const NOW: Timestamp = Timestamp::from_unix_millis(1_000 * 3_600_000);

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(NOW.unix_millis() + millis)
}

async fn open(root: &Path) -> Store {
    Store::open(root.to_owned()).await.unwrap()
}

/// A store with an account.
async fn bench() -> (tempfile::TempDir, Store, Account) {
    let root = tempfile::tempdir().unwrap();
    let store = open(root.path()).await;
    let account = store
        .call(|connection, _| Ok(add_account(connection, 1)))
        .await
        .unwrap();
    (root, store, account)
}

fn text(text: &str) -> FileText {
    FileText::new(text.to_owned())
}

fn item(folder: u32, at: u64) -> ItemToAdd {
    ItemToAdd {
        folder,
        file: 0,
        at,
        date: Some(Timestamp::from_unix_millis(5_000)),
        size: 100,
    }
}

fn folder(folder: u32, messages: u64, is_wanted: bool) -> ImportFolder {
    ImportFolder {
        folder,
        parent: None,
        name: FolderName::new(&format!("Folder {folder}")),
        role: None,
        is_wanted,
        messages,
        bytes: messages * 100,
        path: Some(text("[]")),
        state: FolderState::Wanted,
    }
}

fn plan(account: AccountId, folders: Vec<ImportFolder>) -> ImportPlan {
    ImportPlan {
        shelves: Vec::new(),
        things_name: None,
        account,
        record: text("{}"),
        target_folder: None,
        new_name: Some(text("Imported from old")),
        folders,
        losses: Vec::new(),
    }
}

fn put(number: u8) -> ImportPut {
    ImportPut {
        message_id: InternetId::new(&format!("{number}@example.com")).unwrap(),
        sha256: [number; 32],
        date: Some(Timestamp::from_unix_millis(5_900)),
        size: 10,
        is_flagged: number == 7,
        is_answered: number == 7,
        labels: vec!["Work".to_owned(); usize::from(number == 7)],
    }
}

fn there(is_compared: bool) -> FolderState {
    FolderState::There {
        server_id: "folder".to_owned(),
        server_path: Some("Imported/folder".to_owned()),
        is_ours: is_compared,
        is_compared,
    }
}

/// An import that runs, with `count` messages in folder 1.
async fn running(store: &Store, account: AccountId, count: u64) -> ImportId {
    let id = store
        .new_import(ImportKind::Mail, text("old.mbox"), NOW)
        .await
        .unwrap();
    let items = (0..count).map(|number| item(1, number)).collect();
    assert!(store.add_import_items(id, items).await.unwrap());
    let plan = plan(account, vec![folder(1, count, true)]);
    assert!(store.begin_import(id, plan).await.unwrap());
    store
        .set_import_folder(id, 1, None, there(true))
        .await
        .unwrap();
    assert!(set(store, id, ImportState::Running).await);
    id
}

async fn set(store: &Store, id: ImportId, state: ImportState) -> bool {
    store.set_import_state(id, state, None, NOW).await.unwrap()
}

async fn import(store: &Store, id: ImportId) -> Import {
    let imports = store.imports().await.unwrap();
    imports.into_iter().find(|import| import.id == id).unwrap()
}

async fn ask(store: &Store, id: ImportId, item: i64, number: u8) -> AskedImport {
    store
        .ask_import_item(id, item, put(number), Vec::new(), NOW)
        .await
        .unwrap()
}

impl Store {
    /// One alone.
    async fn ask_import_item(
        &self,
        id: ImportId,
        item: i64,
        put: ImportPut,
        lost: Vec<LossToAdd>,
        now: Timestamp,
    ) -> Result<AskedImport, StoreError> {
        let items = vec![ImportToAsk {
            item,
            put,
            lost,
            is_there: false,
        }];
        let mut asked = self.ask_import_items(id, items, now).await?;
        assert_eq!(asked.len(), 1);
        Ok(asked.remove(0))
    }
}

async fn settle(store: &Store, id: ImportId, item: i64, outcome: ImportOutcome) -> bool {
    store.settle_import_item(id, item, outcome).await.unwrap()
}

async fn sums(store: &Store, id: ImportId) -> ImportSums {
    let folders = store.import_sums(id).await.unwrap().into_iter();
    folders.fold(ImportSums::default(), |sum, (_, own)| sum.and(own))
}

async fn count(store: &Store, table: &'static str) -> i64 {
    store
        .call(move |connection, _| {
            Ok(connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap())
        })
        .await
        .unwrap()
}

fn loss(item: Option<i64>, what: &str) -> LossToAdd {
    LossToAdd {
        item,
        folder: Some(1),
        date: None,
        what: what.to_owned(),
        name: Some(text("a.pdf")),
        count: None,
        size: Some(7),
        is_loss: true,
        about: None,
    }
}

async fn list(store: &Store, id: ImportId) -> Vec<(Option<i64>, String)> {
    let losses = store.import_losses(id, 0, 1000).await.unwrap().into_iter();
    losses.map(|own| (own.loss.item, own.loss.what)).collect()
}

#[tokio::test]
async fn what_was_not_begun_goes_and_what_was_stays() {
    let (root, store, account) = bench().await;
    let begun = running(&store, account.id, 2).await;
    let new = store
        .new_import(ImportKind::Mail, text("new.mbox"), NOW)
        .await
        .unwrap();
    store.add_import_items(new, vec![item(1, 0)]).await.unwrap();
    assert_eq!(store.imports().await.unwrap().len(), 2);
    assert_eq!(store.import_record(new).await.unwrap(), None);
    store.close().await.unwrap();

    let store = open(root.path()).await;
    store.drop_new_imports().await.unwrap();
    let left = store.imports().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(count(&store, "import_items").await, 2);
    let import = &left[0];
    assert_eq!((import.id, import.state), (begun, ImportState::Running));
    assert_eq!(
        (import.account, import.kind),
        (Some(account.id), ImportKind::Mail)
    );
    assert_eq!((import.chosen, import.bytes), (2, 200));
    assert_eq!(import.new_name, Some(text("Imported from old")));
    assert_eq!((import.created_at, import.started_at), (NOW, Some(NOW)));
    assert_eq!(store.import_record(begun).await.unwrap(), Some(text("{}")));

    // It is not looked at any more, and cannot be dropped or begun again.
    assert!(
        !store
            .add_import_items(begun, vec![item(1, 9)])
            .await
            .unwrap()
    );
    assert!(!store.drop_import(begun).await.unwrap());
    let again = plan(account.id, vec![folder(1, 2, false)]);
    assert!(!store.begin_import(begun, again).await.unwrap());
    assert_eq!(count(&store, "import_items").await, 2);
    store.close().await.unwrap();
}

#[tokio::test]
async fn what_was_not_chosen_is_not_kept() {
    let (_root, store, account) = bench().await;
    let id = store
        .new_import(ImportKind::Mail, text("old.pst"), NOW)
        .await
        .unwrap();
    // More than one step deletes.
    let many = (0..5001).map(|number| item(2, number)).collect();
    store.add_import_items(id, many).await.unwrap();
    let mut large = item(1, u64::MAX);
    large.date = None;
    let more = vec![large, item(3, 1), item(1, 3)];
    store.add_import_items(id, more).await.unwrap();
    let folders = vec![
        folder(1, 2, true),
        folder(2, 5001, false),
        folder(3, 1, false),
    ];
    let mut plan = plan(account.id, folders.clone());
    let noticed = LossToAdd {
        is_loss: false,
        ..loss(None, "index")
    };
    plan.losses = vec![loss(None, "folders"), noticed];
    // Not begun: whatever was not wanted then is still there.
    store.set_removal_pending(account.id, true).await.unwrap();
    assert!(!store.begin_import(id, plan.clone()).await.unwrap());
    assert_eq!(count(&store, "import_items").await, 5004);
    assert_eq!(count(&store, "import_losses").await, 0);
    store.set_removal_pending(account.id, false).await.unwrap();
    assert!(store.begin_import(id, plan).await.unwrap());
    let left = store.waiting_import_items(id, 0, 10).await.unwrap();
    let places: Vec<_> = left.iter().map(|own| (own.id, own.place)).collect();
    assert_eq!(places, [(5002, large), (5004, item(1, 3))]);
    let after = store.waiting_import_items(id, 5002, 10).await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(store.import_folders(id).await.unwrap(), folders);
    assert_eq!(import(&store, id).await.chosen, 2);
    assert_eq!(list(&store, id).await.len(), 2);
    assert_eq!(store.import_loss_numbers(id).await.unwrap(), (1, 0));
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_folder_goes_its_way() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 1).await;
    for state in [FolderState::Wanted, FolderState::Asked, there(false)] {
        let path = Some(text("[\"Work\"]"));
        store
            .set_import_folder(id, 1, path.clone(), state.clone())
            .await
            .unwrap();
        // Nothing goes in before it is there, and what was in it is known.
        assert_eq!(ask(&store, id, 1, 1).await, AskedImport::NotNow);
        let folders = store.import_folders(id).await.unwrap();
        assert_eq!((&folders[0].state, &folders[0].path), (&state, &path));
    }
    let known = |number: u8, millis| (put(number).message_id, Timestamp::from_unix_millis(millis));
    // Cut off after a piece, and begun again.
    for (piece, is_first, is_last) in [
        (vec![known(9, 5_000)], true, false),
        (vec![known(1, 5_000), known(2, 5_000)], true, false),
        (vec![known(2, 5_000), known(3, 6_000)], false, true),
    ] {
        assert_eq!(ask(&store, id, 1, 1).await, AskedImport::NotNow);
        store
            .compare_import_folder(id, 1, piece, is_first, is_last)
            .await
            .unwrap();
    }
    assert_eq!(count(&store, "import_there").await, 3);
    // Number and second agree.
    assert_eq!(ask(&store, id, 1, 1).await, AskedImport::Already);
    let sums = sums(&store, id).await;
    assert_eq!((sums.already, sums.done_bytes, sums.all()), (1, 100, 1));
    store.close().await.unwrap();
}

#[tokio::test]
async fn the_number_alone_or_no_date_is_not_the_same_message() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    let there = vec![(put(1).message_id, Timestamp::from_unix_millis(7_000))];
    store
        .compare_import_folder(id, 1, there, true, true)
        .await
        .unwrap();
    assert_eq!(ask(&store, id, 1, 1).await, AskedImport::Go);
    let undated = ImportPut {
        date: None,
        sha256: [2; 32],
        ..put(1)
    };
    let asked = store.ask_import_item(id, 2, undated, Vec::new(), NOW);
    assert_eq!(asked.await.unwrap(), AskedImport::Go);
    store.close().await.unwrap();
}

#[tokio::test]
async fn twins_come_in_once() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    assert_eq!(ask(&store, id, 1, 7).await, AskedImport::Go);
    assert_eq!(ask(&store, id, 2, 7).await, AskedImport::Later);
    assert!(settle(&store, id, 1, ImportOutcome::Again).await);
    // The first one waits: now it is the second's turn.
    assert_eq!(ask(&store, id, 2, 7).await, AskedImport::Go);
    assert!(settle(&store, id, 2, ImportOutcome::There(Some("7".into()))).await);
    assert_eq!(ask(&store, id, 1, 7).await, AskedImport::Already);
    assert_eq!(ask(&store, id, 1, 7).await, AskedImport::NotNow);
    assert_eq!(ask(&store, id, 3, 8).await, AskedImport::Go);
    let sums = sums(&store, id).await;
    assert_eq!((sums.there, sums.already, sums.asked), (1, 1, 1));
    assert_eq!((sums.done_bytes, sums.open_bytes), (200, 100));
    store.close().await.unwrap();
}

#[tokio::test]
async fn an_outcome_is_the_last_word() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 2).await;
    let later = |millis, was_looked_for| ImportOutcome::LookAt {
        at: at(millis),
        was_looked_for,
    };
    // One that was never sent cannot be there.
    for outcome in [
        ImportOutcome::There(None),
        ImportOutcome::Again,
        later(1, false),
    ] {
        assert!(!settle(&store, id, 1, outcome).await);
    }
    ask(&store, id, 1, 1).await;
    assert_eq!(store.next_import_look(id).await.unwrap(), None);
    assert!(settle(&store, id, 1, later(10, false)).await);
    assert!(settle(&store, id, 1, later(20, true)).await);
    assert_eq!(store.next_import_look(id).await.unwrap(), Some(at(20)));
    let due = async |millis| {
        let due = store.import_items_to_look_for(id, at(millis), 10).await;
        due.unwrap()
    };
    assert_eq!(due(19).await, []);
    let found = due(20).await.remove(0);
    assert_eq!((found.looks, found.item.tries, &found.put), (1, 1, &put(1)));
    assert!(settle(&store, id, 1, ImportOutcome::There(None)).await);
    for outcome in [
        ImportOutcome::Again,
        ImportOutcome::Failed("refused".into()),
        later(1, true),
    ] {
        assert!(!settle(&store, id, 1, outcome).await);
    }
    assert_eq!(store.next_import_look(id).await.unwrap(), None);

    // What the reader cannot give fails unsent; sent again, it is looked for from the start.
    assert!(settle(&store, id, 2, ImportOutcome::Failed("damaged".into())).await);
    store.give_back_import_items(id, vec![1, 2]).await.unwrap();
    assert_eq!(sums(&store, id).await.there, 1);
    ask(&store, id, 2, 2).await;
    settle(&store, id, 2, later(1, true)).await;
    settle(&store, id, 2, ImportOutcome::Again).await;
    ask(&store, id, 2, 2).await;
    settle(&store, id, 2, later(1, false)).await;
    let found = due(1).await.remove(0);
    assert_eq!((found.looks, found.item.tries), (0, 2));
    store.close().await.unwrap();
}

#[tokio::test]
async fn nothing_begins_unless_it_runs() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    let wait = Some(ImportWait {
        reason: "offline".to_owned(),
        retry_at: Some(at(5)),
    });
    let waiting = ImportState::Waiting;
    assert!(
        store
            .set_import_state(id, waiting, wait.clone(), NOW)
            .await
            .unwrap()
    );
    let own = import(&store, id).await;
    assert_eq!(
        (own.reason.as_deref(), own.retry_at),
        (Some("offline"), Some(at(5)))
    );
    assert_eq!(ask(&store, id, 1, 1).await, AskedImport::NotNow);
    // A reason belongs to waiting, and waiting has one.
    assert!(
        store
            .set_import_state(id, ImportState::Running, wait, NOW)
            .await
            .is_err()
    );
    assert!(
        store
            .set_import_state(id, waiting, None, NOW)
            .await
            .is_err()
    );

    assert!(set(&store, id, ImportState::Paused).await);
    assert_eq!(import(&store, id).await.reason, None);
    assert_eq!(ask(&store, id, 1, 1).await, AskedImport::NotNow);
    assert!(
        store
            .set_import_state(id, ImportState::Running, None, at(9))
            .await
            .unwrap()
    );
    assert_eq!(import(&store, id).await.started_at, Some(NOW));
    assert_eq!(ask(&store, id, 1, 1).await, AskedImport::Go);
    assert_eq!(ask(&store, id, 9, 1).await, AskedImport::NotNow);

    // Its end comes only after everything on its way has an outcome.
    let result = ImportResult {
        there: 1,
        ..ImportResult::default()
    };
    let end = async |state| {
        store
            .end_import(id, state, result, Vec::new(), at(50))
            .await
            .unwrap()
    };
    assert!(!end(ImportState::Done).await);
    assert!(set(&store, id, ImportState::Checking).await);
    assert!(settle(&store, id, 1, ImportOutcome::There(None)).await);
    // Two wait.
    assert!(!end(ImportState::Done).await);
    assert!(set(&store, id, ImportState::Running).await);
    assert_eq!(ask(&store, id, 2, 2).await, AskedImport::Go);
    assert!(set(&store, id, ImportState::Stopping).await);
    assert!(!set(&store, id, ImportState::Running).await);
    assert!(!end(ImportState::Stopped).await);
    assert!(settle(&store, id, 2, ImportOutcome::Again).await);
    assert!(!end(ImportState::Running).await);
    assert!(end(ImportState::Stopped).await);
    let own = import(&store, id).await;
    assert_eq!(
        (own.state, own.result, own.ended_at),
        (ImportState::Stopped, result, Some(at(50)))
    );
    assert!(own.has_items && own.state.is_ended());
    for state in [ImportState::Running, ImportState::Queued, ImportState::Done] {
        assert!(!set(&store, id, state).await);
    }
    assert!(!set(&store, ImportId(99), ImportState::Running).await);
    store.close().await.unwrap();
}

#[tokio::test]
async fn what_came_in_can_be_taken_out() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    for number in 1..=3 {
        ask(&store, id, number.into(), number).await;
        settle(
            &store,
            id,
            number.into(),
            ImportOutcome::There(Some("id".into())),
        )
        .await;
    }
    set(&store, id, ImportState::Checking).await;
    let end = async |state, result| {
        store
            .end_import(id, state, result, Vec::new(), at(9))
            .await
            .unwrap()
    };
    assert!(end(ImportState::Done, ImportResult::default()).await);
    assert_eq!(store.import_items_to_remove(id, 0, 9).await.unwrap(), []);
    assert!(set(&store, id, ImportState::Removing).await);
    let found = store.import_items_to_remove(id, 1, 9).await.unwrap();
    let ids: Vec<_> = found.iter().map(|own| own.id).collect();
    assert_eq!(ids, [2, 3]);
    assert_eq!((found[0].folder, &found[0].put), (1, &put(2)));
    assert_eq!(found[0].remote_id.as_deref(), Some("id"));
    let removed = vec![
        RemovedItem {
            id: 1,
            end: RemovedAs::Gone,
        },
        RemovedItem {
            id: 2,
            end: RemovedAs::Moved,
        },
        RemovedItem {
            id: 3,
            end: RemovedAs::Changed,
        },
    ];
    store.removed_import_items(id, removed).await.unwrap();
    let found = store.import_items_to_remove(id, 0, 9).await.unwrap();
    assert_eq!(found, []);
    let sums = sums(&store, id).await;
    assert_eq!((sums.there, sums.removed), (2, 1));
    assert_eq!((sums.unnamed, sums.changed), (0, 1));
    let result = ImportResult {
        there: 2,
        removed: 1,
        ..ImportResult::default()
    };
    assert!(end(ImportState::Removed, result).await);
    // Its rows went with that.
    assert_eq!(count(&store, "import_items").await, 0);
    let own = import(&store, id).await;
    assert_eq!((own.result, own.has_items), (result, false));
    store.close().await.unwrap();
}

#[tokio::test]
async fn the_list_says_what_is_missing() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    let lost = |item| vec![loss(Some(item), "no_file"), loss(Some(item), "no_text")];
    let asked = store.ask_import_item(id, 1, put(1), lost(1), NOW).await;
    assert_eq!(asked.unwrap(), AskedImport::Go);
    store
        .add_import_losses(id, vec![loss(None, "folders")])
        .await
        .unwrap();
    let row = store.import_losses(id, 0, 1).await.unwrap().remove(0);
    assert_eq!((row.id, row.loss), (1, loss(Some(1), "no_file")));
    // Read again, it lacks the same: once in the list.
    settle(&store, id, 1, ImportOutcome::Again).await;
    let once = vec![loss(Some(1), "no_file")];
    store
        .ask_import_item(id, 1, put(1), once, NOW)
        .await
        .unwrap();
    let words = |item, what: &str| (item, what.to_owned());
    let all = [words(None, "folders"), words(Some(1), "no_file")];
    assert_eq!(list(&store, id).await, all);
    // It failed: that is all there is to say, until it is taken back.
    settle(&store, id, 1, ImportOutcome::Failed("refused".into())).await;
    let failed = store.import_losses(id, 3, 9).await.unwrap().remove(0).loss;
    assert_eq!(
        (failed.what.as_str(), failed.folder, failed.count),
        ("refused", Some(1), Some(1))
    );
    assert_eq!(failed.date, put(1).date);
    assert_eq!(list(&store, id).await.len(), 2);
    store.give_back_import_items(id, vec![1]).await.unwrap();
    assert_eq!(list(&store, id).await, all[..1]);
    // One that was there lacks nothing.
    store
        .ask_import_item(id, 2, put(2), lost(2), NOW)
        .await
        .unwrap();
    settle(&store, id, 2, ImportOutcome::There(None)).await;
    let twin = store.ask_import_item(id, 3, put(2), lost(3), NOW).await;
    assert_eq!(twin.unwrap(), AskedImport::Already);
    assert_eq!(list(&store, id).await.len(), 3);

    // The list has room for so many. The others are counted.
    let more = (0..4).map(|_| loss(None, "more")).collect::<Vec<_>>();
    store
        .step(move |db| losses::add_with_room_for(db, id, &more, 6))
        .await
        .unwrap();
    let (kept, others) = store.import_loss_numbers(id).await.unwrap();
    assert_eq!(kept + others, 7);
    assert!(others > 0);
    store.close().await.unwrap();
}

#[tokio::test]
async fn the_hours_of_a_day_are_counted_before_a_byte_goes_out() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    let other = running(&store, account.id, 1).await;
    let hour = 3_600_000;
    let send = async |id, item, number, millis| {
        let asked = store
            .ask_import_item(id, item, put(number), Vec::new(), at(millis))
            .await;
        assert_eq!(asked.unwrap(), AskedImport::Go);
        store.import_hours(account.id).await.unwrap()
    };
    assert_eq!(send(id, 1, 1, 0).await, [(1000, 10)]);
    assert_eq!(send(other, 1, 1, hour - 1).await, [(1000, 20)]);
    assert_eq!(send(id, 2, 2, 24 * hour).await, [(1000, 20), (1024, 10)]);
    assert_eq!(send(id, 3, 3, 25 * hour).await, [(1024, 10), (1025, 10)]);
    store.close().await.unwrap();
}

/// What an import is, all of it.
async fn everything(
    store: &Store,
    id: ImportId,
) -> (Import, Vec<ImportFolder>, ImportSums, Vec<ItemToLookFor>) {
    let look = store
        .import_items_to_look_for(id, at(i64::MAX / 2), 99)
        .await;
    (
        import(store, id).await,
        store.import_folders(id).await.unwrap(),
        sums(store, id).await,
        look.unwrap(),
    )
}

#[tokio::test]
async fn an_undone_removal_brings_the_import_back_where_it_stood() {
    for state in [
        ImportState::Queued,
        ImportState::Running,
        ImportState::Waiting,
        ImportState::Paused,
        ImportState::Checking,
        ImportState::Stopping,
    ] {
        for ends_between in [false, true] {
            let (root, mut store, account) = bench().await;
            let id = running(&store, account.id, 3).await;
            ask(&store, id, 1, 1).await;
            settle(&store, id, 1, ImportOutcome::There(None)).await;
            ask(&store, id, 2, 2).await;
            let wait = ImportWait {
                reason: "busy".to_owned(),
                retry_at: Some(at(1)),
            };
            let wait = (state == ImportState::Waiting).then_some(wait);
            if state != ImportState::Running {
                assert!(store.set_import_state(id, state, wait, NOW).await.unwrap());
            }
            let before = everything(&store, id).await;

            store.set_removal_pending(account.id, true).await.unwrap();
            // While it can be undone nothing begins and nothing changes, whoever asks.
            assert!(import(&store, id).await.is_suspended);
            assert_eq!(ask(&store, id, 3, 3).await, AskedImport::NotNow);
            for next in [
                ImportState::Running,
                ImportState::Paused,
                ImportState::Stopping,
            ] {
                assert!(!set(&store, id, next).await);
            }
            store.tidy_imports(NOW).await.unwrap();
            if ends_between {
                store.close().await.unwrap();
                store = open(root.path()).await;
                store.drop_new_imports().await.unwrap();
            }
            store.set_removal_pending(account.id, false).await.unwrap();
            assert_eq!(everything(&store, id).await, before, "{state:?}");

            // What was on its way is looked for, not sent.
            assert_eq!(ask(&store, id, 2, 2).await, AskedImport::NotNow);
            store.begin_import_run(id, at(7)).await.unwrap();
            let look = store.import_items_to_look_for(id, at(7), 9).await.unwrap();
            assert_eq!(look.len(), 1);
            assert_eq!((look[0].item.id, &look[0].put), (2, &put(2)));
            // An answer that came while it was suspended would have counted.
            assert!(settle(&store, id, 2, ImportOutcome::There(None)).await);
            store.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn an_answer_that_comes_during_the_removal_counts() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 1).await;
    ask(&store, id, 1, 1).await;
    set(&store, id, ImportState::Checking).await;
    store.set_removal_pending(account.id, true).await.unwrap();
    assert!(settle(&store, id, 1, ImportOutcome::There(None)).await);
    let result = ImportResult::default();
    let end = store.end_import(id, ImportState::Done, result, Vec::new(), NOW);
    assert!(!end.await.unwrap());
    store.set_removal_pending(account.id, false).await.unwrap();
    assert_eq!(sums(&store, id).await.there, 1);
    assert_eq!(import(&store, id).await.state, ImportState::Checking);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_removal_that_was_not_undone_takes_all_of_it() {
    let (root, store, account) = bench().await;
    let other = store
        .call(|connection, _| Ok(add_account(connection, 2)))
        .await
        .unwrap();
    running(&store, account.id, 5_001).await;
    let stays = running(&store, other.id, 2).await;
    store.set_removal_pending(account.id, true).await.unwrap();
    // It was begun, and my-mail ended: half of an import is nobody's, whatever becomes of the account.
    let gone = account.id;
    store
        .step(move |db| {
            drop_of_account(db, other.id)?;
            drop_of_account(db, gone)?;
            clear_some(db)
        })
        .await
        .unwrap();
    store.close().await.unwrap();
    let store = open(root.path()).await;
    assert_eq!(count(&store, "import_items").await, 3);
    let left = store.imports().await.unwrap();
    assert_eq!(left.iter().map(|own| own.id).collect::<Vec<_>>(), [stays]);

    // The next start ends the removal.
    store.remove_account(account.id).await.unwrap();
    assert_eq!(count(&store, "import_items").await, 2);
    assert_eq!(count(&store, "imports").await, 1);
    assert_eq!(count(&store, "import_folders").await, 1);
    store.close().await.unwrap();
}

#[tokio::test]
async fn nothing_begins_for_an_account_that_is_going() {
    let (_root, store, account) = bench().await;
    let id = store
        .new_import(ImportKind::Mail, text("a"), NOW)
        .await
        .unwrap();
    store.set_removal_pending(account.id, true).await.unwrap();
    assert!(
        !store
            .begin_import(id, plan(account.id, Vec::new()))
            .await
            .unwrap()
    );
    let export = new_export(&store, account.id, Vec::new()).await;
    assert!(!store.begin_export(export).await.unwrap());
    store.close().await.unwrap();
}

#[tokio::test]
async fn results_are_kept_for_a_while() {
    let (_root, store, account) = bench().await;
    let day = 24 * 60 * 60 * 1000;
    let mut all = Vec::new();
    for number in 0..102 {
        let id = running(&store, account.id, 1).await;
        ask(&store, id, 1, 1).await;
        settle(&store, id, 1, ImportOutcome::There(None)).await;
        set(&store, id, ImportState::Checking).await;
        let end = store.end_import(
            id,
            ImportState::Done,
            ImportResult::default(),
            Vec::new(),
            at(number),
        );
        assert!(end.await.unwrap());
        all.push(id);
    }
    let runs = running(&store, account.id, 1).await;
    // Being taken out just now: it needs its rows.
    set(&store, all[20], ImportState::Removing).await;
    store.tidy_imports(at(30 * day + 50)).await.unwrap();
    let left = store.imports().await.unwrap();
    let ids: Vec<_> = left.iter().map(|own| own.id).collect();
    assert_eq!(ids, [&all[1..], &[runs]].concat());
    let with_items: Vec<_> = left
        .iter()
        .filter(|own| own.has_items)
        .map(|own| own.id)
        .collect();
    assert_eq!(with_items, [&all[20..=20], &all[50..], &[runs]].concat());
    // Nobody knows any more what came in with that one: it cannot be taken out, and does not end as if it had been.
    assert!(!set(&store, all[1], ImportState::Removing).await);
    assert_eq!(count(&store, "import_items").await, 54);
    store.close().await.unwrap();
}

#[tokio::test]
async fn another_mailbox_ends_what_went_into_the_old_one() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 4).await;
    ask(&store, id, 1, 1).await;
    settle(&store, id, 1, ImportOutcome::There(None)).await;
    ask(&store, id, 2, 2).await;
    let export = new_export(&store, account.id, Vec::new()).await;
    store.begin_export(export).await.unwrap();
    let key = account.id.to_string();
    store.step(move |db| leave(db, &key, at(3))).await.unwrap();
    let own = import(&store, id).await;
    assert_eq!(
        (own.state, own.ended_at, own.has_items),
        (ImportState::Stopped, Some(at(3)), false)
    );
    assert_eq!((own.result.there, own.result.unsure), (1, 1));
    assert_eq!(store.import_hours(account.id).await.unwrap(), []);
    let export = store.exports().await.unwrap().remove(0);
    assert_eq!(export.state, ExportState::Stopped);
    store.close().await.unwrap();
}

async fn new_export(
    store: &Store,
    account: AccountId,
    folders: Vec<my_mail_model::FolderId>,
) -> ExportId {
    let choice = ExportChoice {
        folders,
        from: Some(Timestamp::from_unix_millis(10)),
        until: Some(Timestamp::from_unix_millis(50)),
    };
    let place = ExportPlace::new(Path::new("/files")).unwrap();
    let id = store.new_export(account, ExportKind::Mbox, place, choice, NOW);
    id.await.unwrap()
}

/// Mail in an inbox, in Drafts with one that is only here, and in the archive.
async fn some_mail(store: &Store, account: &Account) -> Vec<my_mail_model::FolderId> {
    let account = account.id;
    store
        .call(move |connection, _| {
            let roles = [FolderRole::Inbox, FolderRole::Drafts, FolderRole::Archive];
            let folders = roles.map(|role| remote_folder(&format!("{role:?}"), role));
            let ids = add_folders(connection, account, folders.to_vec());
            let dates = [30, 9, 10, 49, 50];
            let messages = dates.map(|date| remote_message(&format!("m{date}"), date));
            add_messages(connection, ids[0], messages.to_vec());
            let draft = my_mail_model::DraftId::from_raw(1).unwrap();
            let here = remote_message(ServerId::of_draft(draft).as_str(), 20);
            add_messages(connection, ids[1], vec![here, remote_message("draft", 20)]);
            add_messages(connection, ids[2], vec![remote_message("other", 20)]);
            Ok(ids)
        })
        .await
        .unwrap()
}

/// The account is removed, my-mail ends, and it is undone.
async fn removed_and_undone(root: &Path, store: Store, account: AccountId) -> Store {
    store.set_removal_pending(account, true).await.unwrap();
    let export = store.exports().await.unwrap().remove(0).id;
    let paused = store.set_export_state(export, ExportState::Paused, None, NOW);
    assert!(!paused.await.unwrap());
    store.close().await.unwrap();
    let store = open(root).await;
    store.drop_new_imports().await.unwrap();
    assert!(store.exports().await.unwrap()[0].is_suspended);
    store.set_removal_pending(account, false).await.unwrap();
    store
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one story, each step on the last")]
async fn an_export_goes_message_by_message() {
    let (root, store, account) = bench().await;
    let folders = some_mail(&store, &account).await;
    let id = new_export(&store, account.id, folders[..2].to_vec()).await;
    let given_up = new_export(&store, account.id, folders.clone()).await;
    assert!(store.drop_export(given_up).await.unwrap());
    let own = store.exports().await.unwrap().remove(0);
    assert_eq!(
        (own.id, own.state, own.chosen, own.bytes),
        (id, ExportState::New, 4, 4000)
    );
    assert!(store.begin_export(id).await.unwrap());
    assert!(!store.begin_export(id).await.unwrap() && !store.drop_export(id).await.unwrap());

    let items = store.waiting_export_items(id, None, 10).await.unwrap();
    let dates: Vec<_> = items
        .iter()
        .map(|own| (own.folder, own.date.unix_millis()))
        .collect();
    assert_eq!(
        dates,
        [
            (folders[0], 10),
            (folders[0], 30),
            (folders[0], 49),
            (folders[1], 20)
        ]
    );
    let after = store.waiting_export_items(id, Some(items[1]), 1).await;
    assert_eq!(after.unwrap(), [items[2]]);
    let samples = store.export_samples(id).await.unwrap();
    assert_eq!(samples, [items[3], items[2], items[1]]);

    let set = async |state| store.set_export_state(id, state, None, at(4)).await;
    assert!(set(ExportState::Running).await.unwrap());
    assert!(!set(ExportState::Done).await.unwrap() && !set(ExportState::New).await.unwrap());
    assert!(set(ExportState::Waiting).await.is_err());
    let inbox = store
        .new_export_file(id, folders[0], text("Inbox.mbox"))
        .await
        .unwrap();
    let outcomes = vec![
        (items[0].id, ExportOutcome::Written),
        (items[1].id, ExportOutcome::Gone),
    ];
    store
        .wrote_export(id, inbox, 500, false, outcomes)
        .await
        .unwrap();

    // One that was given first, then those that wait.
    let samples = store.export_samples(id).await.unwrap();
    assert_eq!(samples, [items[0], items[3], items[2]]);

    let store = removed_and_undone(root.path(), store, account.id).await;
    let own = store.exports().await.unwrap().remove(0);
    assert_eq!((own.state, own.is_suspended), (ExportState::Running, false));
    assert_eq!((own.written, own.failed), (1, 1));
    let file = store.export_files(id).await.unwrap().remove(0);
    assert_eq!(
        (file.id, file.safe_bytes, file.is_whole),
        (inbox, 500, false)
    );
    assert_eq!((file.folder, file.name), (folders[0], text("Inbox.mbox")));

    let drafts = store
        .new_export_file(id, folders[1], text("Drafts.mbox"))
        .await
        .unwrap();
    assert_eq!(drafts, 2);
    let failed = ExportOutcome::Failed("no_answer".into());
    // The first was written before; it counts once.
    let outcomes = vec![
        (items[0].id, failed.clone()),
        (items[2].id, ExportOutcome::Written),
        (items[3].id, failed),
    ];
    store
        .wrote_export(id, inbox, 900, true, outcomes)
        .await
        .unwrap();
    let failures = store.export_failures(id, 0, 9).await.unwrap();
    let words: Vec<_> = failures
        .iter()
        .map(|(own, why)| (own.id, why.as_deref()))
        .collect();
    assert_eq!(
        words,
        [(items[1].id, None), (items[3].id, Some("no_answer"))]
    );
    assert!(
        store
            .set_export_state(id, ExportState::Done, None, at(4))
            .await
            .unwrap()
    );
    let own = store.exports().await.unwrap().remove(0);
    assert_eq!((own.written, own.failed, own.ended_at), (2, 2, Some(at(4))));
    assert!(
        !store
            .set_export_state(id, ExportState::Running, None, NOW)
            .await
            .unwrap()
    );

    store.set_removal_pending(account.id, true).await.unwrap();
    store.remove_account(account.id).await.unwrap();
    assert_eq!(
        count(&store, "export_items").await + count(&store, "exports").await,
        0
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn an_export_is_counted_before_it_begins() {
    let (_root, store, account) = bench().await;
    let folders = some_mail(&store, &account).await;
    let choice = |folders: &[my_mail_model::FolderId], from, until| ExportChoice {
        folders: folders.to_vec(),
        from: Some(Timestamp::from_unix_millis(from)),
        until: Some(Timestamp::from_unix_millis(until)),
    };
    let sums = async |choice| store.export_sums(account.id, choice).await.unwrap();
    let all = sums(choice(&folders, 10, 50)).await;
    // As many as are taken in then; the draft that is only here is not one of them.
    assert_eq!(
        all.folders,
        [(folders[0], 3), (folders[1], 1), (folders[2], 1)]
    );
    assert_eq!((all.messages, all.bytes), (5, 5000));
    let one = sums(choice(&folders[2..], 0, 50)).await;
    assert_eq!((one.messages, one.folders), (1, vec![(folders[2], 1)]));
    assert_eq!(sums(choice(&folders, 60, 70)).await, ExportSums::default());
    assert_eq!(sums(choice(&[], 0, 70)).await, ExportSums::default());
    // One whose size nobody knows counts as the others do.
    store
        .call(|connection, _| {
            let sql = "UPDATE messages SET size = 0 WHERE server_id = 'm30'";
            assert_eq!(connection.execute(sql, []).unwrap(), 1);
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(sums(choice(&folders[..1], 10, 50)).await.bytes, 3000);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_file_that_is_gone_is_written_again() {
    let (_root, store, account) = bench().await;
    let folders = some_mail(&store, &account).await;
    let id = new_export(&store, account.id, folders[..2].to_vec()).await;
    store.begin_export(id).await.unwrap();
    let running = store.set_export_state(id, ExportState::Running, None, NOW);
    assert!(running.await.unwrap());
    let items = store.waiting_export_items(id, None, 10).await.unwrap();
    let mut files = Vec::new();
    for (name, folder) in [("Inbox.mbox", folders[0]), ("Drafts.mbox", folders[1])] {
        files.push(store.new_export_file(id, folder, text(name)).await.unwrap());
    }
    let inbox = vec![
        (items[0].id, ExportOutcome::Written),
        (items[1].id, ExportOutcome::Written),
        (items[2].id, ExportOutcome::Gone),
    ];
    let drafts = vec![(items[3].id, ExportOutcome::Written)];
    store
        .wrote_export(id, files[0], 500, true, inbox)
        .await
        .unwrap();
    store
        .wrote_export(id, files[1], 90, true, drafts)
        .await
        .unwrap();
    store.redo_export_file(id, files[0]).await.unwrap();
    // What was in the file waits again; what was not, and the other file, stay as they were.
    let waiting = store.waiting_export_items(id, None, 10).await.unwrap();
    assert_eq!(waiting, items[..2]);
    let own = store.exports().await.unwrap().remove(0);
    assert_eq!((own.written, own.failed), (1, 1));
    let files = store.export_files(id).await.unwrap();
    let stand: Vec<_> = files
        .iter()
        .map(|own| (own.safe_bytes, own.is_whole))
        .collect();
    assert_eq!(stand, [(0, false), (90, true)]);
    store.close().await.unwrap();
}

/// In a mailbox that has labels the lists show a message in one folder, and it is saved with every other one it lies in, once.
#[tokio::test]
async fn an_export_takes_what_is_shown_elsewhere_too() {
    use my_mail_model::{Place, Places};
    let (_root, store, account) = bench().await;
    let folders = some_mail(&store, &account).await;
    store
        .call(|connection, _| {
            let put = |server_id: &str, places: &[Place]| {
                let places: Places = places.iter().copied().collect();
                let sql = "UPDATE messages SET places = ?2 WHERE server_id = ?1";
                let changed = connection.execute(sql, params![server_id, places.bits()]);
                assert_eq!(changed.unwrap(), 1);
            };
            put("m30", &[Place::Inbox]);
            put("draft", &[Place::Drafts, Place::Inbox]);
            put("other", &[Place::Inbox, Place::Bin]);
            Ok(())
        })
        .await
        .unwrap();
    let chosen = async |folders: &[my_mail_model::FolderId]| {
        let id = new_export(&store, account.id, folders.to_vec()).await;
        let items = store.waiting_export_items(id, None, 10).await.unwrap();
        items
            .iter()
            .map(|item| (item.folder, item.date.unix_millis()))
            .collect::<Vec<_>>()
    };
    let (inbox, drafts) = (folders[0], folders[1]);
    let mail = [(inbox, 10), (inbox, 30), (inbox, 49)];
    assert_eq!(
        chosen(&[inbox]).await,
        [mail[0], (inbox, 20), mail[1], mail[2]]
    );
    assert_eq!(
        chosen(&[inbox, drafts]).await,
        [mail[0], mail[1], mail[2], (drafts, 20)]
    );
    assert_eq!(chosen(&[drafts]).await, [(drafts, 20)]);
    store.close().await.unwrap();
}

#[test]
fn nothing_of_the_file_is_in_a_log() {
    let shown = format!(
        "{:?} {:?} {:?}",
        text("secret"),
        put(9),
        ExportPlace::new(Path::new("/home/secret"))
    );
    assert!(!shown.contains("secret") && !shown.contains("example") && !shown.contains("9, 9"));
}

/// One thing the core can do, right or wrong.
#[derive(Debug, Clone, Copy)]
enum Step {
    Ask(u8, u8),
    There(u8),
    Again(u8),
    Look(u8),
    Fail(u8),
    Remove,
    Undo,
    /// It ends, and starts again.
    Restart,
    Pause,
    Run,
}

fn step() -> impl Strategy<Value = Step> {
    let item = 1..6_u8;
    prop_oneof![
        5 => (item.clone(), 1..4_u8).prop_map(|(item, number)| Step::Ask(item, number)),
        3 => item.clone().prop_map(Step::There),
        2 => item.clone().prop_map(Step::Again),
        1 => item.clone().prop_map(Step::Look),
        1 => item.prop_map(Step::Fail),
        1 => Just(Step::Remove),
        2 => Just(Step::Undo),
        1 => Just(Step::Restart),
        1 => Just(Step::Pause),
        3 => Just(Step::Run),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]
    /// Whatever is done in whatever order: no message is lost or counted twice, no two with the same bytes are in or on their way
    /// together, and nothing begins unless it runs and its account stays.
    #[test]
    fn the_numbers_always_add_up(steps in prop::collection::vec(step(), 1..40)) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let (root, mut store, account) = bench().await;
            let id = running(&store, account.id, 5).await;
            let (mut runs, mut stays) = (true, true);
            let mut on_the_way: BTreeMap<i64, u8> = BTreeMap::new();
            let mut is_in: BTreeMap<i64, u8> = BTreeMap::new();
            for step in steps {
                match step {
                    Step::Ask(item, number) => {
                        let twin = on_the_way.values().chain(is_in.values()).any(|own| *own == number);
                        if ask(&store, id, item.into(), number).await == AskedImport::Go {
                            assert!(runs && stays && !twin);
                            on_the_way.insert(item.into(), number);
                        }
                    }
                    Step::There(item) => {
                        let item = i64::from(item);
                        let was_settled = settle(&store, id, item, ImportOutcome::There(None)).await;
                        let number = on_the_way.remove(&item);
                        assert_eq!(was_settled, number.is_some());
                        is_in.extend(number.map(|number| (item, number)));
                    }
                    Step::Again(item) => {
                        let was_settled = settle(&store, id, item.into(), ImportOutcome::Again).await;
                        assert_eq!(was_settled, on_the_way.remove(&item.into()).is_some());
                    }
                    Step::Look(item) => {
                        let outcome = ImportOutcome::LookAt { at: NOW, was_looked_for: true };
                        let was_settled = settle(&store, id, item.into(), outcome).await;
                        assert_eq!(was_settled, on_the_way.contains_key(&item.into()));
                    }
                    Step::Fail(item) => {
                        settle(&store, id, item.into(), ImportOutcome::Failed("refused".into())).await;
                        on_the_way.remove(&item.into());
                    }
                    Step::Remove => {
                        store.set_removal_pending(account.id, true).await.unwrap();
                        stays = false;
                    }
                    Step::Undo => {
                        store.set_removal_pending(account.id, false).await.unwrap();
                        stays = true;
                    }
                    Step::Restart => {
                        store.close().await.unwrap();
                        store = open(root.path()).await;
                        store.drop_new_imports().await.unwrap();
                        store.begin_import_run(id, NOW).await.unwrap();
                        let look = store.import_items_to_look_for(id, NOW, 9).await.unwrap();
                        assert_eq!(look.len(), on_the_way.len());
                    }
                    Step::Pause => {
                        assert_eq!(set(&store, id, ImportState::Paused).await, stays);
                        runs &= !stays;
                    }
                    Step::Run => {
                        assert_eq!(set(&store, id, ImportState::Running).await, stays);
                        runs |= stays;
                    }
                }
                let sums = sums(&store, id).await;
                assert_eq!((sums.all(), sums.done_bytes + sums.open_bytes), (5, 500));
                assert_eq!(sums.asked, on_the_way.len() as u64);
                assert_eq!(sums.there, is_in.len() as u64);
                assert_eq!(list(&store, id).await.len() as u64, sums.failed);
            }
            store.close().await.unwrap();
        });
    }
}

#[tokio::test]
async fn a_large_import_goes_in_short_steps() {
    let (_root, store, account) = bench().await;
    running(&store, account.id, 10_001).await;
    store.set_removal_pending(account.id, true).await.unwrap();
    // Others are served in between, and see a part of it deleted.
    let others = async {
        let mut seen = Vec::new();
        while seen.last() != Some(&0) {
            seen.push(count(&store, "import_items").await);
        }
        seen
    };
    let (removed, seen) = tokio::join!(store.remove_account(account.id), others);
    removed.unwrap();
    assert!(
        seen.iter().any(|left| (1..10_001).contains(left)),
        "{seen:?}"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn what_nobody_knows_is_told_and_left_alone() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 2).await;
    let unsure = || ImportOutcome::Unsure("unsure".into());
    assert!(!settle(&store, id, 1, unsure()).await);
    ask(&store, id, 1, 1).await;
    assert!(settle(&store, id, 1, unsure()).await);
    assert!(!settle(&store, id, 1, ImportOutcome::There(None)).await);
    // It is not one of those that failed because of the server, and it is not sent again.
    store.give_back_import_items(id, vec![1]).await.unwrap();
    assert_eq!(ask(&store, id, 1, 1).await, AskedImport::NotNow);
    let sums = sums(&store, id).await;
    assert_eq!((sums.unsure, sums.waiting, sums.all()), (1, 1, 2));
    assert_eq!(list(&store, id).await, [(Some(1), "unsure".to_owned())]);

    settle(&store, id, 2, ImportOutcome::Failed("damaged".into())).await;
    set(&store, id, ImportState::Checking).await;
    let result = ImportResult {
        unsure: 1,
        failed: 1,
        ..ImportResult::default()
    };
    let end = store.end_import(id, ImportState::Done, result, Vec::new(), NOW);
    assert!(end.await.unwrap());
    assert_eq!(import(&store, id).await.result, result);
    set(&store, id, ImportState::Removing).await;
    let to_remove = store.import_items_to_remove(id, 0, 9).await.unwrap();
    assert_eq!(to_remove, []);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_start_ends_the_deleting_of_what_was_not_chosen() {
    let (root, store, account) = bench().await;
    let id = store
        .new_import(ImportKind::Mail, text("a"), NOW)
        .await
        .unwrap();
    let items = vec![item(1, 0), item(2, 1)];
    store.add_import_items(id, items).await.unwrap();
    let plan = plan(account.id, vec![folder(1, 1, true), folder(2, 1, false)]);
    // my-mail ends right after it began.
    store.step(move |db| begin(db, id, &plan)).await.unwrap();
    store.close().await.unwrap();
    let store = open(root.path()).await;
    store.drop_new_imports().await.unwrap();
    assert_eq!(count(&store, "import_items").await, 1);
    assert_eq!(import(&store, id).await.state, ImportState::Queued);
    store.close().await.unwrap();
}

#[tokio::test]
async fn the_files_can_be_in_another_place() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 1).await;
    assert!(store.set_import_record(id, text("moved")).await.unwrap());
    assert_eq!(store.import_record(id).await.unwrap(), Some(text("moved")));
    set(&store, id, ImportState::Stopping).await;
    assert!(!store.set_import_record(id, text("late")).await.unwrap());
    assert_eq!(store.import_record(id).await.unwrap(), Some(text("moved")));
    store.close().await.unwrap();
}

#[tokio::test]
async fn what_is_not_known_any_more_cannot_be_taken_out() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 1).await;
    set(&store, id, ImportState::Stopping).await;
    let stopped = ImportState::Stopped;
    let end = store.end_import(id, stopped, ImportResult::default(), Vec::new(), NOW);
    assert!(end.await.unwrap());
    store.tidy_imports(at(KEPT_MILLIS + 1)).await.unwrap();
    let removing = store.set_import_state(id, ImportState::Removing, None, NOW);
    assert!(!removing.await.unwrap());
    assert_eq!(import(&store, id).await.state, stopped);
    store.close().await.unwrap();
}

/// Puts messages 1 to `count` into the folder, each under the id `id<number>`.
async fn all_there(store: &Store, id: ImportId, count: u8) {
    all_from(store, id, 1..=count).await;
}

async fn all_from(store: &Store, id: ImportId, numbers: std::ops::RangeInclusive<u8>) {
    for number in numbers {
        ask(store, id, number.into(), number).await;
        let there = ImportOutcome::There(Some(format!("id{number}")));
        assert!(settle(store, id, number.into(), there).await);
    }
}

#[tokio::test]
async fn each_message_is_looked_at_once() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 8).await;
    all_there(&store, id, 7).await;
    let next = async |after, limit| {
        let items = store.import_items_to_look_at(id, after, limit).await;
        items.unwrap()
    };
    let numbers = |items: &[ItemInAccount]| items.iter().map(|own| own.id).collect::<Vec<_>>();
    assert_eq!(numbers(&next(0, 3).await), [1, 2, 3]);
    let items = next(5, 9).await;
    assert_eq!(numbers(&items), [6, 7]);
    // With all that was sent.
    assert_eq!((items[1].folder, &items[1].put), (1, &put(7)));
    assert_eq!(items[1].remote_id.as_deref(), Some("id7"));
    let looks = vec![
        (1, ImportLook::There(None)),
        (2, ImportLook::There(Some("new".to_owned()))),
        (3, ImportLook::Vanished("vanished".to_owned())),
        (4, ImportLook::Unsure("unsure".to_owned())),
        // It never came in.
        (8, ImportLook::Vanished("vanished".to_owned())),
    ];
    let lost = vec![
        loss(Some(1), "flag"),
        loss(Some(8), "flag"),
        loss(Some(5), "flag"),
    ];
    for _ in 0..2 {
        // Twice, as when my-mail was cut off before it knew: it counts once.
        store
            .looked_at_import_items(id, looks.clone(), lost.clone())
            .await
            .unwrap();
    }
    assert_eq!(numbers(&next(0, 9).await), [5, 6, 7]);
    let sums = sums(&store, id).await;
    assert_eq!((sums.there, sums.failed, sums.unsure), (5, 1, 1));
    let mut losses = list(&store, id).await;
    losses.sort();
    let expected = [(1, "flag"), (3, "vanished"), (4, "unsure")];
    assert_eq!(
        losses,
        expected.map(|(item, what)| (Some(item), what.to_owned()))
    );
    // Nothing is looked at while the account goes, or when it waits.
    store.set_removal_pending(account.id, true).await.unwrap();
    assert_eq!(next(0, 9).await, []);
    store.set_removal_pending(account.id, false).await.unwrap();
    assert!(set(&store, id, ImportState::Paused).await);
    assert_eq!(next(0, 9).await, []);
    // Of several, and under another id, it was only found: those stay.
    assert!(set(&store, id, ImportState::Stopping).await);
    store
        .end_import(
            id,
            ImportState::Stopped,
            ImportResult::default(),
            Vec::new(),
            NOW,
        )
        .await
        .unwrap();
    assert!(set(&store, id, ImportState::Removing).await);
    let left = store.import_items_to_remove(id, 0, 9).await.unwrap();
    let ids: Vec<_> = left
        .iter()
        .map(|own| own.remote_id.as_deref().unwrap())
        .collect();
    assert_eq!(ids, ["id5", "id6", "id7"]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn others_with_the_same_number_are_known() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 5).await;
    // The same number with something else in it.
    for (item, last) in [(1, 1), (2, 2), (3, 3)] {
        let own = ImportPut {
            sha256: [last; 32],
            ..put(9)
        };
        let asked = store.ask_import_item(id, item, own, Vec::new(), NOW).await;
        assert_eq!(asked.unwrap(), AskedImport::Go);
    }
    ask(&store, id, 4, 4).await;
    settle(&store, id, 1, ImportOutcome::There(Some("one".to_owned()))).await;
    settle(&store, id, 2, ImportOutcome::There(None)).await;
    settle(&store, id, 4, ImportOutcome::There(Some("four".to_owned()))).await;
    let of = async |item| store.import_namesakes(id, item).await.unwrap();
    assert_eq!(of(3).await, ["one"]);
    assert_eq!(of(1).await, [""; 0]);
    assert_eq!(of(4).await, [""; 0]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn folders_can_be_added_named_and_made_anew() {
    let (root, store, account) = bench().await;
    let id = running(&store, account.id, 5).await;
    let root_folder = ImportFolder {
        state: FolderState::Asked,
        ..folder(0, 0, true)
    };
    let number = store.add_import_folder(id, root_folder.clone()).await;
    assert_eq!(number.unwrap(), 2);
    store
        .name_import_folder(id, text("Imported from old 2"))
        .await
        .unwrap();
    // One is there, one was there before, one is on its way, one waits.
    ask(&store, id, 1, 1).await;
    settle(&store, id, 1, ImportOutcome::There(Some("one".to_owned()))).await;
    let known = vec![(put(2).message_id, Timestamp::from_unix_millis(5_900))];
    store
        .compare_import_folder(id, 1, known, true, true)
        .await
        .unwrap();
    assert_eq!(ask(&store, id, 2, 2).await, AskedImport::Already);
    ask(&store, id, 3, 3).await;
    // One that is not there is not gone.
    store.renew_import_folder(id, 2).await.unwrap();
    store.renew_import_folder(id, 9).await.unwrap();
    assert_eq!(store.import_folders(id).await.unwrap().len(), 2);
    store.renew_import_folder(id, 1).await.unwrap();
    store.close().await.unwrap();

    let store = open(root.path()).await;
    assert_eq!(
        import(&store, id).await.new_name,
        Some(text("Imported from old 2"))
    );
    let folders = store.import_folders(id).await.unwrap();
    let states: Vec<_> = folders
        .iter()
        .map(|own| (own.folder, own.path.is_some(), own.state.clone()))
        .collect();
    let expected = [
        (1, true, FolderState::Wanted),
        (2, true, FolderState::Asked),
        (3, false, there(true)),
    ];
    assert_eq!(states, expected);
    let waiting = store.waiting_import_items(id, 0, 9).await.unwrap();
    let waiting: Vec<_> = waiting.iter().map(|own| own.id).collect();
    assert_eq!(waiting, [3, 4, 5]);
    // What went into the old one is counted there.
    let sums = store.import_sums(id).await.unwrap();
    let old = sums.iter().find(|(folder, _)| *folder == 3).unwrap().1;
    assert_eq!((old.there, old.already), (1, 1));
    // What the old one had is not in the new one.
    store
        .set_import_folder(id, 1, None, there(true))
        .await
        .unwrap();
    assert_eq!(ask(&store, id, 4, 2).await, AskedImport::Go);
    store.close().await.unwrap();
}

#[tokio::test]
async fn several_are_asked_for_at_once() {
    use AskedImport::{Go, Later, NotNow};
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 4).await;
    let ask = |item, number| ImportToAsk {
        item,
        put: put(number),
        lost: Vec::new(),
        is_there: false,
    };
    // The third is the same as the first, which is on its way with it; the fifth is none of the import's.
    let items = vec![ask(1, 1), ask(2, 2), ask(3, 1), ask(5, 5)];
    let asked = store.ask_import_items(id, items, NOW).await.unwrap();
    assert_eq!(asked, [Go, Go, Later, NotNow]);
    let waiting = store.waiting_import_items(id, 0, 9).await.unwrap();
    let waiting: Vec<_> = waiting.iter().map(|own| own.id).collect();
    assert_eq!(waiting, [3, 4]);
    let hours = store.import_hours(account.id).await.unwrap();
    assert_eq!(hours.iter().map(|(_, bytes)| bytes).sum::<u64>(), 20);
    assert_eq!(
        store.ask_import_items(id, Vec::new(), NOW).await.unwrap(),
        []
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn what_was_sent_again_and_what_went_with_a_folder_is_looked_at_once_more() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 4).await;
    // The first answer of the second and of the third never came.
    for number in [2, 3] {
        ask(&store, id, number.into(), number).await;
        store.begin_import_run(id, NOW).await.unwrap();
        assert!(settle(&store, id, number.into(), ImportOutcome::Again).await);
    }
    all_there(&store, id, 4).await;
    let again = async |after, limit| {
        let items = store.import_items_in_doubt(id, after, limit).await;
        let items = items.unwrap().into_iter();
        items.map(|own| (own.id, own.tries)).collect::<Vec<_>>()
    };
    // Not while more is sent.
    assert_eq!(again(0, 9).await, []);
    assert!(set(&store, id, ImportState::Checking).await);
    assert_eq!(again(0, 9).await, [(2, 2), (3, 2)]);
    assert_eq!(again(0, 1).await, [(2, 2)]);
    assert_eq!(again(2, 9).await, [(3, 2)]);

    let unseen = async || {
        let items = store.import_items_to_look_at(id, 0, 9).await.unwrap();
        items.into_iter().map(|own| own.id).collect::<Vec<_>>()
    };
    let there = |item| (item, ImportLook::There(None));
    let looks = [1, 2, 3].map(there).to_vec();
    let looks = looks.into_iter().chain([(4, gone())]).collect();
    store
        .looked_at_import_items(id, looks, Vec::new())
        .await
        .unwrap();
    assert_eq!(unseen().await, [0_i64; 0]);
    // Another folder has nothing to do with it, and what did not come in stays as it is.
    store.look_at_import_folder_again(id, 2).await.unwrap();
    assert_eq!(unseen().await, [0_i64; 0]);
    store.look_at_import_folder_again(id, 1).await.unwrap();
    assert_eq!(unseen().await, [1, 2, 3]);
}

fn gone() -> ImportLook {
    ImportLook::Vanished("vanished".to_owned())
}

#[tokio::test]
async fn only_an_answer_that_never_came_is_a_doubt() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 5).await;
    // Refused; held up twice; without an answer; cut off; and one the reader could not give after its answer never came.
    ask(&store, id, 1, 1).await;
    settle(&store, id, 1, ImportOutcome::Again).await;
    for _ in 0..2 {
        ask(&store, id, 2, 2).await;
        assert!(settle(&store, id, 2, ImportOutcome::Held).await);
    }
    let later = ImportOutcome::LookAt {
        at: at(1),
        was_looked_for: false,
    };
    ask(&store, id, 3, 3).await;
    settle(&store, id, 3, later.clone()).await;
    settle(&store, id, 3, ImportOutcome::Again).await;
    ask(&store, id, 4, 4).await;
    store.begin_import_run(id, NOW).await.unwrap();
    settle(&store, id, 4, ImportOutcome::Again).await;
    ask(&store, id, 5, 5).await;
    settle(&store, id, 5, later).await;
    settle(&store, id, 5, ImportOutcome::Again).await;
    settle(&store, id, 5, ImportOutcome::Failed("damaged".into())).await;

    let waiting = store.waiting_import_items(id, 0, 9).await.unwrap();
    let tries: Vec<_> = waiting.iter().map(|own| (own.id, own.tries)).collect();
    assert_eq!(tries, [(1, 1), (2, 0), (3, 1), (4, 1)]);
    all_there(&store, id, 4).await;
    assert!(set(&store, id, ImportState::Checking).await);
    let doubt = store.import_items_in_doubt(id, 0, 9).await.unwrap();
    let doubt: Vec<_> = doubt.iter().map(|own| (own.id, own.tries)).collect();
    assert_eq!(doubt, [(3, 2), (4, 2)]);
    let missing = store.missing_import_items(id, 0, 9).await.unwrap();
    let missing: Vec<_> = missing
        .iter()
        .map(|own| (own.id, own.is_in_doubt))
        .collect();
    assert_eq!(missing, [(5, true)]);
    store.close().await.unwrap();
}

/// Messages 1 to 5 are missing as far as anybody knows: one was refused, three never had an answer, and one was taken and not shown.
async fn missing(store: &Store, id: ImportId) {
    ask(store, id, 1, 1).await;
    settle(store, id, 1, ImportOutcome::Failed("refused".into())).await;
    for number in 2..=4 {
        ask(store, id, number.into(), number).await;
        let later = ImportOutcome::LookAt {
            at: at(1),
            was_looked_for: false,
        };
        settle(store, id, number.into(), later).await;
        let failed = ImportOutcome::Failed("no_answer".into());
        settle(store, id, number.into(), failed).await;
    }
    ask(store, id, 5, 5).await;
    let there = ImportOutcome::There(Some("id5".into()));
    settle(store, id, 5, there).await;
    let gone = vec![(5, ImportLook::Vanished("vanished".to_owned()))];
    store
        .looked_at_import_items(id, gone, Vec::new())
        .await
        .unwrap();
}

#[tokio::test]
async fn what_is_missing_is_looked_for_once_more() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 5).await;
    missing(&store, id).await;
    let next = async |after, limit| {
        let items = store.missing_import_items(id, after, limit).await.unwrap();
        items.into_iter().map(|own| own.id).collect::<Vec<_>>()
    };
    // Not while more is sent.
    assert_eq!(next(0, 9).await, [] as [i64; 0]);
    assert!(set(&store, id, ImportState::Checking).await);
    assert_eq!(next(0, 9).await, [2, 3, 4, 5]);
    assert_eq!(next(2, 2).await, [3, 4]);
    let looks = vec![
        // It was refused: certainly not there.
        (1, ImportLook::There(None)),
        (2, ImportLook::There(Some("late".to_owned()))),
        (3, ImportLook::Vanished("vanished".to_owned())),
        (5, ImportLook::There(Some("id5".to_owned()))),
    ];
    let lost = vec![loss(Some(2), "flag"), loss(Some(3), "flag")];
    for _ in 0..2 {
        let looked = store.looked_for_missing_import_items(id, looks.clone(), lost.clone());
        looked.await.unwrap();
    }
    assert_eq!(next(0, 9).await, [3, 4]);
    // The one that was looked for is missing; of the other nobody knows.
    let unsure = store.missing_import_items_are_unsure(id, "unsure".to_owned());
    unsure.await.unwrap();
    let sums = sums(&store, id).await;
    assert_eq!((sums.there, sums.failed, sums.unsure), (2, 2, 1));
    let mut losses = list(&store, id).await;
    losses.sort();
    let expected = [(1, "refused"), (2, "flag"), (3, "no_answer"), (4, "unsure")];
    assert_eq!(
        losses,
        expected.map(|(item, what)| (Some(item), what.to_owned()))
    );
    store.close().await.unwrap();
}

/// The answer to one never came, and nobody can look for it: it is not certain, and the import can end.
#[tokio::test]
async fn one_without_an_answer_is_not_certain_when_nobody_looks() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    for number in 1..=2 {
        ask(&store, id, number.into(), number).await;
    }
    let later = ImportOutcome::LookAt {
        at: at(1),
        was_looked_for: true,
    };
    settle(&store, id, 1, later).await;
    assert!(set(&store, id, ImportState::Stopping).await);
    let unsure = store.missing_import_items_are_unsure(id, "not_looked".to_owned());
    unsure.await.unwrap();
    let sums = sums(&store, id).await;
    assert_eq!((sums.asked, sums.unsure, sums.waiting), (0, 2, 1));
    let mut losses = list(&store, id).await;
    losses.sort();
    let expected = [1, 2].map(|item| (Some(item), "not_looked".to_owned()));
    assert_eq!(losses, expected);
    assert_eq!(store.next_import_look(id).await.unwrap(), None);
    store.close().await.unwrap();
}

/// One that is told as not certain can still arrive: then it is in, and out of the list. One that does not stays as it is.
#[tokio::test]
async fn what_is_not_certain_is_looked_for_once_more() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 3).await;
    for number in 1..=3 {
        ask(&store, id, number.into(), number).await;
        let later = ImportOutcome::LookAt {
            at: at(1),
            was_looked_for: true,
        };
        settle(&store, id, number.into(), later).await;
        let unsure = ImportOutcome::Unsure("not_shown".into());
        assert!(settle(&store, id, number.into(), unsure).await);
    }
    assert!(set(&store, id, ImportState::Checking).await);
    let items = store.missing_import_items(id, 0, 9).await.unwrap();
    let items: Vec<_> = items.iter().map(|own| (own.id, own.is_unsure)).collect();
    assert_eq!(items, [(1, true), (2, true), (3, true)]);
    let looks = vec![
        (1, ImportLook::There(Some("late".to_owned()))),
        (2, ImportLook::Vanished("vanished".to_owned())),
        (3, ImportLook::Unsure("alike".to_owned())),
    ];
    let looked = store.looked_for_missing_import_items(id, looks, Vec::new());
    looked.await.unwrap();
    let sums = sums(&store, id).await;
    assert_eq!((sums.there, sums.failed, sums.unsure), (1, 0, 2));
    let words = ["not_shown", "alike", "vanished"].map(str::to_owned);
    let counts = store.import_losses_with(id, words.to_vec()).await.unwrap();
    assert_eq!(counts, [1, 1, 0]);
    store.close().await.unwrap();
}

/// Only what the server's own answer named is taken out, and only under that id.
#[tokio::test]
async fn what_was_only_found_is_never_to_be_taken_out() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 7).await;
    let name = |item: i64| Some(format!("id{item}"));
    for number in 1..=7 {
        ask(&store, id, number.into(), number).await;
    }
    settle(&store, id, 1, ImportOutcome::There(name(1))).await;
    settle(&store, id, 2, ImportOutcome::There(None)).await;
    settle(&store, id, 3, ImportOutcome::Found(name(3))).await;
    settle(&store, id, 4, ImportOutcome::Found(None)).await;
    for item in 5..=7 {
        settle(&store, id, item, ImportOutcome::There(name(item))).await;
    }
    let sums = async || {
        let sums = store.import_sums(id).await.unwrap()[0].1;
        (sums.there, sums.unnamed)
    };
    assert_eq!(sums().await, (7, 3));
    let looks = vec![
        (1, ImportLook::There(name(1))),
        (2, ImportLook::There(name(2))),
        // Under another id, of several, and gone.
        (5, ImportLook::There(name(50))),
        (6, ImportLook::There(None)),
        (7, gone()),
    ];
    let looked = store.looked_at_import_items(id, looks, Vec::new());
    looked.await.unwrap();
    assert_eq!(sums().await, (6, 5));
    assert!(set(&store, id, ImportState::Checking).await);
    // Another one is there in its place.
    let looks = vec![(7, ImportLook::There(name(70)))];
    let looked = store.looked_for_missing_import_items(id, looks, Vec::new());
    looked.await.unwrap();
    assert_eq!(sums().await, (7, 6));
    let result = ImportResult {
        there: 7,
        unnamed: 6,
        ..ImportResult::default()
    };
    let ended = store.end_import(id, ImportState::Done, result, Vec::new(), NOW);
    assert!(ended.await.unwrap());
    assert_eq!(import(&store, id).await.result, result);
    assert!(set(&store, id, ImportState::Removing).await);
    let items = store.import_items_to_remove(id, 0, 9).await.unwrap();
    let items: Vec<_> = items
        .into_iter()
        .map(|own| (own.id, own.remote_id))
        .collect();
    assert_eq!(items, [(1, name(1))]);
    // Nobody could tell it any more when it was to go.
    let end = RemovedAs::Unsure;
    let removed = store.removed_import_items(id, vec![RemovedItem { id: 1, end }]);
    removed.await.unwrap();
    assert_eq!(sums().await, (7, 7));
    let result = ImportResult {
        there: 7,
        unnamed: 6,
        changed: 1,
        ..ImportResult::default()
    };
    let ended = store.end_import(id, ImportState::Removed, result, Vec::new(), NOW);
    assert!(ended.await.unwrap());
    assert_eq!(import(&store, id).await.result, result);
    store.close().await.unwrap();
}

/// One the server named, that was hidden for a while and is there again under the same id, is still the one it named.
#[tokio::test]
async fn what_comes_back_under_its_id_is_the_one_the_server_named() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 5).await;
    missing(&store, id).await;
    assert!(set(&store, id, ImportState::Checking).await);
    let looks = vec![(5, ImportLook::There(Some("id5".to_owned())))];
    let looked = store.looked_for_missing_import_items(id, looks, Vec::new());
    looked.await.unwrap();
    let sums = store.import_sums(id).await.unwrap()[0].1;
    assert_eq!((sums.there, sums.unnamed), (1, 0));
    store.close().await.unwrap();
}

/// The folder is gone, and another is made. What may have gone into the old one says nothing about the new one: it stays with the old
/// one's row, which has no path, so nobody looks for it anywhere. Only what is sent again belongs to the new one, without its doubt.
#[tokio::test]
async fn a_doubt_goes_with_its_folder() {
    let (_root, store, account) = bench().await;
    let id = running(&store, account.id, 7).await;
    missing(&store, id).await;
    // One waits after a doubt, and one is on its way.
    for number in [6, 7] {
        ask(&store, id, number.into(), number).await;
        store.begin_import_run(id, NOW).await.unwrap();
    }
    settle(&store, id, 6, ImportOutcome::Again).await;
    store.renew_import_folder(id, 1).await.unwrap();
    store
        .set_import_folder(id, 1, None, there(true))
        .await
        .unwrap();
    all_from(&store, id, 6..=7).await;
    assert!(set(&store, id, ImportState::Checking).await);
    let doubt = store.import_items_in_doubt(id, 0, 9).await.unwrap();
    assert_eq!(doubt, []);
    let missing = store.missing_import_items(id, 0, 9).await.unwrap();
    assert_eq!(missing.len(), 4);
    let old = missing[0].folder;
    assert!(missing.iter().all(|own| own.folder == old), "{missing:?}");
    let folders = store.import_folders(id).await.unwrap();
    let paths = folders.iter().map(|own| (own.folder, own.path.is_some()));
    assert_eq!(paths.collect::<Vec<_>>(), [(1, true), (old, false)]);
    store.close().await.unwrap();
}

/// Where folders are known by their names, the new one has the id of the one that is gone: what went into that one is not in this one. The
/// same for another folder of the file that went into the old one.
#[tokio::test]
async fn what_is_gone_with_its_folder_is_not_in_the_new_one() {
    for is_other in [false, true] {
        let (_root, store, account) = bench().await;
        let id = store.new_import(ImportKind::Mail, text("old.mbox"), NOW);
        let id = id.await.unwrap();
        let first = if is_other { 2 } else { 1 };
        let items = vec![item(first, 0), item(1, 1), item(1, 2)];
        assert!(store.add_import_items(id, items).await.unwrap());
        let folders = vec![self::folder(1, 2, true), self::folder(2, 1, true)];
        let plan = plan(account.id, folders);
        assert!(store.begin_import(id, plan).await.unwrap());
        for own in [1, 2] {
            let set = store.set_import_folder(id, own, None, there(true));
            set.await.unwrap();
        }
        assert!(set(&store, id, ImportState::Running).await);
        assert_eq!(ask(&store, id, 1, 1).await, AskedImport::Go);
        settle(&store, id, 1, ImportOutcome::There(Some("one".to_owned()))).await;
        store.renew_import_folder(id, 1).await.unwrap();
        let again = store.set_import_folder(id, 1, None, there(true));
        again.await.unwrap();
        assert_eq!(ask(&store, id, 2, 1).await, AskedImport::Go, "{is_other}");
        // In the new one, what is the same is.
        settle(&store, id, 2, ImportOutcome::There(Some("two".to_owned()))).await;
        assert_eq!(ask(&store, id, 3, 1).await, AskedImport::Already);
        store.close().await.unwrap();
    }
}

/// Two imports went into one folder, and a third one into another.
#[tokio::test]
async fn what_another_import_brought_is_known() {
    let (_root, store, account) = bench().await;
    let first = running(&store, account.id, 3).await;
    let second = running(&store, account.id, 3).await;
    all_there(&store, first, 2).await;
    ask(&store, second, 1, 1).await;
    let twins = async |id, item, number: u8| {
        let twins = store.import_twins(id, item, put(number).sha256).await;
        twins.unwrap()
    };
    // One that is sent, and one that is not yet.
    assert_eq!(twins(second, 1, 1).await, ["id1"]);
    assert_eq!(twins(second, 2, 2).await, ["id2"]);
    assert_eq!(twins(second, 2, 3).await, Vec::<String>::new());
    assert_eq!(twins(first, 1, 1).await, Vec::<String>::new());
    let names = store.import_namesakes(second, 1).await.unwrap();
    assert_eq!(names, ["id1"]);
    // One of the same that is there is not sent, when the server was asked.
    let own = ImportToAsk {
        item: 2,
        put: put(2),
        lost: Vec::new(),
        is_there: true,
    };
    let asked = store.ask_import_items(second, vec![own], NOW).await;
    assert_eq!(asked.unwrap(), [AskedImport::Already]);
    // In another folder it is another one.
    let elsewhere = FolderState::There {
        server_id: "elsewhere".to_owned(),
        server_path: None,
        is_ours: true,
        is_compared: true,
    };
    store
        .set_import_folder(second, 1, None, elsewhere)
        .await
        .unwrap();
    assert_eq!(twins(second, 1, 1).await, Vec::<String>::new());
    store.close().await.unwrap();
}

/// The same message is in a file twice, or in two of its folders that go into one, and the answer to the first never came. The other one
/// could be there twice, so it does not go out; it has the outcome of the first.
#[tokio::test]
async fn one_like_an_uncertain_one_is_not_sent() {
    for (folder, is_found) in [(1, false), (1, true), (2, false), (2, true)] {
        let (_root, store, account) = bench().await;
        let id = store.new_import(ImportKind::Mail, text("old.mbox"), NOW);
        let id = id.await.unwrap();
        let items = vec![item(1, 0), item(folder, 1), item(1, 2)];
        assert!(store.add_import_items(id, items).await.unwrap());
        let folders = vec![self::folder(1, 2, true), self::folder(2, 1, true)];
        let plan = plan(account.id, folders);
        assert!(store.begin_import(id, plan).await.unwrap());
        for own in [1, 2] {
            let set = store.set_import_folder(id, own, None, there(true));
            set.await.unwrap();
        }
        assert!(set(&store, id, ImportState::Running).await);
        assert_eq!(ask(&store, id, 1, 1).await, AskedImport::Go);
        assert_eq!(ask(&store, id, 2, 1).await, AskedImport::Later);
        let look = ImportOutcome::LookAt {
            at: NOW,
            was_looked_for: true,
        };
        settle(&store, id, 1, look).await;
        assert_eq!(ask(&store, id, 2, 1).await, AskedImport::Later);
        settle(&store, id, 1, ImportOutcome::Unsure("not_shown".to_owned())).await;
        assert_eq!(ask(&store, id, 2, 1).await, AskedImport::Unsure);
        assert_eq!(ask(&store, id, 2, 1).await, AskedImport::NotNow);
        // Another message is none of it.
        assert_eq!(ask(&store, id, 3, 2).await, AskedImport::Go);
        settle(&store, id, 3, ImportOutcome::There(None)).await;
        let words = async || {
            let losses = store.import_losses(id, 0, 9).await.unwrap();
            let words = losses.into_iter().map(|own| (own.loss.item, own.loss.what));
            words.collect::<Vec<_>>()
        };
        let both = [(Some(1), "not_shown".into()), (Some(2), "not_shown".into())];
        assert_eq!(words().await, both);
        let uncertain = sums(&store, id).await;
        assert_eq!((uncertain.unsure, uncertain.there), (2, 1));

        assert!(set(&store, id, ImportState::Checking).await);
        // Only what went out is looked for.
        let missing = store.missing_import_items(id, 0, 9).await.unwrap();
        assert_eq!(missing.iter().map(|own| own.id).collect::<Vec<_>>(), [1]);
        let look = if is_found {
            ImportLook::There(Some("id".to_owned()))
        } else {
            ImportLook::Unsure("unsure".to_owned())
        };
        let looked = store.looked_for_missing_import_items(id, vec![(1, look)], Vec::new());
        looked.await.unwrap();
        let known = sums(&store, id).await;
        if is_found {
            assert_eq!((known.there, known.already, known.unsure), (2, 1, 0));
            assert_eq!(words().await, []);
        } else {
            assert_eq!(known, uncertain);
            // Both for what is known now.
            let mut now = words().await;
            now.sort();
            assert_eq!(now, both.map(|(item, _)| (item, "unsure".to_owned())));
        }
        store.close().await.unwrap();
    }
}
