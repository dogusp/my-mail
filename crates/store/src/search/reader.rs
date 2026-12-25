//! A connection that only reads, on a thread of its own. The store has two: one for searching and one for the calendar's views.
//!
//! Most searches take a millisecond, but one for the first three letters of a common word, or for the
//! best matches, can take hundreds. On the store's own thread the lists and the sync would wait for
//! it; in WAL mode a connection that only reads runs beside them and sees the database as it was when
//! the search began. The thread starts with the first search. A view of the calendar would wait for the same things, and for a
//! page of a calendar that is being written or an account that is being removed.
//!
//! A search nobody waits for any more (something else was typed) is interrupted: whoever drops the
//! future of [`Reader::read`] ends it.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;

use rusqlite::{Connection, InterruptHandle};
use tokio::sync::oneshot;

use crate::files::DataDirectory;
use crate::{StoreError, database};

/// Work for the thread. It gets the connection, or why there is none.
type Job = Box<dyn FnOnce(Result<&mut Connection, StoreError>) + Send>;

/// A job on its way, and whether somebody still waits for it.
struct Ordered {
    dropped: Arc<AtomicBool>,
    job: Job,
}

/// What the thread is doing now: whose job, and how to end it.
type Current = Arc<Mutex<Option<(Arc<AtomicBool>, InterruptHandle)>>>;

/// Where the thread is.
enum Desk {
    /// Not started yet.
    Waiting,
    Open {
        orders: mpsc::Sender<Ordered>,
        /// Answered when the thread has closed its connection.
        ended: oneshot::Receiver<()>,
    },
    Closed,
}

/// A connection for reading.
pub(crate) struct Reader {
    /// Its thread's name, as debuggers and `top -H` show it.
    name: &'static str,
    data: DataDirectory,
    path: Arc<Path>,
    desk: Mutex<Desk>,
    current: Current,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader").finish_non_exhaustive()
    }
}

/// Ends a job when it is dropped before the answer came.
struct Asked {
    dropped: Arc<AtomicBool>,
    current: Current,
    answered: bool,
}

impl Drop for Asked {
    fn drop(&mut self) {
        if self.answered {
            return;
        }
        self.dropped.store(true, Ordering::SeqCst);
        // Under the lock, so that it can only be this job that is interrupted, not the next one.
        if let Some((running, handle)) = &*lock(&self.current)
            && Arc::ptr_eq(running, &self.dropped)
        {
            handle.interrupt();
        }
    }
}

/// Nothing panics while one of these is held, and what is in them is whole either way.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reader {
    /// For the database in `data`, which is open.
    pub(crate) fn new(data: DataDirectory, name: &'static str) -> Self {
        Self {
            name,
            path: Arc::from(data.given_database()),
            data,
            desk: Mutex::new(Desk::Waiting),
            current: Current::default(),
        }
    }

    /// Runs `work` on the connection. Dropping the future ends it.
    pub(crate) async fn read<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection, &Path) -> Result<T, StoreError> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        let path = Arc::clone(&self.path);
        let job: Job = Box::new(move |connection| {
            let result = connection.and_then(|connection| {
                // One transaction, so that everything it reads is of the same moment.
                let snapshot = connection
                    .transaction()
                    .map_err(|error| StoreError::from_sqlite(&path, error))?;
                work(&snapshot, &path)
            });
            // Nobody may be waiting any more.
            let _ = reply.send(result);
        });
        let mut asked = Asked {
            dropped: Arc::default(),
            current: Arc::clone(&self.current),
            answered: false,
        };
        self.order(Ordered {
            dropped: Arc::clone(&asked.dropped),
            job,
        })?;
        let result = answer.await;
        asked.answered = true;
        result.map_err(|_| StoreError::Interrupted)?
    }

    fn order(&self, order: Ordered) -> Result<(), StoreError> {
        let mut desk = lock(&self.desk);
        if matches!(*desk, Desk::Waiting) {
            let (orders, received) = mpsc::channel();
            let (end, ended) = oneshot::channel();
            let (data, current) = (self.data.clone(), Arc::clone(&self.current));
            thread::Builder::new()
                .name(self.name.to_owned())
                .spawn(move || {
                    serve(&data, &current, &received);
                    let _ = end.send(());
                })
                .map_err(StoreError::Thread)?;
            *desk = Desk::Open { orders, ended };
        }
        match &*desk {
            Desk::Open { orders, .. } => orders.send(order).map_err(|_| StoreError::Closed),
            Desk::Waiting | Desk::Closed => Err(StoreError::Closed),
        }
    }

    /// Ends what is running and closes the connection.
    pub(crate) async fn close(&self) {
        let before = std::mem::replace(&mut *lock(&self.desk), Desk::Closed);
        if let Desk::Open { orders, ended } = before {
            drop(orders);
            if let Some((dropped, handle)) = &*lock(&self.current) {
                dropped.store(true, Ordering::SeqCst);
                handle.interrupt();
            }
            // An error means the thread is gone, and its connection with it.
            let _ = ended.await;
        }
    }
}

