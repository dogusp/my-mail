//! Linux: Landlock and seccomp, both without any privilege, and so also inside a Flatpak.
//!
//! Seccomp must be there. Landlock came with Linux 5.13 and can be switched off; without it the helper runs with
//! seccomp alone, which has neither opening nor connecting on its list, and [`Files::Once`] says so.

mod calls;
mod raw;

use std::fs::File;
use std::io;
use std::net::TcpListener;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;

use landlock::{
    ABI, Access, AccessFs, AccessNet, LandlockStatus, Ruleset, RulesetAttr, RulesetStatus, Scope,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::OFlags;
use rustix::io::Errno;
use rustix::process::{DumpableBehavior, Resource, Rlimit, Signal};

use super::{Ended, Files, Handles};
use crate::wire::Hello;
use crate::{Died, Refusal, Step};

/// How many files may be open at most: the channel, the file, what stands in for the standard handles, and room.
const OPEN: u64 = 16;
/// How many signals may wait. They count for all programs of the user together, so a helper that queued as many as
/// it is given would leave none for my-mail, whose timers need them too.
const SIGNALS: u64 = 16;
/// How long a helper whose processor time is up may go on if it catches the signal, in seconds.
const LAST_SECONDS: u64 = 2;
/// The stack of the thread that waits for my-mail's end.
const SMALL_STACK: usize = 64 * 1024;

/// A step that failed with this error.
fn at(step: Step) -> impl Fn(Errno) -> Refusal {
    move |error| Refusal {
        step,
        code: error.raw_os_error(),
    }
}

/// The same for an error of the standard library.
fn failed(step: Step, error: &io::Error) -> Refusal {
    Refusal {
        step,
        code: error.raw_os_error().unwrap_or(0),
    }
}

// The three systems share this form; the others do refuse.
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ready() -> Result<(), Refusal> {
    Ok(())
}

pub(crate) fn folder() -> &'static Path {
    Path::new("/")
}

pub(crate) fn fits(file: &File) -> io::Result<bool> {
    let flags = rustix::fs::fcntl_getfl(file)?;
    // `O_PATH` counts as reading only, but nothing can be read from it.
    let reads_only = flags & OFlags::ACCMODE == OFlags::RDONLY && !flags.contains(OFlags::PATH);
    Ok(reads_only && file.metadata()?.is_file())
}

pub(crate) fn reopen(file: &File) -> io::Result<File> {
    // Through the handle and not by a name: the file may have another one by now, or none.
    let again = File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let (one, other) = (file.metadata()?, again.metadata()?);
    if (one.dev(), one.ino()) != (other.dev(), other.ino()) {
        return Err(io::Error::other("another file was opened"));
    }
    Ok(again)
}

pub(crate) fn ended(status: ExitStatus) -> Ended {
    match (status.signal(), status.code()) {
        (Some(libc::SIGSYS), _) => Ended::Forbidden,
        (Some(libc::SIGXCPU), _) => Ended::Exhausted,
        (Some(signal), _) => Ended::So(Died::Signal(signal)),
        (None, code) => Ended::So(Died::Code(code.unwrap_or(-1))),
    }
}

pub(crate) use raw::{keep, let_go};

pub(crate) fn page() -> usize {
    rustix::param::page_size()
}

pub(crate) fn begin() -> Result<Handles, Refusal> {
    // Before anything is read. Nobody of the same user can look into the memory from here on, and none of it
    // ever gets into a file: a process that cannot be dumped has no core dump, not even through a crash
    // reporter. (my-mail itself cannot do this, see `app/src/core_dumps.rs`; a helper needs no portal.)
    let memory = at(Step::Memory);
    limit(Resource::Core, 0).map_err(&memory)?;
    rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(memory)?;

    // It is asked from the system once and then remembered; when the lock is on, asking is not possible any more.
    let _ = page();

    let handles = at(Step::Handles);
    raw::close_from(3).map_err(|error| failed(Step::Handles, &error))?;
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
    end_with_my_mail(&taken.input).map_err(at(Step::Watch))?;
    Ok(taken)
}

