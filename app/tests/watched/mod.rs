//! Files that tell when somebody opens them, for the tests that prove that nobody does. How they tell is each system's own.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(unix)]
#[path = "unix.rs"]
mod here;
#[cfg(windows)]
#[path = "windows.rs"]
mod here;

/// The files, and who watches them.
pub(crate) struct Watch {
    paths: Vec<PathBuf>,
    opened: Arc<Mutex<Vec<PathBuf>>>,
    is_over: Arc<AtomicBool>,
    watchers: Vec<JoinHandle<()>>,
}

impl Watch {
    /// Makes the files anew, empty, and watches them. Whoever opens one can go on, and finds nothing in it.
    pub(crate) fn start(paths: Vec<PathBuf>) -> Self {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let is_over = Arc::new(AtomicBool::new(false));
        let watchers = paths
            .iter()
            .map(|path| {
                here::make(path);
                let (path, opened, is_over) =
                    (path.clone(), Arc::clone(&opened), Arc::clone(&is_over));
                thread::spawn(move || {
                    here::watch(
                        &path,
                        || opened.lock().unwrap().push(path.clone()),
                        &is_over,
                    );
                })
            })
            .collect();
        let watch = Self {
            paths,
            opened,
            is_over,
            watchers,
        };
        // A virus scanner or an index looks at a new file first; that is over when nobody came for a while.
        let is_quiet = (0..20).any(|_| {
            watch.taken();
            thread::sleep(Duration::from_millis(500));
            watch.opened.lock().unwrap().is_empty()
        });
        assert!(is_quiet, "somebody else keeps opening the files");
        watch
    }

    /// Ends it, and gives the files that were opened. Each is opened once more to see that this would have been told.
    pub(crate) fn finish(self) -> Vec<PathBuf> {
        let opened = self.taken();
        for path in &self.paths {
            assert_eq!(std::fs::read(path).unwrap(), b"");
        }
        let told = self.taken();
        self.is_over.store(true, Ordering::SeqCst);
        for watcher in self.watchers {
            watcher.join().expect("the watcher went on to the end");
        }
        for path in &self.paths {
            assert!(
                told.contains(path),
                "nobody noticed that {} was opened",
                path.display()
            );
        }
        opened
    }

    fn taken(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.opened.lock().unwrap())
    }
}

/// `path` as it stands in a URL after `file://`: with a slash before the drive on Windows.
pub(crate) fn in_url(path: &Path) -> String {
    url::Url::from_file_path(path).unwrap().path().to_owned()
}
