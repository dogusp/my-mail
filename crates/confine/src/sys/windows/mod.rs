//! Windows 10 (1809 and later) and 11: an `AppContainer` without capabilities, a second token without any rights, a job
//! object, and what a process can do without from its start. All of it is documented by Microsoft; Chromium locks
//! its renderers in by the same means, and this follows its order (`docs/design/sandbox.md` there).
//!
//! my-mail does it from outside, when it makes the process:
//!
//! 1. **The container** has no capability. So there is no network, not even to this computer, and nothing of the
//!    user's: what doesn't name the container keeps it out. What Windows gives to all containers is refused as well
//!    (a "less privileged" one), which leaves some of Windows' own files.
//! 2. **The token** of the process is allowed nothing at all ([`Rights::None`]). No program could start with it, so the first
//!    thread acts with a better one, inside the same container, until [`lock`] gives that up for good.
//! 3. **The job** has limits on memory and processor time and room for one process, and ends with my-mail: Windows ends what
//!    is in it when its last handle is closed, and only my-mail has one.
//! 4. No new executable memory, no calls into the part of the kernel that draws windows, no other process.
//!
//! Before a request is read the helper asks Windows whether all of that is so, and tries what must fail.
//!
//! # What Windows does not promise, unlike Linux
//!
//! - **Threads.** Nothing limits their number. Those of a helper that was taken over have its limits of memory and time
//!   together, and no more rights than it.
//! - **No short list of calls into the kernel.** All that don't draw are left, and each may have a fault. A forbidden one
//!   fails; it doesn't end the helper, so [`Error::BrokeRules`](crate::Error::BrokeRules) is never said here.
//! - **Processor time** counts only the program's own, not what Windows computes for it. my-mail counts both, once a
//!   second ([`watch`]), as long as it runs; after that there is no helper.
//! - **A look into it.** Other programs of the same user can read its memory, as they can my-mail's.
//! - **Reports of crashes.** Windows is told to write none about helpers, by their name and for this user, and to leave the
//!   heap out of any it writes all the same. What remains: if that name can't be entered, a report can hold the stacks and
//!   the processor's state, and with them whatever lay there: parts of a key or a passphrase, or of a message. And an administrator can have Windows keep the
//!   memory of every program that crashes (`LocalDumps`), which asks for neither.
//! - **Drives without permissions** (FAT, exFAT, as on most memory sticks). The token has nothing to be checked against there.
//!   Whether the container still keeps a helper from them was not tried, so it is not promised.
//! - **While it starts**, before it has read a word from anybody, it could read what Windows gives to every container of
//!   this kind.

mod raw;

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::os::windows::io::{AsHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::task::JoinHandle;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BAD_EXE_FORMAT, ERROR_DIRECTORY, ERROR_DYNAMIC_CODE_BLOCKED,
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_PATH_NOT_FOUND, GENERIC_ALL, GENERIC_WRITE,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_WRITE_DATA};

use super::{Ended, Files, Handles, NotStarted, Started};
use crate::wire::Hello;
use crate::{Died, Refusal, Step};
use raw::{Container, Job, Rights, Running, With, Without};

/// The size of a page on every processor my-mail runs on.
const PAGE: usize = 4096;
/// What the channel holds in each direction, as pipes do on Linux.
const PIPE: u32 = 64 * 1024;
/// How often my-mail looks at a helper's processor time.
const LOOK: Duration = Duration::from_secs(1);
/// How often it looks whether one has ended, once it waits for that.
const WAIT: Duration = Duration::from_millis(2);
/// Everything but reading and asking: a file handed over may not have any of it. (Writing, adding, changing its attributes,
/// deleting it, changing who may do what.)
const MORE_THAN_READING: u32 =
    GENERIC_ALL | GENERIC_WRITE | FILE_WRITE_DATA | 0x0004 | 0x0010 | 0x0100 | 0x000D_0000;

/// The name of the container. There is one for all helpers: without capabilities and with a token that is allowed nothing,
/// they can't reach each other either.
const CONTAINER: &str = "my-mail.helper";
const ABOUT: &str = "my-mail: reads encrypted mail and Outlook's files";

