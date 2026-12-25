//! A connection that only reads, on a thread of its own. The store has two: one for searching and one for the calendar's views.
//!
//! Most searches take a millisecond, but one for the first three letters of a common word, or for the
//! best matches, can take hundreds. On the store's own thread the lists and the sync would wait for
//! it; in WAL mode a connection that only reads runs beside them and sees the database as it was when
//! the search began. The thread starts with the first search. A view of the calendar would wait for the same things, and for a
//! page of a calendar that is being written or an account that is being removed.
//! Work that can be divided, the weighing of a great many matches, gets more connections and threads for as long as it takes
//! ([`Beside`]).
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
type Job = Box<dyn FnOnce(Result<&mut Connection, StoreError>, &Beside<'_>) + Send>;

/// A job on its way, and whether somebody still waits for it.
struct Ordered {
    dropped: Arc<AtomicBool>,
    job: Job,
}

/// What is being done now: whose job, and how to end it, with a handle for every connection that works on it.
type Current = Arc<Mutex<Option<(Arc<AtomicBool>, Vec<InterruptHandle>)>>>;

/// How often connections are asked to see the same state of the database before it is left: only a change in the moment they begin keeps them from it.
const TRIES: usize = 5;

/// Whether one connection may work beside others.
type Seen<T> = Result<Option<T>, StoreError>;

/// More connections for a job that can be divided. They read what was written when they began, all of them the same.
pub(crate) struct Beside<'a> {
    data: &'a DataDirectory,
    path: &'a Path,
    current: &'a Current,
    dropped: &'a Arc<AtomicBool>,
}

