//! macOS: the system's sandbox for programs that only compute, and limits that leave no number for a new file or
//! connection. OpenSSH locks in the part of it that talks to strangers by the same two means (`sandbox-darwin.c` there).
//!
//! The helper does it itself, before it reads a request:
//!
//! 1. **The sandbox** (`sandbox_init` with the profile "pure computation"): no files, no other programs, no services of the
//!    system, no signals to others. Apple has called the function deprecated for years, but what the large browsers rely on
//!    is this sandbox. Apple's own way, the App Sandbox, gives a program files and a folder of its own and needs a
//!    signature. If the function stops working one day, no helper starts, and `tests/breakout_macos.rs` fails.
//! 2. **No number is left** for anything that is opened (`RLIMIT_NOFILE` 0). That is what keeps it from the network: the
//!    sandbox alone would still let it make a connection. What is open already goes on working.
//! 3. **Limits** on memory, processor time, processes and the size of files.
//! 4. **The end of my-mail.** A thread waits for it, and for the channel's end, and ends the helper.
//!
//! Then it tries what must fail: a file, a connection, and more memory than it may have, in many small pieces and in one.
//!
//! # What macOS does not promise, unlike Linux
//!
//! - **Ending with my-mail** is the work of a thread inside the helper; the system does nothing by itself. A helper that was
//!   taken over can stop that thread, and lives on if my-mail then ends without ending it: without files, network
//!   and my-mail, but with its memory. As long as my-mail runs, it ends every helper from outside.
//! - **Processor time.** The system gives one signal, which can be caught. my-mail counts from outside, many times
//!   a second (`child.rs`), as long as it runs.
//! - **Memory.** Apple's manual doesn't name the limit (`RLIMIT_AS`), though the system keeps it. So it is tried at every
//!   start, and where it doesn't hold, no helper starts. It counts what is reserved, not what is used, and is set above what
//!   the program and the system's libraries have reserved by then. By Apple's source (xnu 11417 and 12377, `vm_map.c`) it is
//!   held against new memory (`vm_map_enter`), on every processor alike, but not against copies of memory that is there
//!   (`vm_map_remap`), which code that has taken the helper over can write to. The limits on what is really used
//!   (`task_set_phys_footprint_limit`, `memorystatus_control`) are for the administrator only. So my-mail looks at that
//!   from outside, many times a second, and ends the helper (`child.rs`). What it can still not see: memory that such a
//!   helper has filled and unmapped again while the kernel keeps it, in an entry (`mach_make_memory_entry_64`) or in a
//!   message to itself. Nothing bounds how much that is but the time for the job and the processor time: it may be enough to
//!   use up the memory of the Mac. A profile of our own could forbid the entries, but not the messages, without which nothing
//!   asks the kernel for anything. It is gone when the helper is.
//! - **Threads.** Nothing limits their number. Those of a helper that was taken over have its limits of memory and time
//!   together, and no more rights than it.
//! - **No short list of calls into the kernel**, and nothing against new executable memory. A forbidden call fails; it doesn't
//!   end the helper, so [`Error::BrokeRules`](crate::Error::BrokeRules) is never said here.
//! - **A look into it.** No program can attach to it as a debugger does (`PT_DENY_ATTACH`). That doesn't stop
//!   `task_for_pid`: tools of the same user that have a debugger's rights may read its memory, and so may an administrator.
//! - **Reports of crashes.** macOS writes one about a program that a signal ends, with the state of the processor and so
//!   perhaps parts of a key. A helper that crashes ends by itself instead, and there is none. What remains: one that was
//!   taken over could have it written, and macOS writes one when it ends a program whose own code was changed.
//! - **A file without a name** cannot be handed over: macOS opens a file anew only by its name, so one that was deleted
//!   meanwhile is refused.

mod child;
mod raw;

use std::fs::File;
use std::hash::RandomState;
use std::io;
use std::net::UdpSocket;
use std::os::fd::RawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;

use rustix::fs::OFlags;
use rustix::io::Errno;
use rustix::process::{Pid, Resource, Rlimit};

use super::unix::{at, denied, failed, limit};
use super::{Ended, Files, Handles};
use crate::wire::Hello;
use crate::{Died, Refusal, Step};

pub(crate) use child::{Child, FromHelper, ToHelper, joined, start};
pub(crate) use raw::{keep, let_go};

