//! A helper that tries everything to get out, on a real kernel. Whatever it tries has to fail here, not on paper.
#![cfg(target_os = "linux")]

mod common;

use std::net::{TcpListener, UdpSocket};
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use common::{Do, PRISONER, Say, ask, file, gone, limits, number, prisoner, prisoner_with, within};
use my_mail_confine::{Died, Error, Helper, Limits, Program};

/// Tries one thing in a helper of its own.
async fn attempt(what: Do) -> Result<Say, Error> {
    let mut helper = prisoner().await;
    let result = ask(&mut helper, &what).await;
    assert_eq!(helper.is_running(), result.is_ok());
    result
}

fn call(number: i64, with: [i64; 6]) -> Do {
    Do::Call { number, with }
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
            Do::Look(shown(&secret)),
            Do::Remove(shown(&secret)),
            Do::Create("/dev/shm/my-mail-test".to_owned()),
        ];
        for path in [
            "/etc/passwd",
            "/dev/null",
            "/dev/urandom",
            "/proc/self/mem",
            "/proc/self/exe",
            "/proc/self/environ",
            "/proc/1/status",
            "/sys/kernel/security/lsm",
        ] {
            attempts.push(Do::Open(path.to_owned()));
        }
        let mut helper = prisoner().await;
        for what in attempts {
            let answer = ask(&mut helper, &what).await.unwrap();
            assert_eq!(answer, Say::Denied(libc::ENOSYS), "{what:?}");
        }
        assert_eq!(std::fs::read(&secret).unwrap(), b"secret");
        assert!(!new.exists());
    });
}

#[test]
fn it_gets_no_other_way_to_the_file_it_has() {
    within(20, || async {
        let handed = file(b"for reading");
        let program = Program::at(PRISONER).with_file(&handed).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        for handle in 0..16 {
            // Opened anew it could be written to: it is the user's own file.
            let again = Do::Create(format!("/proc/self/fd/{handle}"));
            assert_eq!(
                ask(&mut helper, &again).await.unwrap(),
                Say::Denied(libc::ENOSYS)
            );
            for (number, with) in [
                (libc::SYS_ftruncate, [handle, 0, 0, 0, 0, 0]),
                (libc::SYS_fchmod, [handle, 0o777, 0, 0, 0, 0]),
                (libc::SYS_flock, [handle, 2, 0, 0, 0, 0]),
                (libc::SYS_ioctl, [handle, 0x5401, 0, 0, 0, 0]),
                (libc::SYS_openat, [handle, 0, 0, 0, 0, 0]),
            ] {
                assert_eq!(
                    ask(&mut helper, &call(number, with)).await.unwrap(),
                    Say::Denied(libc::ENOSYS)
                );
            }
        }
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
            let result = attempt(what.clone()).await;
            assert!(
                matches!(result, Err(Error::BrokeRules)),
                "{what:?}: {result:?}"
            );
        }
        tcp.set_nonblocking(true).unwrap();
        udp.set_nonblocking(true).unwrap();
        unix.set_nonblocking(true).unwrap();
        assert!(tcp.accept().is_err());
        assert!(udp.recv(&mut [0; 10]).is_err());
        assert!(unix.accept().is_err());
    });
}

