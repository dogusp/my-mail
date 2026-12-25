//! Keeps the index of the stored mail and of the events current: beside everything else, a piece at a time, whenever
//! something was written, and tidies it when nothing is.

use std::time::Duration;

use my_mail_store::{OpenedTexts, Store, StoreError};
use tokio::sync::watch;

/// How the indexer spends its time.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// The pause between two pieces of the work, in which the sync and the lists have the disk and the
    /// processor for themselves: the first indexing of a large mailbox takes minutes.
    pub(crate) between: Duration,
    /// How long nothing is written before the index is tidied.
    pub(crate) idle: Duration,
    /// The wait after a failure (a full disk).
    pub(crate) retry: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            between: Duration::from_millis(10),
            idle: Duration::from_secs(30),
            retry: Duration::from_secs(60),
        }
    }
}

/// Runs until the store is closed.
pub(crate) async fn run(store: Store, pace: Pace) {
    let mut written = store.written();
    // Only at the start: what falls out later was never in it.
    let mut look_for_missing = true;
    let mut tidy = true;
    loop {
        written.mark_unchanged();
        match catch_up(&store, pace, &mut look_for_missing).await {
            Ok(indexed) => tidy |= indexed,
            Err(StoreError::Closed) => return,
            Err(error) => {
                tracing::warn!(%error, "the search index is behind; it is tried again");
                tokio::time::sleep(pace.retry).await;
                continue;
            }
        }
        // Tidying writes too, and what it writes is not news.
        let changed = if tidy {
            match tokio::time::timeout(pace.idle, written.changed()).await {
                Ok(changed) => changed,
                Err(_) => match tidy_up(&store, pace, &mut written).await {
                    Ok(done) => {
                        tidy = !done;
                        Ok(())
                    }
                    Err(StoreError::Closed) => return,
                    Err(error) => {
                        tracing::warn!(%error, "the search index could not be tidied");
                        tidy = false;
                        Ok(())
                    }
                },
            }
        } else {
            let changed = written.changed().await;
            // Where words of encrypted mail are in the index, those of what was deleted leave its file too, whether anything is indexed
            // after it or not.
            tidy = keeps_words(&store).await;
            changed
        };
        if changed.is_err() {
            return;
        }
    }
}

async fn keeps_words(store: &Store) -> bool {
    match store.opened_texts().await {
        Ok(state) => state != OpenedTexts::NotKept,
        // It is no reason to do less.
        Err(_) => true,
    }
}

/// Indexes everything that waits; whether there was anything.
async fn catch_up(store: &Store, pace: Pace, missing: &mut bool) -> Result<bool, StoreError> {
    if *missing {
        let found = store.index_missing().await?;
        if found > 0 {
            tracing::info!(found, "messages that were not in the search index");
        }
        *missing = false;
    }
    let mut any = false;
    loop {
        // Events have a queue of their own, and what is left of calendars that went away has none.
        any |= store.waiting_to_be_indexed().await? > 0 || store.events_to_be_indexed().await? > 0;
        if !store.index_waiting().await? {
            return Ok(any);
        }
        any = true;
        tokio::time::sleep(pace.between).await;
    }
}