impl Beside<'_> {
    /// Runs `work` for every one of `parts` at the same time, each on a thread and a connection of its own, and answers in their order. `None` when
    /// they could not be made to see the same state: whoever asks does it alone then.
    pub(crate) fn each<P, T, F>(&self, parts: &[P], work: F) -> Seen<Vec<T>>
    where
        P: Sync,
        T: Send,
        F: Fn(&Connection, &P) -> Result<T, StoreError> + Sync,
    {
        let Some(connections) = self.alike(parts.len())? else {
            return Ok(None);
        };
        {
            let mut current = lock(self.current);
            if self.dropped.load(Ordering::SeqCst) {
                return Err(StoreError::Interrupted);
            }
            if let Some((_, handles)) = &mut *current {
                handles.extend(connections.iter().map(Connection::get_interrupt_handle));
            }
        }
        let work = &work;
        // They show the name of the thread they help.
        let helped = thread::current();
        let name = helped.name().unwrap_or("my-mail-reading");
        thread::scope(|scope| {
            let mut running = Vec::with_capacity(parts.len());
            for (part, connection) in parts.iter().zip(connections) {
                let thread = thread::Builder::new()
                    .name(name.to_owned())
                    .spawn_scoped(scope, move || work(&connection, part))
                    .map_err(StoreError::Thread)?;
                running.push(thread);
            }
            let done = running.into_iter().map(|thread| {
                // A panic there ends this search as one here does.
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            });
            done.collect::<Result<Vec<T>, StoreError>>().map(Some)
        })
    }

    /// So many connections that read the same state of the database.
    fn alike(&self, many: usize) -> Seen<Vec<Connection>> {
        let sqlite = |error| StoreError::from_sqlite(self.path, error);
        // It begins no transaction, so it sees whether anybody wrote.
        let watch = database::open_to_read(self.data)?;
        let written = || {
            watch
                .pragma_query_value(None, "data_version", |row| row.get::<_, i64>(0))
                .map_err(sqlite)
        };
        let mut connections = Vec::with_capacity(many);
        for _ in 0..many {
            connections.push(database::open_to_read(self.data)?);
        }
        for _ in 0..TRIES {
            let before = written()?;
            for connection in &connections {
                // The state is that of the first thing it reads.
                connection
                    .execute_batch("BEGIN; SELECT 1 FROM sqlite_schema LIMIT 1;")
                    .map_err(sqlite)?;
            }
            if written()? == before {
                return Ok(Some(connections));
            }
            for connection in &connections {
                connection.execute_batch("COMMIT").map_err(sqlite)?;
            }
        }
        Ok(None)
    }
}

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
        if let Some((running, handles)) = &*lock(&self.current)
            && Arc::ptr_eq(running, &self.dropped)
        {
            handles.iter().for_each(InterruptHandle::interrupt);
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
        self.read_beside(move |connection, path, _| work(connection, path))
            .await
    }

    /// As [`Self::read`], for work that can be divided among more connections.
    pub(crate) async fn read_beside<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection, &Path, &Beside<'_>) -> Result<T, StoreError> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        let path = Arc::clone(&self.path);
        let job: Job = Box::new(move |connection, beside| {
            let result = connection.and_then(|connection| {
                // One transaction, so that everything it reads is of the same moment.
                let snapshot = connection
                    .transaction()
                    .map_err(|error| StoreError::from_sqlite(&path, error))?;
                work(&snapshot, &path, beside)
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
            if let Some((dropped, handles)) = &*lock(&self.current) {
                dropped.store(true, Ordering::SeqCst);
                handles.iter().for_each(InterruptHandle::interrupt);
            }
            // An error means the thread is gone, and its connection with it.
            let _ = ended.await;
        }
    }
}

/// The thread: one job after the other, until nobody can send any more.
fn serve(data: &DataDirectory, current: &Current, orders: &mpsc::Receiver<Ordered>) {
    let mut open: Option<Connection> = None;
    let path = data.given_database();
    while let Ok(Ordered { dropped, job }) = orders.recv() {
        let beside = Beside {
            data,
            path: &path,
            current,
            dropped: &dropped,
        };
        let connection = match &mut open {
            Some(connection) => connection,
            None => match database::open_to_read(data) {
                Ok(connection) => open.insert(connection),
                Err(error) => {
                    // The next search tries again.
                    job(Err(error), &beside);
                    continue;
                }
            },
        };
        {
            let mut current = lock(current);
            if dropped.load(Ordering::SeqCst) {
                continue;
            }
            *current = Some((
                Arc::clone(&dropped),
                vec![connection.get_interrupt_handle()],
            ));
        }
        let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job(Ok(connection), &beside);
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
    async fn parts_are_done_side_by_side_and_answered_in_their_order() {
        let (_directory, store) = opened().await;
        let ran = store.reader().read_beside(|_, path, beside| {
            beside.each(&[3_i64, 1, 2], |connection, part| {
                connection
                    .query_row("SELECT ? * 10", [part], |row| row.get::<_, i64>(0))
                    .map_err(|error| StoreError::from_sqlite(path, error))
            })
        });
        assert_eq!(ran.await.unwrap(), Some(vec![30, 10, 20]));
        let failed = store.reader().read_beside(|_, _, beside| {
            beside.each(&[1, 2], |_, part| match part {
                1 => Ok(()),
                _ => Err(StoreError::Closed),
            })
        });
        assert!(matches!(failed.await, Err(StoreError::Closed)));
        store.close().await.unwrap();
    }

    /// While somebody writes, no part sees more than another.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_part_sees_the_same_state() {
        let (_directory, store) = opened().await;
        let write = |store: Store| async move {
            store
                .call(|connection, path| {
                    connection
                        .execute(
                            "INSERT INTO recent_searches (text, used_at) \
                             SELECT 'a' || count(*), 0 FROM recent_searches",
                            [],
                        )
                        .map_err(|error| StoreError::from_sqlite(path, error))
                })
                .await
                .unwrap();
        };
        let writer = store.clone();
        let writing = tokio::spawn(async move {
            loop {
                write(writer.clone()).await;
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        let mut seen = 0;
        for _ in 0..60 {
            let counts = store.reader().read_beside(|_, path, beside| {
                beside.each(&[(); 4], |connection, ()| {
                    connection
                        .query_row("SELECT count(*) FROM recent_searches", [], |row| {
                            row.get::<_, i64>(0)
                        })
                        .map_err(|error| StoreError::from_sqlite(path, error))
                })
            });
            if let Some(counts) = counts.await.unwrap() {
                seen += 1;
                assert!(counts.iter().all(|count| *count == counts[0]), "{counts:?}");
            }
        }
        writing.abort();
        assert!(seen > 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn parts_nobody_waits_for_end() {
        let (_directory, store) = opened().await;
        let started = Instant::now();
        let slow = store.reader().read_beside(|_, path, beside| {
            beside.each(&[(); 3], |connection, ()| endless(connection, path))
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(300), slow)
                .await
                .is_err()
        );
        assert_eq!(store.reader().read(one).await.unwrap(), 1);
        assert!(started.elapsed() < Duration::from_secs(30));
        store.close().await.unwrap();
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
        let error = store
            .reader()
            .read_beside(|_, _, beside| {
                beside.each::<_, (), _>(&[1, 2], |_, _| panic!("a bug in a part"))
            })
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
