//! Pictures for the message view, which asks from Qt's thread and must never wait.

use std::sync::OnceLock;
use std::thread;

use tokio::runtime::{Builder, Handle};
use tokio::sync::oneshot;
use tokio::task::AbortHandle;

use crate::fetch::{FetchError, Fetcher};
use my_mail_sanitize::Picture;

/// The loader's thread could not be started.
#[derive(Debug, thiserror::Error)]
#[error("the picture thread could not be started")]
pub struct LoaderError(#[from] std::io::Error);

/// Fetches pictures on a thread of its own, which starts with the first one and ends with the
/// loader.
#[derive(Debug)]
pub struct PictureLoader {
    fetcher: Fetcher,
    worker: OnceLock<Worker>,
}

#[derive(Debug)]
struct Worker {
    runtime: Handle,
    /// Dropped, it ends the thread and every fetch on it.
    _alive: oneshot::Sender<()>,
}

/// A picture on its way. Dropped, it is no longer fetched and nothing is reported.
#[derive(Debug)]
#[must_use = "dropping it cancels the fetch"]
pub struct Pending(AbortHandle);

impl Drop for Pending {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl PictureLoader {
    /// A loader that uses `fetcher`. No thread is started yet.
    #[must_use]
    pub const fn new(fetcher: Fetcher) -> Self {
        Self {
            fetcher,
            worker: OnceLock::new(),
        }
    }

    /// Fetches the picture at `url` and calls `done` with it on the loader's thread, unless the
    /// returned handle is dropped first.
    ///
    /// # Errors
    ///
    /// [`LoaderError`] when the thread cannot be started.
    pub fn load(
        &self,
        url: String,
        done: impl FnOnce(Result<Picture, FetchError>) + Send + 'static,
    ) -> Result<Pending, LoaderError> {
        let worker = if let Some(worker) = self.worker.get() {
            worker
        } else {
            // Two callers at once may both start one: the loser's ends as it is dropped.
            let started = start()?;
            self.worker.get_or_init(|| started)
        };
        let fetcher = self.fetcher.clone();
        let task = worker.runtime.spawn(async move {
            let result = fetcher.fetch(&url).await;
            if let Err(error) = &result {
                tracing::debug!(%error, "a remote picture was not loaded");
            }
            done(result);
        });
        Ok(Pending(task.abort_handle()))
    }
}

fn start() -> Result<Worker, LoaderError> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let handle = runtime.handle().clone();
    let (alive, ended) = oneshot::channel::<()>();
    thread::Builder::new()
        .name("my-mail-pictures".to_owned())
        .spawn(move || {
            // It ends when the loader is dropped; either result says so.
            let _ = runtime.block_on(ended);
            // A name being looked up cannot be cancelled: do not wait for it.
            runtime.shutdown_background();
        })?;
    Ok(Worker {
        runtime: handle,
        _alive: alive,
    })
}