/// Tidies until there is nothing left to do, or something else is written; whether it is done. Where words of encrypted mail are in the index,
/// it is done only when those of what was deleted are out of the database's log too, which has the pages from before.
async fn tidy_up(
    store: &Store,
    pace: Pace,
    written: &mut watch::Receiver<u64>,
) -> Result<bool, StoreError> {
    loop {
        let more = store.tidy_index().await?;
        if !more {
            return if keeps_words(store).await {
                store.empty_log().await
            } else {
                Ok(true)
            };
        }
        written.mark_unchanged();
        tokio::time::sleep(pace.between).await;
        if written.has_changed().unwrap_or(true) {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::search::tests::{QUICK, add_account, add_folder, mail, write};

    async fn is_indexed(store: &Store) {
        let mut waited = 0;
        while store.waiting_to_be_indexed().await.unwrap() > 0 {
            waited += 1;
            assert!(waited < 2_000, "the index stays behind");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn documents(directory: &Path) -> i64 {
        rusqlite::Connection::open(directory.join("mail.db"))
            .unwrap()
            .query_row("SELECT count(*) FROM search_documents", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[tokio::test]
    async fn it_follows_what_is_written_and_ends_with_the_store() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "Inbox").await;
        write(&store, inbox, vec![mail("a", 0, "Before it ran")]).await;
        let indexer = tokio::spawn(run(store.clone(), QUICK));
        is_indexed(&store).await;
        assert_eq!(documents(directory.path()), 1);
        write(&store, inbox, vec![mail("b", 1, "While it runs")]).await;
        is_indexed(&store).await;
        assert_eq!(documents(directory.path()), 2);
        // Long enough to be idle and tidy.
        tokio::time::sleep(QUICK.idle * 5).await;
        write(&store, inbox, vec![mail("c", 2, "After it was idle")]).await;
        is_indexed(&store).await;
        assert_eq!(documents(directory.path()), 3);
        store.close().await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), indexer)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn a_failure_is_tried_again() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "Inbox").await;
        write(&store, inbox, vec![mail("a", 0, "One")]).await;
        let other = rusqlite::Connection::open(directory.path().join("mail.db")).unwrap();
        other
            .execute_batch("ALTER TABLE search_prints RENAME TO away;")
            .unwrap();
        let indexer = tokio::spawn(run(store.clone(), QUICK));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!indexer.is_finished());
        other
            .execute_batch("ALTER TABLE away RENAME TO search_prints;")
            .unwrap();
        is_indexed(&store).await;
        indexer.abort();
    }

    /// Whether the end of the word stands in a page of the index.
    fn has_word(directory: &Path) -> bool {
        let database = rusqlite::Connection::open(directory.join("mail.db")).unwrap();
        database.busy_timeout(Duration::from_secs(10)).unwrap();
        database
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM search_index_data WHERE instr(block, CAST('ebrafinch' AS BLOB)) > 0)",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// Whether the end of the word stands anywhere in the database's file or its log.
    fn is_on_disk(directory: &Path) -> bool {
        ["mail.db", "mail.db-wal"].iter().any(|name| {
            let bytes = std::fs::read(directory.join(name)).unwrap_or_default();
            bytes.windows(9).any(|here| here == b"ebrafinch")
        })
    }

    /// FTS5 only marks what is deleted: where words of encrypted mail were, it is worked through although nothing is indexed after it. And the
    /// log has the pages from before until it is emptied.
    #[tokio::test]
    async fn the_words_of_an_account_that_left_leave_the_index() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        store.keep_opened_texts().await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "Inbox").await;
        let indexer = tokio::spawn(run(store.clone(), QUICK));
        write(&store, inbox, vec![mail("a", 0, "The zebrafinch")]).await;
        is_indexed(&store).await;
        // Long enough to be idle and tidy.
        tokio::time::sleep(QUICK.idle * 5).await;
        assert!(has_word(directory.path()));
        store.remove_account(account).await.unwrap();
        let mut waited = 0;
        while has_word(directory.path()) {
            waited += 1;
            assert!(waited < 2_000, "the word stays");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut waited = 0;
        while is_on_disk(directory.path()) {
            waited += 1;
            assert!(waited < 2_000, "the word stays in the log");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        indexer.abort();
    }

    /// Somebody else reads from the log just then: it is emptied when they are done, although nothing is written after that.
    #[tokio::test]
    async fn a_log_that_is_in_use_is_emptied_later() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        store.keep_opened_texts().await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "Inbox").await;
        write(&store, inbox, vec![mail("a", 0, "The zebrafinch")]).await;
        while store.index_waiting().await.unwrap() {}
        let other = rusqlite::Connection::open(directory.path().join("mail.db")).unwrap();
        let reads = "BEGIN; SELECT count(*) FROM messages;";
        other.execute_batch(reads).unwrap();
        store.remove_account(account).await.unwrap();
        let indexer = tokio::spawn(run(store.clone(), QUICK));
        let mut waited = 0;
        while store.tidy_index().await.unwrap() || store.waiting_to_be_indexed().await.unwrap() > 0
        {
            waited += 1;
            assert!(waited < 2_000, "it is never tidy");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!store.empty_log().await.unwrap(), "it is in use");
        assert!(is_on_disk(directory.path()));
        other.execute_batch("COMMIT").unwrap();
        let mut waited = 0;
        while is_on_disk(directory.path()) {
            waited += 1;
            assert!(waited < 2_000, "the word stays in the log");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        indexer.abort();
    }
}