/// How long a helper whose processor time is up may go on if it catches the signal, in seconds.
const LAST_SECONDS: u64 = 2;
/// The code of a helper that crashed is this and the number of the signal, as shells write it. The codes it ends with otherwise
/// (`helper::run`) are smaller.
const CRASHED: i32 = 128;
/// The stack of the thread that waits for my-mail's end.
const SMALL_STACK: usize = 64 * 1024;
/// What a helper may have in its proof that many small pieces of memory are counted. Written to at every start, so not more.
const PROOF: u64 = 4 << 20;
/// More than any program can have reserved.
const EVERYTHING: u64 = 1 << 48;

#[allow(clippy::unnecessary_wraps)] // Another system does refuse.
pub(crate) fn ready() -> Result<(), Refusal> {
    Ok(())
}

pub(crate) fn fits(file: &File) -> io::Result<bool> {
    let flags = rustix::fs::fcntl_getfl(file)?;
    // Opened only to hear of changes, nothing can be read from it.
    let only_events = OFlags::from_bits_retain(libc::O_EVTONLY.cast_unsigned());
    let reads_only = flags & OFlags::ACCMODE == OFlags::RDONLY && !flags.intersects(only_events);
    Ok(reads_only && file.metadata()?.is_file())
}

pub(crate) fn reopen(file: &File) -> io::Result<File> {
    // Through `/dev/fd` it would be the same open file, with one reading place for both.
    let name = rustix::fs::getpath(file)?;
    let again = File::options()
        .read(true)
        // Whatever took its name meanwhile: no waiting for a pipe's other end, and no way through a link.
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(Path::new(std::ffi::OsStr::from_bytes(name.as_bytes())))?;
    let (one, other) = (file.metadata()?, again.metadata()?);
    if (one.dev(), one.ino()) != (other.dev(), other.ino()) {
        return Err(io::Error::other("another file was opened"));
    }
    Ok(again)
}

pub(crate) fn ended(status: ExitStatus) -> Ended {
    match (status.signal(), status.code()) {
        (Some(libc::SIGXCPU), _) => Ended::Exhausted,
        (Some(signal), _) => Ended::So(Died::Signal(signal)),
        // It crashed, see `raw::crash_quietly`. There are 31 signals.
        (None, Some(code)) if (CRASHED + 1..CRASHED + 32).contains(&code) => {
            Ended::So(Died::Signal(code - CRASHED))
        }
        (None, code) => Ended::So(Died::Code(code.unwrap_or(-1))),
    }
}

pub(crate) fn page() -> usize {
    rustix::param::page_size()
}

pub(crate) fn begin() -> Result<Handles, Refusal> {
    // Before anything is read: none of the memory gets into a file, a report or before a debugger.
    limit(Resource::Core, 0).map_err(at(Step::Memory))?;
    raw::crash_quietly().map_err(|error| failed(Step::Memory, &error))?;
    raw::no_debugger().map_err(|error| failed(Step::Memory, &error))?;

    // Both are asked from the system once and then remembered.
    let _ = page();
    let _ = RandomState::new();

    close_what_was_inherited().map_err(|error| failed(Step::Handles, &error))?;
    let handles = at(Step::Handles);
    // The channel moves away from the standard handles, so a library that prints something cannot disturb it.
    let own = |handle| rustix::io::fcntl_dupfd_cloexec(handle, 3).map(File::from);
    let taken = Handles {
        input: own(rustix::stdio::stdin()).map_err(&handles)?,
        output: own(rustix::stdio::stdout()).map_err(&handles)?,
        file: own(rustix::stdio::stderr()).map_err(&handles)?,
    };
    let nothing = File::options()
        .read(true)
        .write(true)
        .open("/dev/null")
        .map_err(|error| failed(Step::Handles, &error))?;
    rustix::stdio::dup2_stdin(&nothing).map_err(&handles)?;
    rustix::stdio::dup2_stderr(&nothing).map_err(&handles)?;
    // The last one: until here a refusal can still be said through it.
    rustix::stdio::dup2_stdout(&nothing).map_err(&handles)?;
    Ok(taken)
}

/// Closes everything but the three standard handles. There is no single call for it, so the system lists what is open.
fn close_what_was_inherited() -> io::Result<()> {
    for number in open_numbers()? {
        raw::close(number);
    }
    // The list is itself read through a number, which is in it.
    match open_numbers()?.len() {
        0 | 1 => Ok(()),
        _ => Err(io::Error::other("something stays open")),
    }
}