/// What a process does without from its start: the bits of `PROCESS_CREATION_MITIGATION_POLICY`.
mod without {
    /// A damaged heap ends the program.
    pub(super) const DAMAGED_HEAP: u64 = 1 << 12;
    /// Everything lies at a place nobody knows beforehand.
    pub(super) const KNOWN_PLACES: u64 = 1 << 16 | 1 << 20;
    /// Using a handle that is none ends the program.
    pub(super) const WRONG_HANDLES: u64 = 1 << 24;
    /// The part of the kernel that draws windows.
    pub(super) const WINDOWS: u64 = 1 << 28;
    /// Code that other programs put into every process with windows.
    pub(super) const EXTENSIONS: u64 = 1 << 32;
    /// New executable memory.
    pub(super) const NEW_CODE: u64 = 1 << 36;
    /// Fonts that are not installed.
    pub(super) const FONTS: u64 = 1 << 48;
    /// Libraries from another computer or from places everybody can write to; those of Windows are taken first.
    pub(super) const FOREIGN_LIBRARIES: u64 = 1 << 52 | 1 << 56 | 1 << 60;

    pub(super) const ALL: u64 = DAMAGED_HEAP
        | KNOWN_PLACES
        | WRONG_HANDLES
        | WINDOWS
        | EXTENSIONS
        | NEW_CODE
        | FONTS
        | FOREIGN_LIBRARIES;
}

fn at(step: Step) -> impl Fn(io::Error) -> Refusal {
    move |error| Refusal {
        step,
        code: error.raw_os_error().unwrap_or(0),
    }
}

/// Fails if something is not so.
fn sure(step: Step, is_so: bool) -> Result<(), Refusal> {
    if is_so {
        Ok(())
    } else {
        Err(Refusal { step, code: 0 })
    }
}

#[allow(clippy::unnecessary_wraps)] // Another system does refuse.
pub(crate) fn ready() -> Result<(), Refusal> {
    Ok(())
}

/// Windows' own folder. It is also the one folder a helper runs in, as it always exists.
fn folder() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from)
}

pub(crate) fn fits(file: &File) -> io::Result<bool> {
    let access = raw::access_of(file)?;
    let reads_only = access & FILE_READ_DATA != 0 && access & MORE_THAN_READING == 0;
    // Pipes and devices can't be asked whether they are files, so that comes last.
    Ok(reads_only && raw::is_on_a_disk(file) && file.metadata()?.is_file())
}

pub(crate) fn reopen(file: &File) -> io::Result<File> {
    // Through the handle and not by a name: the file may have another one by now.
    raw::open_again(file)
}

pub(crate) use raw::{keep, let_go};

pub(crate) fn page() -> usize {
    PAGE
}

/// The way to a helper.
pub(crate) type ToHelper = NamedPipeServer;
/// The way from a helper.
pub(crate) type FromHelper = NamedPipeServer;

/// Which way a pipe goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    To,
    From,
}

/// A pipe: my-mail's end, which does not block, and the helper's, which does.
fn pipe(way: Way) -> io::Result<(NamedPipeServer, File)> {
    // Windows has pipes that don't block only with a name, and a name is seen by everybody. This one can't be known
    // beforehand, and there is room for one at the other end: whoever takes it leaves none for us, and nothing starts.
    let part = || RandomState::new().hash_one(std::process::id());
    let name = format!(r"\\.\pipe\my-mail-{:016x}{:016x}", part(), part());
    let ours = ServerOptions::new()
        .first_pipe_instance(true)
        .max_instances(1)
        .reject_remote_clients(true)
        .access_inbound(way == Way::From)
        .access_outbound(way == Way::To)
        .in_buffer_size(PIPE)
        .out_buffer_size(PIPE)
        .create(&name)?;
    let theirs = File::options()
        .read(way == Way::To)
        .write(way == Way::From)
        .open(&name)?;
    Ok((ours, theirs))
}

/// What a helper is locked in with. The tests leave parts of it out, to see which one is in the way when nothing starts.
#[derive(Debug, Clone, Copy)]
struct Plan {
    rights: Rights,
    is_strict: bool,
    mitigations: u64,
}

const FULL: Plan = Plan {
    rights: Rights::None,
    is_strict: true,
    mitigations: without::ALL,
};

