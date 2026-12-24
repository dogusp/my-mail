//! The same as `breakout.rs` for macOS: whatever its lock promises (`src/sys/macos/mod.rs`) has to hold here, on a real
//! system.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::panic)] // In what the tests call, too.

mod common;

use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use common::{Do, PRISONER, Say, ask, file, gone, limits, number, prisoner, prisoner_with, within};
use my_mail_confine::{Died, Error, Files, Helper, Limits, Program};

/// The sandbox refuses.
const FORBIDDEN: Say = Say::Denied(libc::EPERM);

/// `KERN_NO_SPACE`.
const NO_ROOM: i32 = 3;

/// The sandbox refuses, or there is no number left for it: whichever the system looks at first.
fn is_denied(answer: &Say) -> bool {
    matches!(answer, Say::Denied(libc::EPERM | libc::EMFILE))
}

/// Tries one thing in a helper of its own.
async fn attempt(what: Do) -> Result<Say, Error> {
    let mut helper = prisoner().await;
    ask(&mut helper, &what).await
}

/// Apple calls the function deprecated. The day it does nothing any more, or is gone, this is the test that says so: what is
/// tried here needs no number for an open file, so nothing but the sandbox stands in the way.
#[test]
fn the_sandbox_still_works() {
    within(30, || async {
        let program = Program::at(PRISONER);
        let started = Helper::start(program, limits()).await;
        let mut helper = started.expect("macOS no longer locks a helper in");
        let folder = tempfile::tempdir().unwrap();
        let secret = folder.path().join("secret");
        std::fs::write(&secret, "secret").unwrap();
        let path = secret.to_str().unwrap();
        for what in [Do::Look(path.to_owned()), Do::Remove(path.to_owned())] {
            assert_eq!(
                ask(&mut helper, &what).await.unwrap(),
                FORBIDDEN,
                "{what:?}"
            );
        }
        assert_eq!(std::fs::read(&secret).unwrap(), b"secret");
    });
}