/// The numbers of what is open, without the standard handles.
fn open_numbers() -> io::Result<Vec<RawFd>> {
    let mut numbers = Vec::new();
    for entry in std::fs::read_dir("/dev/fd")? {
        let name = entry?.file_name();
        let number: Option<RawFd> = name.to_str().and_then(|name| name.parse().ok());
        numbers.extend(number.filter(|number| *number > 2));
    }
    Ok(numbers)
}

pub(crate) fn lock(hello: &Hello, input: &File) -> Result<Files, Refusal> {
    // First, as it needs a number of its own and asks about another process.
    watch(input).map_err(|error| failed(Step::Watch, &error))?;

    raw::only_compute().map_err(|error| failed(Step::Access, &error))?;
    // It is easy to believe in a lock nobody has tried. The sandbox by its own error, while there are still numbers.
    denied(File::open("/etc/passwd"), Errno::PERM)?;

    let limits = at(Step::Limits);
    let unproven = |step| Refusal { step, code: 0 };
    limit(Resource::Nofile, 0).map_err(&limits)?;
    limit(Resource::Fsize, 0).map_err(&limits)?;
    limit(Resource::Nproc, 0).map_err(&limits)?;
    let time = u64::from(hello.processor);
    rustix::process::setrlimit(
        Resource::Cpu,
        Rlimit {
            current: Some(time),
            maximum: Some(time + LAST_SECONDS),
        },
    )
    .map_err(&limits)?;
    let reserve = |size| {
        let limit = Rlimit {
            current: Some(size),
            maximum: None,
        };
        rustix::process::setrlimit(Resource::As, limit)
    };
    let reserved = smallest(EVERYTHING, page() as u64, |size| reserve(size).is_ok());
    // Many small pieces, each written to, against a limit that is soon reached: it is the same limit that is raised then.
    // Until it is, nothing may ask the allocator, in either thread: it may want more in one piece than there is.
    reserve(reserved.saturating_add(PROOF)).map_err(&limits)?;
    if raw::take_pieces(page(), 2 * PROOF) >= 2 * PROOF {
        return Err(unproven(Step::Limits));
    }
    limit(Resource::As, reserved.saturating_add(hello.memory)).map_err(&limits)?;

    // The numbers by theirs. The sandbox has nothing against a pipe.
    denied(io::pipe(), Errno::MFILE)?;
    if UdpSocket::bind("127.0.0.1:0").is_ok() {
        return Err(unproven(Step::Proof));
    }
    if can_reserve(hello.memory) {
        return Err(unproven(Step::Limits));
    }
    Ok(Files::Partly { version: 0 })
}

/// The smallest size that is accepted, to within `step`. Everything from some size on has to be.
///
/// The system accepts no limit below what the process has reserved already. Asked like this it says how much that is by its
/// own count, which is the one the limit is held against.
fn smallest(most: u64, step: u64, accepts: impl Fn(u64) -> bool) -> u64 {
    let (mut refused, mut accepted) = (0, most);
    while accepted - refused > step {
        let middle = refused + (accepted - refused) / 2;
        if accepts(middle) {
            accepted = middle;
        } else {
            refused = middle;
        }
    }
    accepted
}

/// Whether so much memory can be had in one piece. It is given back at once and never written to.
fn can_reserve(bytes: u64) -> bool {
    let Ok(bytes) = usize::try_from(bytes) else {
        return false;
    };
    let mut memory = Vec::<u8>::new();
    let result = memory.try_reserve_exact(bytes.saturating_add(page()));
    // Otherwise the compiler may leave out what nobody uses.
    std::hint::black_box(&mut memory);
    result.is_ok()
}