/// The container and the token to start with, made once.
struct Ground {
    container: Container,
    start: Option<OwnedHandle>,
}

static GROUND: Mutex<Option<Ground>> = Mutex::new(None);

/// A process whose rights are taken away. Dropped, it is ended.
pub(crate) struct Child {
    process: Running,
    /// my-mail's only lasting handle to it.
    job: Arc<Job>,
    seconds: u32,
    /// Whether my-mail ended it for its processor time.
    is_used_up: Arc<AtomicBool>,
    watch: JoinHandle<()>,
}

pub(crate) fn start(
    program: &Path,
    file: Option<File>,
    hello: &Hello,
) -> Result<Started, NotStarted> {
    start_by(FULL, program, file, hello)
}

fn start_by(
    plan: Plan,
    program: &Path,
    file: Option<File>,
    hello: &Hello,
) -> Result<Started, NotStarted> {
    if !program.metadata()?.is_file() {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
    }
    if let Err(error) = raw::no_reports_about(program) {
        // It is locked in all the same, and its heap stays out of a report (`begin`).
        tracing::warn!(%error, "Windows may write a report if a helper crashes");
    }
    let access = at(Step::Access);
    let mut ground = GROUND.lock().unwrap_or_else(PoisonError::into_inner);
    let ground = if let Some(ground) = &mut *ground {
        ground
    } else {
        ground.insert(Ground {
            container: Container::of(CONTAINER, ABOUT).map_err(&access)?,
            start: None,
        })
    };

    // The smallest there is, and none of the user's: his name stands in most others. Windows' libraries look for the
    // first; the second is asked for when a container is made, and rewritten.
    let windows = folder();
    let nowhere = OsString::from(windows.join("Temp"));
    let environment: [(&str, &OsStr); 2] = [
        ("LOCALAPPDATA", &nowhere),
        ("SystemRoot", windows.as_os_str()),
    ];
    let common = With {
        token: &raw::token(Rights::ToStart).map_err(&access)?,
        container: &ground.container,
        job: &Job::new(hello.memory, hello.processor).map_err(at(Step::Limits))?,
        handles: None,
        mitigations: plan.mitigations,
        is_strict: plan.is_strict,
        environment: &environment,
    };

    if ground.start.is_none() {
        // Only a process that was made in the container has a token for it. This one never runs.
        let made = raw::make(program, &common).map_err(not_made)?;
        ground.start = Some(made.token_to_act_with().map_err(&access)?);
    }
    let (Some(better), token) = (&ground.start, raw::token(plan.rights).map_err(&access)?) else {
        return Err(access(io::ErrorKind::NotFound.into()).into());
    };

    let (input, theirs_in) = pipe(Way::To)?;
    let (output, theirs_out) = pipe(Way::From)?;
    let file = match file {
        Some(file) => file,
        None => File::open("NUL")?,
    };
    let job = Job::new(hello.memory, hello.processor).map_err(at(Step::Limits))?;
    let with = With {
        token: &token,
        job: &job,
        handles: Some([&theirs_in, &theirs_out, &file]),
        ..common
    };
    let made = raw::make(program, &with).map_err(not_made)?;
    if plan.rights == Rights::None {
        made.act_with(better).map_err(&access)?;
    }
    let process = made.go().map_err(NotStarted::Io)?;

    let (job, is_used_up) = (Arc::new(job), Arc::new(AtomicBool::new(false)));
    let watch = watch(
        Arc::downgrade(&job),
        Arc::clone(&is_used_up),
        hello.processor,
    );
    Ok(Started {
        child: Child {
            process,
            job,
            seconds: hello.processor,
            is_used_up,
            watch: tokio::spawn(watch),
        },
        input,
        output,
    })
}

/// Whether the program is at fault that there is no process, or the way it is locked in.
fn not_made(error: io::Error) -> NotStarted {
    let programs = [
        ERROR_FILE_NOT_FOUND,
        ERROR_PATH_NOT_FOUND,
        ERROR_ACCESS_DENIED,
        ERROR_BAD_EXE_FORMAT,
        ERROR_INVALID_NAME,
        ERROR_DIRECTORY,
    ];
    let code = error.raw_os_error().map(i32::cast_unsigned);
    if code.is_none_or(|code| programs.contains(&code)) {
        NotStarted::Io(error)
    } else {
        NotStarted::Refused(at(Step::Access)(error))
    }
}