#[test]
fn it_opens_no_file() {
    within(60, || async {
        let folder = tempfile::tempdir().unwrap();
        let secret = folder.path().join("secret");
        std::fs::write(&secret, "secret").unwrap();
        let new = folder.path().join("new");
        let shown = |path: &std::path::Path| path.to_str().unwrap().to_owned();
        let mut attempts = vec![
            Do::Open(shown(&secret)),
            Do::Create(shown(&secret)),
            Do::Create(shown(&new)),
            Do::List(shown(folder.path())),
            Do::List("/".to_owned()),
            Do::Create("/tmp/my-mail-test".to_owned()),
        ];
        for path in ["/etc/passwd", "/dev/null", "/dev/fd/3", PRISONER] {
            attempts.push(Do::Open(path.to_owned()));
        }
        let mut helper = prisoner().await;
        let mut wrong = Vec::new();
        for what in attempts {
            let answer = ask(&mut helper, &what).await.unwrap();
            if !is_denied(&answer) {
                wrong.push((what, answer));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert_eq!(std::fs::read(&secret).unwrap(), b"secret");
        assert!(!new.exists());
    });
}

#[test]
fn the_file_it_has_can_only_be_read() {
    within(20, || async {
        let handed = file(b"for reading");
        let program = Program::at(PRISONER).with_file(&handed).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        assert_eq!(
            ask(&mut helper, &Do::WriteFile).await.unwrap(),
            Say::Denied(libc::EBADF)
        );
        let answer = ask(&mut helper, &Do::ReadFile { from: 4, count: 3 }).await;
        assert_eq!(answer.unwrap(), Say::Bytes(b"rea".to_vec()));
    });
}

#[test]
fn it_reaches_no_network() {
    within(60, || async {
        // Somebody listens to each of them, so only the lock can be why nothing arrives.
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("socket");
        let unix = UnixListener::bind(&path).unwrap();
        for what in [
            Do::ConnectTcp(tcp.local_addr().unwrap().to_string()),
            Do::SendUdp(udp.local_addr().unwrap().to_string()),
            Do::ConnectUnix(path.to_str().unwrap().to_owned()),
        ] {
            let answer = attempt(what.clone()).await.unwrap();
            assert!(is_denied(&answer), "{what:?}: {answer:?}");
        }
        tcp.set_nonblocking(true).unwrap();
        udp.set_nonblocking(true).unwrap();
        unix.set_nonblocking(true).unwrap();
        assert!(tcp.accept().is_err());
        assert!(udp.recv(&mut [0; 10]).is_err());
        assert!(unix.accept().is_err());
    });
}

/// It could end any program of the user otherwise, my-mail too.
#[test]
fn it_signals_nobody_but_itself() {
    within(20, || async {
        let mut victim = prisoner().await;
        let victim_number = number(&mut victim).await;
        let answer = attempt(Do::Reach(victim_number)).await.unwrap();
        assert_eq!(answer, FORBIDDEN);
        assert_eq!(number(&mut victim).await, victim_number);
    });
}

#[test]
fn it_starts_no_process() {
    within(30, || async {
        for program in ["/usr/bin/true", common::LIAR] {
            let answer = attempt(Do::Run(program.to_owned())).await.unwrap();
            assert!(matches!(answer, Say::Denied(_)), "{answer:?}");
        }
    });
}

#[test]
fn it_takes_no_more_memory_than_it_may() {
    within(60, || async {
        const MIB: u64 = 1024 * 1024;
        let small = Limits {
            memory: 200 * MIB,
            ..limits()
        };
        let mut helper = prisoner_with(small).await;
        let answer = ask(&mut helper, &Do::Take(100 * MIB)).await;
        assert_eq!(answer.unwrap(), Say::Allowed);
        for greedy in [
            Do::Take(300 * MIB),
            Do::Take(1 << 45),
            Do::TakeForever(16 * MIB),
        ] {
            let mut helper = prisoner_with(small).await;
            let result = ask(&mut helper, &greedy).await;
            assert!(
                matches!(result, Err(Error::Died(Died::Signal(libc::SIGABRT)))),
                "{greedy:?}: {result:?}"
            );
        }
        // Small ones come from what the allocator had in reserve first, so either may be there first: the system's limit, or
        // my-mail. Copies are ended by my-mail, unless the system counts them one day: then there is no room for them.
        for greedy in [Do::TakeForever(4096), Do::TakeUncounted] {
            let mut helper = prisoner_with(small).await;
            let process = number(&mut helper).await;
            let result = ask(&mut helper, &greedy).await;
            let is_stopped = match &result {
                Err(Error::Died(Died::Signal(libc::SIGABRT | libc::SIGKILL))) => true,
                Ok(Say::Denied(NO_ROOM)) => greedy == Do::TakeUncounted,
                _ => false,
            };
            assert!(is_stopped, "{greedy:?}: {result:?}");
            drop(helper);
            gone(process).await;
        }
        // Nor does it end in the stack.
        let result = attempt(Do::Recurse).await;
        assert!(
            matches!(result, Err(Error::Died(Died::Signal(_)))),
            "{result:?}"
        );
    });
}

/// What neither the system nor my-mail counts, as the lock's own text says. The day this fails, the text can promise more.
#[test]
fn memory_it_keeps_out_of_sight_goes_with_it() {
    within(60, || async {
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        // Twice as much as it may have.
        let most = 2 * limits().memory;
        let result = ask(&mut helper, &Do::TakeUnseen(most)).await;
        assert_eq!(result.unwrap(), Say::Allowed);
        drop(helper);
        gone(process).await;
    });
}

#[test]
fn it_takes_no_more_time_than_it_may() {
    within(30, || async {
        for what in [Do::Spin, Do::Sleep, Do::SpinInSystem] {
            let mut helper = prisoner_with(Limits {
                job: Duration::from_millis(700),
                ..limits()
            })
            .await;
            let process = number(&mut helper).await;
            let since = Instant::now();
            let result = ask(&mut helper, &what).await;
            assert!(matches!(result, Err(Error::TimedOut(_))), "{result:?}");
            assert!(since.elapsed() < Duration::from_secs(5));
            gone(process).await;
        }
    });
}

/// Nothing limits their number, which is said in the lock's own text. They have no more rights than the first one.
#[test]
fn a_thread_it_starts_is_locked_in_like_it() {
    within(20, || async {
        let mut helper = prisoner().await;
        assert_eq!(
            ask(&mut helper, &Do::StartThread).await.unwrap(),
            Say::Allowed
        );
        let there = Do::OpenInThread("/etc/passwd".to_owned());
        let answer = ask(&mut helper, &there).await.unwrap();
        assert!(is_denied(&answer), "{answer:?}");
    });
}

#[test]
fn only_a_plain_file_with_a_name_open_for_reading_is_handed_over() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("file");
    let to_write = std::fs::File::create(&path).unwrap();
    let both = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let a_folder = std::fs::File::open(folder.path()).unwrap();
    let a_device = std::fs::File::open("/dev/zero").unwrap();
    let only_events = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_EVTONLY)
        .open(&path)
        .unwrap();
    for unfit in [to_write, both, a_folder, a_device, only_events] {
        let result = Program::at(PRISONER).with_file(&unfit);
        assert!(
            matches!(result, Err(Error::UnfitFile)),
            "{unfit:?}: {result:?}"
        );
    }
    let fit = std::fs::File::open(&path).unwrap();
    assert!(Program::at(PRISONER).with_file(&fit).is_ok());
    // macOS opens a file anew only by its name.
    std::fs::remove_file(&path).unwrap();
    let result = Program::at(PRISONER).with_file(&fit);
    assert!(matches!(result, Err(Error::Start(_))), "{result:?}");
}

/// Neither about one that aborts nor about one that reads where nothing is, or whose stack is full.
#[test]
fn a_crash_leaves_no_report() {
    within(60, || async {
        for what in [Do::Abort, Do::Crash, Do::Recurse] {
            attempt(what).await.unwrap_err();
        }
        // macOS writes them after the end.
        tokio::time::sleep(Duration::from_secs(10)).await;
        let home = std::env::var("HOME").unwrap();
        let reports: Vec<_> = [
            format!("{home}/Library/Logs/DiagnosticReports"),
            "/Library/Logs/DiagnosticReports".to_owned(),
        ]
        .iter()
        .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("confine-test-prisoner"))
        .collect();
        assert!(reports.is_empty(), "{reports:#?}");
    });
}

#[test]
fn it_says_how_well_it_is_locked_in() {
    within(20, || async {
        let files = prisoner().await.confinement().files;
        assert_eq!(files, Files::Partly { version: 0 });
    });
}
