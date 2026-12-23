//! What the tests share.
#![allow(dead_code, unreachable_pub)]
// Not every test file uses everything.
// Clippy knows tests by their attribute, not what they call.
#![allow(clippy::unwrap_used, clippy::panic)]

pub mod words;

use std::fs::File;
use std::future::Future;
use std::io::Write;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use my_mail_confine::{Error, Event, Helper, Limits, Program, Source};
use tokio::io::AsyncRead;

pub use words::{Do, Say};

pub const PRISONER: &str = env!("CARGO_BIN_EXE_confine-test-prisoner");
pub const LIAR: &str = env!("CARGO_BIN_EXE_confine-test-liar");
pub const APP: &str = env!("CARGO_BIN_EXE_confine-test-app");
pub const OLD_KERNEL: &str = env!("CARGO_BIN_EXE_confine-test-old-kernel");

/// Where the prisoner may panic.
pub const PRISONERS_SOURCES: &[Source] = &[Source::new(
    PRISONERS_SOURCE,
    include_str!("../helpers/linux/prisoner.rs"),
)];
pub const PRISONERS_SOURCE: &str = "crates/confine/tests/helpers/linux/prisoner.rs";

/// Runs a test on a thread of its own and gives up after so many seconds, even if that thread is blocked.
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
    assert_ne!(
        result,
        Err(RecvTimeoutError::Timeout),
        "the test took longer than {seconds} s"
    );
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Small limits, so that what goes wrong goes wrong soon.
pub fn limits() -> Limits {
    Limits {
        memory: 256 * 1024 * 1024,
        job: Duration::from_secs(10),
        ..Limits::default()
    }
}

pub async fn prisoner() -> Helper {
    prisoner_with(limits()).await
}

pub async fn prisoner_with(limits: Limits) -> Helper {
    let program = Program::at(PRISONER).with_sources(PRISONERS_SOURCES);
    Helper::start(program, limits).await.unwrap()
}

/// Everything one job gave: its answers, its content, and how it ended.
#[derive(Debug)]
pub struct All {
    pub answers: Vec<Say>,
    pub content: Vec<u8>,
    pub end: Result<(), Error>,
}

pub async fn all(helper: &mut Helper, what: &Do, content: impl AsyncRead + Unpin) -> All {
    let mut got = All {
        answers: Vec::new(),
        content: Vec::new(),
        end: Ok(()),
    };
    let mut job = helper.job::<Say, _, _>(what, content).unwrap();
    loop {
        match job.next().await {
            Ok(Some(Event::Answer(answer))) => got.answers.push(answer),
            Ok(Some(Event::Content(piece))) => {
                assert_ne!(piece, b"");
                got.content.extend(piece);
            }
            Ok(None) => return got,
            Err(error) => {
                got.end = Err(error);
                return got;
            }
        }
    }
}

/// The one answer to a question without content.
pub async fn ask(helper: &mut Helper, what: &Do) -> Result<Say, Error> {
    let mut got = all(helper, what, tokio::io::empty()).await;
    got.end?;
    assert_eq!(got.answers.len(), 1, "{:?}", got.answers);
    Ok(got.answers.remove(0))
}

/// A file with this in it, open for reading only.
pub fn file(bytes: &[u8]) -> File {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    File::open(file.path()).unwrap()
}

/// The state of a process as the kernel names it (`R`, `S`, `Z`…), or `None` if there is none.
pub fn state(process: u64) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.chars().next()
}

/// Waits until a process is gone altogether, not even waiting to be collected.
pub async fn gone(process: u64) {
    let since = Instant::now();
    while let Some(state) = state(process) {
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "process {process} is still there, state {state}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub async fn number(helper: &mut Helper) -> u64 {
    match ask(helper, &Do::Number).await.unwrap() {
        Say::Number(number) => number,
        other => panic!("{other:?}"),
    }
}