/// The thread: one job after the other, until nobody can send any more.
fn serve(data: &DataDirectory, current: &Current, orders: &mpsc::Receiver<Ordered>) {
    let mut open: Option<Connection> = None;
    while let Ok(Ordered { dropped, job }) = orders.recv() {
        let connection = match &mut open {
            Some(connection) => connection,
            None => match database::open_to_read(data) {
                Ok(connection) => open.insert(connection),
                Err(error) => {
                    // The next search tries again.
                    job(Err(error));
                    continue;
                }
            },
        };
        {
            let mut current = lock(current);
            if dropped.load(Ordering::SeqCst) {
                continue;
            }
            *current = Some((dropped, connection.get_interrupt_handle()));
        }
        let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job(Ok(connection));
        }));
        *lock(current) = None;
        if worked.is_err() {
            tracing::error!("reading panicked");
            // Whatever state it left is gone with the connection.
            open = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::Store;

    use super::*;

    async fn opened() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        (directory, store)
    }

    /// A statement that takes minutes unless it is interrupted.
    fn endless(connection: &Connection, path: &Path) -> Result<i64, StoreError> {
        connection
            .query_row(
                "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n \
                 WHERE i < 20000000000) SELECT count(*) FROM n",
                [],
                |row| row.get(0),
            )
            .map_err(|error| StoreError::from_sqlite(path, error))
    }

    fn one(connection: &Connection, path: &Path) -> Result<i64, StoreError> {
        connection
            .query_row("SELECT 1", [], |row| row.get(0))
            .map_err(|error| StoreError::from_sqlite(path, error))
    }

    #[tokio::test]
    async fn it_reads_and_never_writes() {
        let (_directory, store) = opened().await;
        assert_eq!(store.reader().read(one).await.unwrap(), 1);
        let error = store
            .reader()
            .read(|connection, path| {
                connection
                    .execute("DELETE FROM accounts", [])
                    .map_err(|error| StoreError::from_sqlite(path, error))
            })
            .await
            .unwrap_err();
        assert!(matches!(error, StoreError::ReadOnly { .. }), "{error:?}");
        store.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_nobody_waits_for_ends_and_the_next_is_answered() {
        let (_directory, store) = opened().await;
        let started = Instant::now();
        let slow = tokio::time::timeout(Duration::from_millis(100), store.reader().read(endless));
        // This one is dropped before its turn.
        let waiting = tokio::time::timeout(Duration::from_millis(50), store.reader().read(endless));
        let (slow, waiting) = tokio::join!(slow, waiting);
        assert!(slow.is_err() && waiting.is_err());
        assert_eq!(store.reader().read(one).await.unwrap(), 1);
        assert!(started.elapsed() < Duration::from_secs(30));
        store.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_ends_a_search_and_refuses_the_next() {
        let (directory, store) = opened().await;
        let other = store.clone();
        let slow = tokio::spawn(async move { other.reader().read(endless).await });
        // Until it runs.
        while lock(&store.reader().current).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let other = store.clone();
        store.close().await.unwrap();
        assert!(slow.await.unwrap().is_err());
        assert!(matches!(
            other.reader().read(one).await,
            Err(StoreError::Closed)
        ));
        // It was the last one to go: SQLite cleaned up behind it.
        assert!(!directory.path().join("mail.db-wal").exists());
    }

    #[tokio::test]
    async fn a_panic_ends_one_search_only() {
        let (_directory, store) = opened().await;
        let error = store
            .reader()
            .read::<(), _>(|_, _| panic!("a bug in a search"))
            .await
            .unwrap_err();
        assert!(matches!(error, StoreError::Interrupted), "{error:?}");
        assert_eq!(store.reader().read(one).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_database_that_cannot_be_opened_is_an_error_of_the_search() {
        let directory = tempfile::tempdir().unwrap();
        let reader = Reader::new(DataDirectory::resolve(directory.path()).unwrap(), "reader");
        assert!(reader.read(one).await.is_err());
        assert!(reader.read(one).await.is_err());
        reader.close().await;
        assert!(!directory.path().join("mail.db").exists());
    }
}