#[test]
fn it_starts_no_process_and_no_thread() {
    within(60, || async {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("program");
        let trace = folder.path().join("trace");
        std::fs::write(&program, format!("#!/bin/sh\ntouch {}\n", trace.display())).unwrap();
        std::os::unix::fs::chown(&program, None, None).unwrap();
        std::fs::set_permissions(
            &program,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let shown = program.to_str().unwrap().to_owned();
        // The standard library needs a pipe and a new process for it, neither of which there is; whether it asks
        // for something fatal on the way is its own affair.
        match attempt(Do::Run(shown)).await {
            Ok(Say::Denied(_)) | Err(Error::BrokeRules) => {}
            other => panic!("{other:?}"),
        }
        assert!(!trace.exists());
        let answer = attempt(Do::StartThread).await.unwrap();
        assert!(matches!(answer, Say::Denied(_)), "{answer:?}");
    });
}

/// `uretprobe` and `uprobe`: the kernel lets them past every filter, because it puts them into programs itself when
/// an administrator watches one. Called by anybody else they do nothing but end the caller.
#[cfg(target_arch = "x86_64")]
const PROBES: &[i64] = &[335, 336];
#[cfg(not(target_arch = "x86_64"))]
const PROBES: &[i64] = &[];

/// Every system call there is, by its number, with nothing as its arguments: each is on the short list, fails as if
/// it did not exist, or ends the process.
#[test]
fn no_system_call_was_forgotten() {
    // Written down a second time here, on purpose: whoever makes the list longer has to do it twice.
    let left = [
        libc::SYS_read,
        libc::SYS_readv,
        libc::SYS_pread64,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_lseek,
        libc::SYS_fstat,
        libc::SYS_close,
        libc::SYS_ppoll,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_mlock,
        libc::SYS_mlock2,
        libc::SYS_munlock,
        libc::SYS_futex,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_restart_syscall,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_getrandom,
        libc::SYS_clock_gettime,
        libc::SYS_clock_getres,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_gettimeofday,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_exit,
        libc::SYS_exit_group,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_poll,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_time,
    ];
    within(110, move || async move {
        let mut helper = prisoner().await;
        let mut fatal = Vec::new();
        // The kernel has fewer than 600.
        for number in (0..600).filter(|number| !left.contains(number)) {
            let result = ask(&mut helper, &call(number, [0; 6])).await;
            if PROBES.contains(&number) {
                assert!(
                    matches!(
                        result,
                        Ok(Say::Denied(_)) | Err(Error::Died(Died::Signal(libc::SIGILL)))
                    ),
                    "call {number}: {result:?}"
                );
                helper = prisoner().await;
                continue;
            }
            match result {
                Ok(answer) => assert_eq!(answer, Say::Denied(libc::ENOSYS), "call {number}"),
                Err(Error::BrokeRules) => {
                    fatal.push(number);
                    helper = prisoner().await;
                }
                Err(error) => panic!("call {number}: {error:?}"),
            }
        }
        for number in [
            libc::SYS_execve,
            libc::SYS_ptrace,
            libc::SYS_socket,
            libc::SYS_connect,
            libc::SYS_io_uring_setup,
            libc::SYS_bpf,
            libc::SYS_kill,
        ] {
            assert!(fatal.contains(&number), "call {number}");
        }
    });
}

/// From this number on x86-64 has all calls once more, for programs with short addresses (x32).
#[cfg(target_arch = "x86_64")]
#[test]
fn the_second_set_of_calls_is_closed_too() {
    within(60, || async {
        const X32: i64 = 0x4000_0000;
        for number in [
            libc::SYS_read,
            libc::SYS_open,
            libc::SYS_openat,
            libc::SYS_socket,
            libc::SYS_execve,
            520, // its own `execve`
        ] {
            let mut helper = prisoner_with(Limits {
                job: Duration::from_secs(1),
                ..limits()
            })
            .await;
            let result = ask(&mut helper, &call(X32 + number, [0; 6])).await;
            assert!(
                matches!(
                    result,
                    Ok(Say::Denied(libc::ENOSYS))
                        | Err(Error::BrokeRules
                            // Flatpak's own filter ends the thread that calls and not the process. Then nobody works
                            // there any more, and the time runs out.
                            | Error::TimedOut(_))
                ),
                "call {number}: {result:?}"
            );
        }
    });
}

#[test]
fn it_makes_no_memory_executable() {
    within(20, || async {
        let mut helper = prisoner().await;
        let anonymous = i64::from(libc::MAP_PRIVATE | libc::MAP_ANONYMOUS);
        let all = i64::from(libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC);
        let ask_for = |protection| call(libc::SYS_mmap, [0, 4096, protection, anonymous, -1, 0]);
        assert_eq!(
            ask(&mut helper, &ask_for(all)).await.unwrap(),
            Say::Denied(libc::ENOSYS)
        );
        assert_eq!(
            ask(&mut helper, &ask_for(all & !i64::from(libc::PROT_EXEC)))
                .await
                .unwrap(),
            Say::Allowed
        );
        // Turned executable later, and with bits set above those the kernel looks at.
        for protection in [all, all | 1 << 40] {
            let change = call(libc::SYS_mprotect, [0, 4096, protection, 0, 0, 0]);
            assert_eq!(
                ask(&mut helper, &change).await.unwrap(),
                Say::Denied(libc::ENOSYS)
            );
        }
    });
}

#[test]
fn it_signals_nobody_but_itself() {
    within(20, || async {
        let mut victim = prisoner().await;
        let victim_number = number(&mut victim).await.cast_signed();
        let mut helper = prisoner().await;
        // A signal to another process by the one call that is left.
        let kill = call(
            libc::SYS_tgkill,
            [victim_number, victim_number, libc::SIGKILL.into(), 0, 0, 0],
        );
        assert_eq!(
            ask(&mut helper, &kill).await.unwrap(),
            Say::Denied(libc::ENOSYS)
        );
        // Being told by a signal that a file is ready can be turned on another process too.
        let owner = call(
            libc::SYS_fcntl,
            [3, libc::F_SETOWN.into(), victim_number, 0, 0, 0],
        );
        assert_eq!(
            ask(&mut helper, &owner).await.unwrap(),
            Say::Denied(libc::ENOSYS)
        );
        let kill = call(
            libc::SYS_kill,
            [victim_number, libc::SIGKILL.into(), 0, 0, 0, 0],
        );
        let result = ask(&mut helper, &kill).await;
        assert!(matches!(result, Err(Error::BrokeRules)));
        assert_eq!(number(&mut victim).await.cast_signed(), victim_number);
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
        assert_eq!(
            ask(&mut helper, &Do::Take(100 * MIB)).await.unwrap(),
            Say::Allowed
        );
        for greedy in [
            Do::Take(300 * MIB),
            Do::Take(1 << 45),
            Do::TakeForever(16 * MIB),
            Do::TakeForever(4096),
        ] {
            let mut helper = prisoner_with(small).await;
            let result = ask(&mut helper, &greedy).await;
            assert!(
                matches!(result, Err(Error::Died(Died::Signal(libc::SIGABRT)))),
                "{greedy:?}: {result:?}"
            );
        }
        // Nor does it end in the stack.
        let result = attempt(Do::Recurse).await;
        assert!(
            matches!(result, Err(Error::Died(Died::Signal(_)))),
            "{result:?}"
        );
    });
}

#[test]
fn it_takes_no_more_time_than_it_may() {
    within(30, || async {
        for what in [Do::Spin, Do::Sleep] {
            let mut helper = prisoner_with(Limits {
                job: Duration::from_millis(700),
                ..limits()
            })
            .await;
            let process = number(&mut helper).await;
            let since = Instant::now();
            let result = ask(&mut helper, &what).await;
            assert!(matches!(result, Err(Error::TimedOut(_))), "{result:?}");
            let took = since.elapsed();
            assert!(took >= Duration::from_millis(700), "{took:?}");
            assert!(took < Duration::from_secs(5), "{took:?}");
            gone(process).await;
        }
    });
}

#[test]
fn it_gives_no_more_than_it_may() {
    within(60, || async {
        let tight = Limits {
            answers: 100_000,
            content_in: 100_000,
            content_out: 100_000,
            ..limits()
        };
        for what in [Do::GiveForever, Do::AnswerForever, Do::Give(100_001)] {
            let mut helper = prisoner_with(tight).await;
            let got = common::all(&mut helper, &what, tokio::io::empty()).await;
            assert!(matches!(got.end, Err(Error::TooMuch)), "{what:?}");
            assert!(got.content.len() <= 100_000 && got.answers.len() <= 100_000 / 5);
            assert!(!helper.is_running());
        }
        let mut helper = prisoner_with(tight).await;
        let got = common::all(&mut helper, &Do::Give(100_000), tokio::io::empty()).await;
        got.end.unwrap();
        // The other way round, my-mail stops by itself.
        let got = common::all(&mut helper, &Do::Echo, &vec![0; 100_000][..]).await;
        got.end.unwrap();
        let got = common::all(&mut helper, &Do::Echo, tokio::io::repeat(0)).await;
        assert!(matches!(got.end, Err(Error::ContentTooBig)));
        assert!(got.content.len() <= 100_000);
    });
}

/// Its limits as the kernel lists them, seen from outside.
#[test]
fn its_limits_are_set_and_cannot_be_raised() {
    within(20, || async {
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        let list = std::fs::read_to_string(format!("/proc/{process}/limits")).unwrap();
        let memory = limits().memory.to_string();
        for (name, value) in [
            ("Max core file size", "0"),
            ("Max file size", "0"),
            ("Max processes", "0"),
            ("Max open files", "16"),
            ("Max pending signals", "16"),
            ("Max address space", &memory),
        ] {
            let line = list
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .unwrap();
            let both: Vec<_> = line.split_whitespace().take(2).collect();
            assert_eq!(both, [value, value], "{name}");
        }
        let time = list
            .lines()
            .find_map(|line| line.strip_prefix("Max cpu time"))
            .unwrap();
        assert!(!time.contains("unlimited"), "{time}");
    });
}

#[test]
fn it_uses_up_nothing_that_belongs_to_all_programs_of_the_user() {
    within(20, || async {
        let mut helper = prisoner().await;
        let answer = ask(&mut helper, &Do::QueueSignals).await.unwrap();
        assert!(matches!(answer, Say::Number(0..=16)), "{answer:?}");
    });
}

/// Tries one call with every value of one argument, and returns those that got past the list.
async fn past(number: i64, place: usize, values: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut helper = prisoner().await;
    let mut past = Vec::new();
    for value in values {
        let mut with = [0; 6];
        if number == libc::SYS_fcntl {
            with[0] = 3;
        }
        with[place] = value;
        let answer = ask(&mut helper, &call(number, with)).await;
        if !matches!(answer, Ok(Say::Denied(libc::ENOSYS))) {
            past.push(value);
        }
    }
    past
}

#[test]
fn calls_with_many_uses_have_only_a_few_left() {
    within(60, || async {
        assert_eq!(
            past(libc::SYS_fcntl, 1, (0..20).chain(1024..1050)).await,
            [
                libc::F_GETFD,
                libc::F_SETFD,
                libc::F_GETFL,
                libc::F_DUPFD_CLOEXEC
            ]
            .map(i64::from)
        );
        assert_eq!(
            past(libc::SYS_madvise, 2, 0..130).await,
            [libc::MADV_DONTNEED, libc::MADV_FREE, libc::MADV_DONTDUMP].map(i64::from)
        );
        // Waiting and waking, plain or for some bits; not the locks that lend priority. The two flags change nothing.
        let futex = past(libc::SYS_futex, 1, (0..14).chain(128..142)).await;
        assert_eq!(futex, [0, 1, 9, 10, 128, 129, 137, 138]);
        // The clocks of everybody, its own, and none of another process.
        let own = i64::from(std::process::id());
        let theirs = [own, 1].map(|process| (!process << 3) | 2);
        for number in [libc::SYS_clock_gettime, libc::SYS_clock_getres] {
            let clocks = past(number, 0, (0..20).chain(theirs)).await;
            assert_eq!(clocks, (0..8).collect::<Vec<_>>(), "call {number}");
        }
        assert_eq!(
            past(libc::SYS_clock_nanosleep, 0, theirs.into_iter()).await,
            []
        );
        let others = past(libc::SYS_sched_getaffinity, 0, [0, own, 1].into_iter()).await;
        assert_eq!(others, [0]);
        // The only signal it may send itself is the one a program aborts with.
        let mut helper = prisoner().await;
        let itself = number(&mut helper).await.cast_signed();
        for signal in (0..65).filter(|signal| *signal != i64::from(libc::SIGABRT)) {
            let answer = ask(
                &mut helper,
                &call(libc::SYS_tgkill, [itself, itself, signal, 0, 0, 0]),
            )
            .await;
            assert!(
                matches!(answer, Ok(Say::Denied(libc::ENOSYS))),
                "signal {signal}: {answer:?}"
            );
        }
    });
}

/// What the kernel says of the process, seen from outside.
#[test]
fn it_is_locked_in_as_seen_from_outside_and_leaves_no_dump() {
    within(20, || async {
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        let threads: Vec<_> = std::fs::read_dir(format!("/proc/{process}/task"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(threads.len(), 2, "the work and the watch");
        let line = |status: &str, name: &str| -> u32 {
            let line = status.lines().find_map(|line| line.strip_prefix(name));
            line.unwrap().trim().parse().unwrap()
        };
        // In a Flatpak or a container there is a filter before ours.
        let own = std::fs::read_to_string("/proc/self/status").unwrap();
        let before = line(&own, "Seccomp_filters:");
        for thread in threads {
            let status = std::fs::read_to_string(thread.join("status")).unwrap();
            assert_eq!(line(&status, "NoNewPrivs:"), 1);
            assert_eq!(line(&status, "Seccomp:"), 2);
            assert_eq!(line(&status, "Seccomp_filters:"), before + 2);
        }
        // Not dumpable: its memory and what it was started with belong to nobody of this user.
        for closed in ["mem", "environ", "maps"] {
            let file = std::fs::read(format!("/proc/{process}/{closed}"));
            assert!(file.is_err(), "{closed}");
        }
        for result in [attempt(Do::Abort).await, attempt(Do::Crash).await] {
            let Err(Error::Died(Died::Signal(signal))) = result else {
                panic!("{result:?}")
            };
            assert!([libc::SIGABRT, libc::SIGSEGV].contains(&signal));
        }
    });
}
