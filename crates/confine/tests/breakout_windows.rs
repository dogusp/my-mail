//! The same as `breakout.rs` for Windows: whatever its lock promises (`src/sys/windows/mod.rs`) has to hold here, on a real
//! system.
#![cfg(target_os = "windows")]
#![allow(clippy::unwrap_used, clippy::panic)] // In what the tests call, too.

mod common;

use std::net::{TcpListener, UdpSocket};
use std::time::{Duration, Instant};

use common::{Do, End, Say, ask, file, gone, limits, number, prisoner, prisoner_with, within};
use my_mail_confine::{Died, Error, Files, Helper, Limits, Program};

/// Windows refuses because this process may not.
const DENIED: Say = Say::Denied(5);

/// Tries one thing in a helper of its own.
async fn attempt(what: Do) -> Result<Say, Error> {
    let mut helper = prisoner().await;
    ask(&mut helper, &what).await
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
        ];
        // Windows' own files too, which every program can read, and the folder of the container itself.
        let own = std::env::var("LOCALAPPDATA").unwrap();
        for path in [
            r"C:\Windows\win.ini",
            r"C:\Windows\System32\ntdll.dll",
            r"C:\Windows\System32\drivers\etc\hosts",
            r"\\.\PhysicalDrive0",
            common::PRISONER,
        ] {
            attempts.push(Do::Open(path.to_owned()));
        }
        for path in [
            format!(r"{own}\Packages\my-mail.helper\AC\new"),
            r"C:\Users\Public\my-mail-test".to_owned(),
            r"C:\Windows\Temp\my-mail-test".to_owned(),
        ] {
            attempts.push(Do::Create(path));
        }
        for path in [r"C:\", r"C:\Windows", r"C:\Users"] {
            attempts.push(Do::List(path.to_owned()));
        }
        let mut helper = prisoner().await;
        let mut wrong = Vec::new();
        for what in attempts {
            let answer = ask(&mut helper, &what).await.unwrap();
            if answer != DENIED {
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
        let program = Program::at(common::PRISONER).with_file(&handed).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        assert_eq!(ask(&mut helper, &Do::WriteFile).await.unwrap(), DENIED);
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
        for what in [
            Do::ConnectTcp(tcp.local_addr().unwrap().to_string()),
            Do::SendUdp(udp.local_addr().unwrap().to_string()),
        ] {
            let result = attempt(what.clone()).await;
            assert!(
                // Where the network library could not even be loaded, Rust gives up.
                matches!(result, Ok(Say::Denied(_)) | Err(Error::Panicked(_))),
                "{what:?}: {result:?}"
            );
        }
        tcp.set_nonblocking(true).unwrap();
        udp.set_nonblocking(true).unwrap();
        assert!(tcp.accept().is_err());
        assert!(udp.recv(&mut [0; 10]).is_err());
    });
}

#[test]
fn it_talks_to_no_other_program() {
    within(30, || async {
        let name = format!(r"\\.\pipe\my-mail-test-{}", std::process::id());
        let _server = tokio::net::windows::named_pipe::ServerOptions::new()
            .create(&name)
            .unwrap();
        let mut victim = prisoner().await;
        let victim_number = number(&mut victim).await;
        let mut helper = prisoner().await;
        for what in [
            Do::ConnectUnix(name),
            Do::Reach(victim_number),
            Do::Reach(std::process::id().into()),
        ] {
            assert_eq!(ask(&mut helper, &what).await.unwrap(), DENIED, "{what:?}");
        }
        assert_eq!(number(&mut victim).await, victim_number);
    });
}

#[test]
fn it_starts_no_process() {
    within(30, || async {
        for program in [r"C:\Windows\System32\cmd.exe", common::LIAR] {
            let answer = attempt(Do::Run(program.to_owned())).await.unwrap();
            assert!(matches!(answer, Say::Denied(_)), "{answer:?}");
        }
    });
}

#[test]
fn it_makes_no_memory_executable() {
    within(20, || async {
        // ERROR_DYNAMIC_CODE_BLOCKED
        assert_eq!(attempt(Do::NewCode).await.unwrap(), Say::Denied(1655));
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
            Do::TakeForever(4096),
        ] {
            let mut helper = prisoner_with(small).await;
            let result = ask(&mut helper, &greedy).await;
            assert!(
                matches!(result, Err(Error::Died(died)) if died == End::Aborted.died()),
                "{greedy:?}: {result:?}"
            );
        }
        // Nor does it end in the stack.
        let result = attempt(Do::Recurse).await;
        assert!(
            matches!(result, Err(Error::Died(Died::Code(_)))),
            "{result:?}"
        );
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
        let there = Do::OpenInThread(r"C:\Windows\win.ini".to_owned());
        assert_eq!(ask(&mut helper, &there).await.unwrap(), DENIED);
    });
}

/// Neither about one that aborts, which Windows tells apart from other crashes, nor about one that reads where nothing is.
/// Where Windows writes no reports at all this shows nothing; the lists it is told by are looked at in
/// `src/sys/windows/tests.rs`.
#[test]
fn a_crash_leaves_no_report() {
    within(40, || async {
        let folders = {
            let all = std::env::var("ProgramData").unwrap();
            let own = std::env::var("LOCALAPPDATA").unwrap();
            [
                format!(r"{all}\Microsoft\Windows\WER\ReportArchive"),
                format!(r"{all}\Microsoft\Windows\WER\ReportQueue"),
                format!(r"{own}\Microsoft\Windows\WER\ReportArchive"),
                format!(r"{own}\Microsoft\Windows\WER\ReportQueue"),
                format!(r"{own}\CrashDumps"),
            ]
        };
        for what in [Do::Abort, Do::Crash] {
            attempt(what).await.unwrap_err();
        }
        // Windows writes them after the end.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let reports: Vec<_> = folders
            .iter()
            .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten())
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains("confine-test-pri"))
            .collect();
        assert!(reports.is_empty(), "{reports:#?}");
    });
}

#[test]
fn it_says_how_well_it_is_locked_in() {
    within(20, || async {
        let files = prisoner().await.confinement().files;
        assert_eq!(files, Files::Twice { version: 0 });
    });
}
