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
    include_str!("../helpers/shared/prisoner.rs"),
)];
pub const PRISONERS_SOURCE: &str = "crates/confine/tests/helpers/shared/prisoner.rs";

/// Runs a test on a thread of its own and gives up after so many seconds, even if that thread is blocked.
pub fn within<F: Future<Output = ()>>(seconds: u64, test: impl FnOnce() -> F + Send + 'static) {
    let (done, waiting) = channel();
    // Under the test's name, which a panic tells.
    let name = std::thread::current().name().unwrap_or("test").to_owned();
    let run = move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(test());
        let _ = done.send(());
    };
    let thread = std::thread::Builder::new().name(name).spawn(run).unwrap();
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

/// A file, open for reading only. It has its name as long as this lives: macOS opens a file anew only by its name.
pub struct Named {
    file: File,
    name: tempfile::TempPath,
}

impl Named {
    /// Puts something into it, which whoever has it open can read then.
    pub fn fill(&self, bytes: &[u8]) {
        let mut file = File::options().append(true).open(&self.name).unwrap();
        file.write_all(bytes).unwrap();
    }
}

impl std::ops::Deref for Named {
    type Target = File;
    fn deref(&self) -> &File {
        &self.file
    }
}

impl std::ops::DerefMut for Named {
    fn deref_mut(&mut self) -> &mut File {
        &mut self.file
    }
}

/// A file with this in it.
pub fn file(bytes: &[u8]) -> Named {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    let name = file.into_temp_path();
    Named {
        file: File::open(&name).unwrap(),
        name,
    }
}

/// The state of a process as the kernel names it (`R`, `S`, `Z`…), or `None` if there is none.
#[cfg(target_os = "linux")]
pub fn state(process: u64) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.chars().next()
}

/// `R` while there is a process, or `Z` when it has ended and is not collected.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn state(process: u64) -> Option<char> {
    let process = i32::try_from(process).unwrap();
    // SAFETY: a structure of numbers, for which zeros are as good as any.
    let mut about: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(size_of_val(&about)).unwrap();
    let place = (&raw mut about).cast();
    // SAFETY: a place of the size that is said.
    let written = unsafe { libc::proc_pidinfo(process, libc::PROC_PIDTBSDINFO, 0, place, size) };
    if written == size {
        return Some(if about.pbi_status == libc::SZOMB {
            'Z'
        } else {
            'R'
        });
    }
    // One that has ended tells nothing about itself, but still has its number.
    let process = rustix::process::Pid::from_raw(process).unwrap();
    rustix::process::test_kill_process(process)
        .is_ok()
        .then_some('Z')
}

/// A process by its number.
#[cfg(windows)]
#[allow(unsafe_code)]
fn process(number: u64, access: u32) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::FromRawHandle;
    let number = u32::try_from(number).unwrap();
    // SAFETY: takes three numbers.
    let handle = unsafe { windows_sys::Win32::System::Threading::OpenProcess(access, 0, number) };
    // SAFETY: made just now, for us alone.
    (!handle.is_null())
        .then(|| unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle) })
}

/// `R` while a process runs, or `None`. A number is not used again at once.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn state(number: u64) -> Option<char> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::{
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let process = process(number, access)?;
    // SAFETY: an open process, which is only looked at.
    let waited = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) };
    (waited != 0).then_some('R')
}

/// Ends a process from outside.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn kill(number: u64) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Threading::{PROCESS_TERMINATE, TerminateProcess};
    let process = process(number, PROCESS_TERMINATE).unwrap();
    // SAFETY: an open process that may be ended.
    assert_ne!(unsafe { TerminateProcess(process.as_raw_handle(), 9) }, 0);
}

#[cfg(unix)]
pub fn kill(number: u64) {
    send(number, rustix::process::Signal::KILL);
}

#[cfg(unix)]
pub fn send(process: u64, signal: rustix::process::Signal) {
    let process = rustix::process::Pid::from_raw(i32::try_from(process).unwrap()).unwrap();
    rustix::process::kill_process(process, signal).unwrap();
}

/// How a process ended that did this.
#[derive(Debug, Clone, Copy)]
pub enum End {
    Aborted,
    /// It read where nothing is.
    Crashed,
    /// [`kill`].
    Killed,
}

impl End {
    pub fn died(self) -> my_mail_confine::Died {
        #[cfg(unix)]
        return my_mail_confine::Died::Signal(match self {
            Self::Aborted => libc::SIGABRT,
            Self::Crashed => libc::SIGSEGV,
            Self::Killed => libc::SIGKILL,
        });
        // Windows' own names: STATUS_STACK_BUFFER_OVERRUN, which every quick end has, and STATUS_ACCESS_VIOLATION.
        #[cfg(windows)]
        return my_mail_confine::Died::Code(match self {
            Self::Aborted => 0xC000_0409_u32.cast_signed(),
            Self::Crashed => 0xC000_0005_u32.cast_signed(),
            Self::Killed => 9,
        });
    }
}

/// Waits until a process has ended, collected or not.
pub async fn over(process: u64) {
    let since = Instant::now();
    while state(process).is_some_and(|state| state != 'Z') {
        assert!(
            since.elapsed() < Duration::from_secs(30),
            "{process} goes on"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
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