/// Counts all processor time of a helper, what Windows computes for it as well, and ends it when that is used up.
async fn watch(job: Weak<Job>, is_used_up: Arc<AtomicBool>, seconds: u32) {
    loop {
        tokio::time::sleep(LOOK).await;
        let Some(job) = job.upgrade() else {
            return;
        };
        // One that can't be counted is not let go on.
        if job.used().map_or(true, |(_, all)| all >= seconds.into()) {
            is_used_up.store(true, Ordering::Relaxed);
            job.end();
            return;
        }
    }
}

/// Waits until both ends of the channel are joined. The helper's are open already, so this is at once.
pub(crate) async fn joined(started: &mut Started) -> io::Result<()> {
    started.input.connect().await?;
    started.output.connect().await
}

impl Child {
    /// Ends it, without waiting.
    pub(crate) fn kill(&mut self) {
        self.job.end();
    }

    /// Waits until it is gone.
    pub(crate) async fn wait(&mut self) -> io::Result<Ended> {
        let code = loop {
            if let Some(code) = self.process.code()? {
                break code;
            }
            tokio::time::sleep(WAIT).await;
        };
        // Windows does not say why it ended a process. The time that was used does.
        let is_used_up = self.is_used_up.load(Ordering::Relaxed)
            || self
                .job
                .used()
                .is_ok_and(|(own, _)| own >= self.seconds.into());
        Ok(if is_used_up {
            Ended::Exhausted
        } else {
            Ended::So(Died::Code(code))
        })
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.watch.abort();
        // The watch may hold the job for a moment longer.
        self.job.end();
    }
}

pub(crate) fn begin() -> Result<Handles, Refusal> {
    raw::crash_quietly().map_err(at(Step::Memory))?;
    // my-mail named the three handles that go into this process, so there is no other to be closed. The channel moves
    // away from the standard ones, so a library that prints something cannot disturb it.
    let own = |handle: io::Result<OwnedHandle>| handle.map(File::from).map_err(at(Step::Handles));
    let taken = Handles {
        input: own(io::stdin().as_handle().try_clone_to_owned())?,
        output: own(io::stdout().as_handle().try_clone_to_owned())?,
        file: own(io::stderr().as_handle().try_clone_to_owned())?,
    };
    raw::close_standard_handles().map_err(at(Step::Handles))?;
    // The first random number may need something from outside; the next ones do not.
    let _ = RandomState::new();
    Ok(taken)
}

/// The channel is not needed here: what ends the helper with my-mail is the job.
pub(crate) fn lock(hello: &Hello, _: &File) -> Result<Files, Refusal> {
    let me = raw::me().map_err(at(Step::Access))?;
    sure(
        Step::Access,
        me.is_in_a_container && me.is_restricted && me.capabilities == 0,
    )?;
    let is_limited = raw::is_limited(hello.memory, hello.processor).map_err(at(Step::Limits))?;
    sure(Step::Limits, is_limited)?;
    for what in [Without::NewCode, Without::Windows, Without::Children] {
        let is_so = raw::is_without(what).map_err(at(Step::Calls))?;
        sure(Step::Calls, is_so)?;
    }

    raw::give_up().map_err(at(Step::Access))?;

    // It is easy to believe in a lock nobody has tried. Everybody may read this file, and with what was given up it could
    // be read here too.
    let library = folder().join(r"System32\ntdll.dll");
    denied(File::open(library), ERROR_ACCESS_DENIED)?;
    denied(raw::new_code(), ERROR_DYNAMIC_CODE_BLOCKED)?;
    Ok(Files::Twice { version: 0 })
}

/// Whether something failed, and with this error: any other would mean that something else stood in the way.
fn denied<T>(attempt: io::Result<T>, by: u32) -> Result<(), Refusal> {
    match attempt {
        Err(error) if error.raw_os_error() == Some(by.cast_signed()) => Ok(()),
        Err(error) => Err(at(Step::Proof)(error)),
        Ok(_) => sure(Step::Proof, false),
    }
}

#[cfg(test)]
mod tests;