/// Has the kernel end this process when my-mail ends. Nothing here can take that back once `prctl` is gone.
///
/// The kernel looks at the *thread* that started the process; `host/process.rs` starts every helper from one that
/// lives as long as my-mail.
fn end_with_my_mail(input: &File) -> Result<(), Errno> {
    rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
    // my-mail may have ended before that. Its end of the channel closed first, then.
    let mut handles = [PollFd::new(input, PollFlags::empty())];
    let now = Timespec::default();
    if poll(&mut handles, Some(&now))? > 0 {
        raw::leave();
    }
    Ok(())
}

/// Sets a limit so that it cannot be raised again.
fn limit(resource: Resource, value: u64) -> Result<(), Errno> {
    rustix::process::setrlimit(
        resource,
        Rlimit {
            current: Some(value),
            maximum: Some(value),
        },
    )
}

pub(crate) fn lock(hello: &Hello, input: &File) -> Result<Files, Refusal> {
    // Both ways of locking in need this first: no program started from here could ever gain rights.
    rustix::thread::set_no_new_privs(true).map_err(at(Step::Access))?;
    let files = access()?;
    // It is easy to believe in a lock nobody has tried. Each one is tried by itself, and by the error that only it
    // gives: here Landlock's, before there is a list of calls.
    if files != Files::Once {
        denied(File::open("/dev/null"), Errno::ACCESS)?;
    }
    if let Files::Twice { .. } = files {
        denied(TcpListener::bind("127.0.0.1:0"), Errno::ACCESS)?;
    }
    // After Landlock, which holds for a thread and those it starts, and before the filter, which forbids
    // starting one.
    watch(input).map_err(|error| failed(Step::Watch, &error))?;

    let limits = at(Step::Limits);
    limit(Resource::As, hello.memory).map_err(&limits)?;
    limit(Resource::Nofile, OPEN).map_err(&limits)?;
    limit(Resource::Fsize, 0).map_err(&limits)?;
    limit(Resource::Nproc, 0).map_err(&limits)?;
    limit(Resource::Sigpending, SIGNALS).map_err(&limits)?;
    // Two signals: the first says why, the second one cannot be caught.
    let time = u64::from(hello.processor);
    rustix::process::setrlimit(
        Resource::Cpu,
        Rlimit {
            current: Some(time),
            maximum: Some(time + LAST_SECONDS),
        },
    )
    .map_err(&limits)?;

    let calls = |error: seccompiler::Error| match error {
        seccompiler::Error::Prctl(error) | seccompiler::Error::Seccomp(error) => {
            failed(Step::Calls, &error)
        }
        _ => Refusal {
            step: Step::Calls,
            code: 0,
        },
    };
    for filter in calls::filters(std::process::id()).map_err(calls)? {
        // For both threads.
        seccompiler::apply_filter_all_threads(&filter).map_err(calls)?;
    }

    // The list of calls, by its error: it comes before Landlock's, and Landlock has nothing against a pipe.
    denied(io::pipe(), Errno::NOSYS)?;
    denied(File::open("/dev/null"), Errno::NOSYS)?;
    Ok(files)
}

/// Whether something failed, and with this error: any other would mean that something else stood in the way.
fn denied<T>(attempt: io::Result<T>, by: Errno) -> Result<(), Refusal> {
    match attempt {
        Err(error) if error.raw_os_error() == Some(by.raw_os_error()) => Ok(()),
        Err(error) => Err(failed(Step::Proof, &error)),
        Ok(_) => Err(Refusal {
            step: Step::Proof,
            code: 0,
        }),
    }
}

