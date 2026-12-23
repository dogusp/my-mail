//! What the tests share.
#![allow(dead_code, unreachable_pub)]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs::File;
use std::future::Future;
use std::io::Write;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use my_mail_pst_helper::{Options, PstFile};

pub const READER: &str = env!("CARGO_BIN_EXE_my-mail-pst");
pub const LIAR: &str = env!("CARGO_BIN_EXE_pst-test-liar");

/// Runs a test on a thread of its own and gives up after so many seconds.
pub fn within<F: Future<Output = ()>>(seconds: u64, test: impl FnOnce() -> F + Send + 'static) {
    let (done, waiting) = channel();
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(test());
        let _ = done.send(());
    });
    let result = waiting.recv_timeout(Duration::from_secs(seconds));
    assert_ne!(result, Err(RecvTimeoutError::Timeout), "it took too long");
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

/// A file with this in it, open for reading only.
pub fn file(bytes: &[u8]) -> File {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    File::open(file.path()).unwrap()
}

pub fn options(program: &str) -> Options {
    Options {
        program: Some(program.into()),
        ..Options::default()
    }
}

/// The file that says how the liar begins.
pub async fn liar(script: &str) -> Result<PstFile, my_mail_pst_helper::Error> {
    let mut options = options(LIAR);
    options.memory = 256 * 1024 * 1024;
    options.question = Duration::from_millis(700);
    options.reading.limits.message = 1024 * 1024;
    PstFile::open(file(script.as_bytes()), options).await
}