/// Ends the process when my-mail is gone or has closed its end of the channel, whatever the main thread is doing.
/// Otherwise a helper in the middle of long work would outlive a my-mail that crashed.
fn watch(input: &File) -> io::Result<()> {
    let parent = rustix::process::getppid();
    let queue = rustix::event::kqueue::kqueue()?;
    let input = input.try_clone()?;
    raw::tell_of_the_end(&queue, parent.unwrap_or(Pid::INIT), &input)?;
    // It may have ended before that; then another process is the parent now.
    if rustix::process::getppid() != parent {
        raw::leave();
    }
    let (started, starting) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("watch".to_owned())
        .stack_size(SMALL_STACK)
        .spawn(move || {
            let _input = input;
            let _ = started.send(());
            // Whatever it says: without the watch the helper must not go on.
            while raw::wait_for_the_end(&queue) == Err(Errno::INTR) {}
            raw::leave();
        })?;
    // A thread opens and reserves things until it runs, and the lock must not close on it before.
    starting.recv().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_size_is_found() {
        for (size, step) in [(1, 1), (12_345, 1), (EVERYTHING, 1), (400 << 30, 16_384)] {
            let found = smallest(EVERYTHING, step, |asked| asked >= size);
            assert!((size..size + step).contains(&found), "{size}: {found}");
        }
        // Where everything is accepted, nothing is reserved; that the limit then doesn't hold is found out later.
        assert!(smallest(EVERYTHING, 4096, |_| true) <= 4096);
    }

    #[test]
    fn a_crash_is_told_from_an_end_with_a_code() {
        let ended = |raw| ended(ExitStatus::from_raw(raw));
        let code = |code: i32| ended(code << 8);
        assert_eq!(code(CRASHED + libc::SIGSEGV), Ended::So(Died::Signal(11)));
        assert_eq!(ended(libc::SIGKILL), Ended::So(Died::Signal(9)));
        assert_eq!(ended(libc::SIGXCPU), Ended::Exhausted);
        for other in [0, 5, 101, 128, 160, 255] {
            assert_eq!(code(other), Ended::So(Died::Code(other)));
        }
    }

    #[test]
    fn what_is_open_is_listed() {
        use std::os::fd::AsRawFd;
        let file = File::open("/etc/passwd").unwrap();
        let numbers = open_numbers().unwrap();
        assert!(numbers.contains(&file.as_raw_fd()), "{numbers:?}");
        assert!(numbers.iter().all(|number| *number > 2));
    }

    #[test]
    fn a_file_is_opened_anew_by_its_name_and_only_the_same_one() {
        use std::io::Read;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        std::fs::write(&path, "content").unwrap();
        let mut file = File::open(&path).unwrap();
        let mut again = reopen(&file).unwrap();
        // Each has its own reading place.
        for file in [&mut file, &mut again] {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            assert_eq!(text, "content");
        }
        // It moved: the system knows its new name.
        std::fs::rename(&path, folder.path().join("moved")).unwrap();
        assert!(reopen(&file).is_ok());
        // Deleted, with another one in its place.
        std::fs::remove_file(folder.path().join("moved")).unwrap();
        std::fs::write(folder.path().join("moved"), "another").unwrap();
        std::fs::write(&path, "another").unwrap();
        assert!(reopen(&file).is_err());
    }

    /// Without a limit it gets all it asks for, and gives it back.
    #[test]
    fn pieces_are_taken_until_there_are_enough() {
        let page = page();
        assert_eq!(raw::take_pieces(page, 0), 0);
        for _ in 0..100 {
            assert_eq!(raw::take_pieces(page, 2 * PROOF), 2 * PROOF);
        }
    }

    /// What is written to is counted, and not what is only reserved.
    #[test]
    fn memory_is_counted_when_it_is_used() {
        const MUCH: usize = 256 << 20;
        let used = || raw::used(std::process::id()).unwrap().memory;
        let before = used();
        let mut memory = vec![0_u8; MUCH];
        assert!(used() < before + MUCH as u64 / 2);
        memory.chunks_mut(4096).for_each(|page| page[0] = 1);
        assert!(used() > before + MUCH as u64 / 2);
        std::hint::black_box(memory);
    }

    /// The time that a process used is counted in the right unit: about as much as the clock says.
    #[test]
    fn processor_time_is_counted_in_seconds() {
        use std::time::{Duration, Instant};
        let all = || raw::used(std::process::id()).unwrap().processor;
        let (before, since) = (all(), Instant::now());
        let used = || all().saturating_sub(before);
        while used() < Duration::from_millis(300) {
            assert!(since.elapsed() < Duration::from_secs(30));
        }
        // Other tests run at the same time and count too, on as many processors as there are.
        let processors = std::thread::available_parallelism().unwrap().get();
        let most = since.elapsed() * u32::try_from(processors + 1).unwrap();
        assert!(used() <= most + Duration::from_millis(300));
    }
}