/// Takes away all files and the network by the kernel's access control, as far as this kernel can.
fn access() -> Result<Files, Refusal> {
    let refused = |_| Refusal {
        step: Step::Access,
        code: Errno::from_io_error(&io::Error::last_os_error()).map_or(0, Errno::raw_os_error),
    };
    // The newest version the crate knows; it leaves out by itself what the kernel does not have.
    let newest = ABI::V10;
    let status = Ruleset::default()
        .handle_access(AccessFs::from_all(newest))
        .and_then(|rules| rules.handle_access(AccessNet::from_all(newest)))
        .and_then(|rules| rules.scope(Scope::from_all(newest)))
        .and_then(Ruleset::create)
        .and_then(landlock::RulesetCreated::restrict_self)
        .map_err(refused)?;
    let LandlockStatus::Available { effective_abi, .. } = status.landlock else {
        return Ok(Files::Once);
    };
    if status.ruleset == RulesetStatus::NotEnforced {
        return Err(Refusal {
            step: Step::Access,
            code: 0,
        });
    }
    let version = effective_abi as u8;
    Ok(if effective_abi >= ABI::V4 {
        Files::Twice { version }
    } else {
        Files::Partly { version }
    })
}

/// Ends the process when my-mail's end of the channel is gone, whatever the main thread is doing. Otherwise a
/// helper in the middle of long work would outlive a my-mail that crashed.
///
/// This is the second way: the kernel does the same by itself ([`end_with_my_mail`]), even for a helper that was
/// taken over and keeps this thread busy. The thread also notices a channel that my-mail closes while it goes on.
fn watch(input: &File) -> io::Result<()> {
    let input = input.try_clone()?;
    let (started, starting) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("watch".to_owned())
        .stack_size(SMALL_STACK)
        .spawn(move || {
            let _ = started.send(());
            loop {
                // Asked for nothing, the kernel still tells about the other end's closing.
                let mut handles = [PollFd::new(&input, PollFlags::empty())];
                match poll(&mut handles, None) {
                    Ok(_) if !handles[0].revents().is_empty() => raw::leave(),
                    Ok(_) | Err(Errno::INTR) => {}
                    // Without the watch the helper must not go on.
                    Err(_) => raw::leave(),
                }
            }
        })?;
    // A thread takes memory and makes system calls until it runs, and the lock must not close on it before.
    starting.recv().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream};

    use super::*;

    /// One lock must not be taken for another.
    #[test]
    fn a_lock_is_proven_only_by_its_own_error() {
        let fails = |with: Errno| Err::<(), _>(io::Error::from(with));
        assert_eq!(denied(fails(Errno::NOSYS), Errno::NOSYS), Ok(()));
        for (attempt, code) in [
            (fails(Errno::ACCESS), Errno::ACCESS.raw_os_error()),
            (fails(Errno::MFILE), Errno::MFILE.raw_os_error()),
            (Err(io::ErrorKind::Other.into()), 0),
            (Ok(()), 0),
        ] {
            let step = Step::Proof;
            assert_eq!(denied(attempt, Errno::NOSYS), Err(Refusal { step, code }));
        }
    }

    /// The second lock alone, without the first in front of it. It holds for the thread that asked for it, so the
    /// other tests are not in it.
    #[test]
    fn landlock_alone_keeps_from_files_and_network() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        std::fs::write(&path, "content").unwrap();
        std::thread::spawn(move || {
            assert!(File::open(&path).is_ok() && TcpStream::connect(address).is_ok());
            rustix::thread::set_no_new_privs(true).unwrap();
            let files = access().unwrap();
            let denied = |error: io::Error| error.kind() == io::ErrorKind::PermissionDenied;
            if files == Files::Once {
                assert!(File::open(&path).is_ok(), "it claims less than it does");
                return;
            }
            for attempt in [
                File::open(&path).map(drop),
                File::create(&path).map(drop),
                File::create(path.with_extension("new")).map(drop),
                File::open("/etc/passwd").map(drop),
                std::fs::read_dir("/").map(drop),
                std::fs::remove_file(&path),
            ] {
                assert!(attempt.is_err_and(denied));
            }
            if let Files::Twice { .. } = files {
                assert!(TcpStream::connect(address).is_err_and(denied));
                assert!(TcpListener::bind("127.0.0.1:0").is_err_and(denied));
            }
        })
        .join()
        .unwrap();
    }
}
