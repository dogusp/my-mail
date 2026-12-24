//! Every way a helper can end, and that none leaves my-mail waiting or a process behind.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)] // In what the tests call, too.

mod common;

use std::fmt::Write as _;
use std::time::Duration;

use common::{
    APP, Do, End, LIAR, PRISONER, Say, all, ask, file, gone, kill, limits, number, over, prisoner,
    prisoner_with, within,
};
#[cfg(target_os = "linux")]
use my_mail_confine::Files;
use my_mail_confine::{Died, Error, Helper, Lie, Limits, Place, Program, Step};
use tokio::io::{AsyncReadExt, empty, repeat};

#[test]
fn a_crash_says_how_and_the_helper_is_gone() {
    within(30, || async {
        for (what, how) in [
            (Do::Abort, End::Aborted.died()),
            (Do::Crash, End::Crashed.died()),
            (Do::Exit(0), Died::Code(0)),
            (Do::Exit(77), Died::Code(77)),
            (Do::Fail, Died::Code(5)),
        ] {
            let mut helper = prisoner().await;
            let process = number(&mut helper).await;
            // While there is still content on its way to it, too.
            let got = all(&mut helper, &what, repeat(1).take(10_000_000)).await;
            assert!(
                matches!(&got.end, Err(Error::Died(died)) if *died == how),
                "{what:?} ends with {:?}, not with {how:?}",
                got.end
            );
            gone(process).await;
            assert!(!helper.is_running());
            assert!(matches!(
                helper.job::<Say, _, _>(&Do::Echo, empty()),
                Err(Error::Gone)
            ));
        }
    });
}

#[test]
fn one_that_closes_the_channel_and_goes_on_is_ended() {
    within(30, || async {
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        let got = all(&mut helper, &Do::Hush, repeat(1).take(10_000_000)).await;
        // On a Mac it closes the queue of its own watch, too. Without the watch no helper goes on: it ends by itself, or is
        // ended where macOS does not tell the watch.
        let by_its_watch = |died| cfg!(target_os = "macos") && died == Died::Code(0);
        assert!(
            matches!(&got.end, Err(Error::Died(died)) if *died == Died::Silent || by_its_watch(*died)),
            "{:?}",
            got.end
        );
        gone(process).await;
        assert!(!helper.is_running());
    });
}

#[test]
fn a_panic_says_where_but_never_why() {
    within(20, || async {
        for what in [
            Do::Panic("the subject of a letter".to_owned()),
            Do::PanicInAnswer,
        ] {
            let mut helper = prisoner().await;
            let error = all(&mut helper, &what, empty()).await.end.unwrap_err();
            let Error::Panicked(place) = &error else {
                panic!("{error:?}")
            };
            assert!(
                matches!(place, Place::At { file, line: 100.. } if *file == common::PRISONERS_SOURCE),
                "{place:?}"
            );
            assert!(!format!("{error} {error:?}").contains("letter"));
        }
    });
}

#[test]
fn after_an_error_every_call_says_that_it_is_gone() {
    within(20, || async {
        let mut helper = prisoner().await;
        let mut job = helper.job::<Say, _, _>(&Do::Exit(1), empty()).unwrap();
        assert!(matches!(job.next().await, Err(Error::Died(_))));
        for _ in 0..3 {
            assert!(matches!(job.next().await, Err(Error::Gone)));
        }
    });
}

#[test]
fn killed_from_outside_it_does_not_hold_anybody_up() {
    within(30, || async {
        // Between two jobs.
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        kill(process);
        let got = all(&mut helper, &Do::Echo, repeat(1).take(10_000_000)).await;
        assert!(
            matches!(got.end, Err(Error::Died(died)) if died == End::Killed.died()),
            "{:?}",
            got.end
        );
        gone(process).await;

        // In the middle of one.
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        let (got, ()) = tokio::join!(all(&mut helper, &Do::Sleep, empty()), async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            kill(process);
        });
        assert!(matches!(got.end, Err(Error::Died(died)) if died == End::Killed.died()));
        gone(process).await;
    });
}

#[test]
#[cfg(unix)]
fn stopped_it_does_not_hold_anybody_up_either() {
    within(30, || async {
        // It neither works nor ends.
        let mut helper = prisoner_with(Limits {
            job: Duration::from_millis(500),
            ..limits()
        })
        .await;
        let process = number(&mut helper).await;
        common::send(process, rustix::process::Signal::STOP);
        let got = all(&mut helper, &Do::Echo, repeat(1).take(10_000_000)).await;
        assert!(matches!(got.end, Err(Error::TimedOut(_))));
        gone(process).await;
    });
}

#[test]
fn whoever_loses_interest_leaves_nothing_behind() {
    within(30, || async {
        // The job is dropped in its middle; the helper is kept.
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        {
            let mut job = helper.job::<Say, _, _>(&Do::Spin, empty()).unwrap();
            let waited = tokio::time::timeout(Duration::from_millis(200), job.next()).await;
            assert!(waited.is_err());
        }
        assert!(!helper.is_running());
        gone(process).await;

        // The helper is dropped between two jobs.
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        drop(helper);
        gone(process).await;
    });
}

/// A start is dropped: many of them, at different moments, also while the helper is locked in.
#[test]
fn a_start_nobody_waits_for_leaves_nothing_behind() {
    within(30, || async {
        for wait in 0..40 {
            let start = Helper::start(Program::at(PRISONER), limits());
            let _ = tokio::time::timeout(Duration::from_micros(wait * 100), start).await;
        }
        #[cfg(target_os = "linux")]
        none_is_left().await;
    });
}

/// Waits until no process that this one has started is dead and not collected.
#[cfg(target_os = "linux")]
async fn none_is_left() {
    let since = std::time::Instant::now();
    while dead_children() > 0 {
        assert!(
            since.elapsed() < Duration::from_secs(5),
            "{}",
            dead_children()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// How many processes that this one has started are dead and not collected. The other tests that run at the same time
/// have some for a moment too, never for long.
#[cfg(target_os = "linux")]
fn dead_children() -> usize {
    let own = std::process::id();
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| {
            let number: u64 = entry.ok()?.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(format!("/proc/{number}/stat")).ok()?;
            let mut rest = stat.rsplit_once(") ")?.1.split(' ');
            let state = rest.next()?;
            let parent: u32 = rest.next()?.parse().ok()?;
            (parent == own && state == "Z").then_some(())
        })
        .count()
}

#[test]
fn a_runtime_that_ends_takes_its_helpers_along() {
    within(20, || async {
        let process = tokio::task::spawn_blocking(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let mut helper = prisoner().await;
                let process = number(&mut helper).await;
                tokio::spawn(async move { all(&mut helper, &Do::Spin, empty()).await.end });
                tokio::time::sleep(Duration::from_millis(100)).await;
                process
            })
        })
        .await
        .unwrap();
        gone(process).await;
    });
}

/// What happens to a helper at work when my-mail itself is gone.
#[test]
#[cfg(unix)]
fn it_does_not_outlive_us() {
    within(30, || async {
        // Started by hand, so that the channel can be closed without ending the process.
        for what in [Do::Spin, Do::Sleep] {
            let mut child = tokio::process::Command::new(PRISONER)
                .env_clear()
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let mut input = child.stdin.take().unwrap();
            let mut hello = b"my-mail\x01".to_vec();
            let version = env!("CARGO_PKG_VERSION");
            hello.push(u8::try_from(version.len()).unwrap());
            hello.extend(version.as_bytes());
            hello.extend((256_u64 << 20).to_le_bytes());
            hello.extend(1000_u32.to_le_bytes());
            hello.extend(300_u32.to_le_bytes());
            hello.push(0);
            let request = postcard::to_allocvec(&what).unwrap();
            let mut all = Vec::new();
            for (kind, body) in [(1, &hello), (2, &request), (4, &Vec::new())] {
                all.push(kind);
                all.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
                all.extend(body);
            }
            tokio::io::AsyncWriteExt::write_all(&mut input, &all)
                .await
                .unwrap();
            let mut ready = [0; 7];
            child
                .stdout
                .as_mut()
                .unwrap()
                .read_exact(&mut ready)
                .await
                .unwrap();
            assert_eq!(ready[0], 0x81);
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(child.try_wait().unwrap().is_none(), "it is at work");
            drop(input);
            let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
            assert_eq!(status.unwrap().unwrap().code(), Some(0));
        }
    });
}

/// A helper that was taken over can keep its watch thread busy. The kernel ends it all the same.
#[test]
fn taken_over_it_does_not_outlive_us_either() {
    within(30, || async {
        for work in ["sleep", "spin"] {
            let mut app = tokio::process::Command::new(APP)
                .arg(work)
                .stdout(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let mut line = String::new();
            let mut output = tokio::io::BufReader::new(app.stdout.take().unwrap());
            tokio::io::AsyncBufReadExt::read_line(&mut output, &mut line)
                .await
                .unwrap();
            let process: u64 = line.trim().parse().unwrap();
            assert!(common::state(process).is_some());
            app.kill().await.unwrap();
            gone(process).await;
        }
    });
}

/// The same when my-mail goes on and only drops it, in the middle of work.
#[test]
fn taken_over_it_is_ended_when_it_is_dropped() {
    within(20, || async {
        let mut helper = prisoner().await;
        let process = number(&mut helper).await;
        // Windows needs no watch in the helper; on macOS nothing takes it out of the way.
        let watches = Say::Number(u64::from(cfg!(target_os = "linux")));
        assert_eq!(ask(&mut helper, &Do::Blind).await.unwrap(), watches);
        let mut job = helper.job::<Say, _, _>(&Do::Sleep, empty()).unwrap();
        let wait = tokio::time::timeout(Duration::from_millis(300), job.next());
        assert!(wait.await.is_err());
        drop(job);
        drop(helper);
        gone(process).await;
    });
}

/// The thread that started a helper may end: Tokio ends those that have nothing to do. The helper stays.
#[test]
fn it_does_not_depend_on_the_thread_that_started_it() {
    within(20, || async {
        let handle = tokio::runtime::Handle::current();
        let mut helper = std::thread::spawn(move || handle.block_on(prisoner()))
            .join()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        number(&mut helper).await;
    });
}

/// A copy of my-mail made by `fork` has only one of its threads.
#[test]
#[cfg(target_os = "linux")]
fn a_forked_copy_of_us_can_start_helpers_too() {
    within(20, || async {
        let app = tokio::process::Command::new(APP)
            .arg("fork")
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(Duration::from_secs(5), app)
            .await
            .expect("it hangs")
            .unwrap();
        let said = String::from_utf8(output.stdout).unwrap();
        assert!(said.contains("a helper ran in the copy"), "{said}");
    });
}

/// The test above ends the app when it takes too long: the copy may not stay behind then.
#[test]
#[cfg(target_os = "linux")]
fn a_forked_copy_that_hangs_ends_with_the_app() {
    within(20, || async {
        let mut app = tokio::process::Command::new(APP)
            .args(["fork", "hang"])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut said = tokio::io::BufReader::new(app.stdout.take().unwrap());
        let mut line = String::new();
        tokio::io::AsyncBufReadExt::read_line(&mut said, &mut line)
            .await
            .unwrap();
        app.kill().await.unwrap();
        gone(line.trim().parse().unwrap()).await;
    });
}

/// Nobody waits any more, and it goes on computing: the kernel counts, and its last signal cannot be caught.
#[test]
fn processor_time_ends_by_itself() {
    within(20, || async {
        let limits = Limits {
            processor: Duration::from_secs(1),
            ..limits()
        };
        // An honest one ends at the first signal, and can be told from one that was killed for its memory.
        let mut helper = prisoner_with(limits).await;
        let error = ask(&mut helper, &Do::Spin).await.unwrap_err();
        assert!(matches!(error, Error::ComputedTooLong), "{error:?}");
        // What the system computes for it counts too. (On Windows my-mail does the counting.)
        let mut helper = prisoner_with(limits).await;
        let error = ask(&mut helper, &Do::SpinInSystem).await.unwrap_err();
        assert!(matches!(error, Error::ComputedTooLong), "{error:?}");
    });
}

/// One that catches the first signal gets the other two seconds later. (On macOS it is my-mail that ends it then.)
#[test]
#[cfg(unix)]
fn processor_time_ends_for_one_that_does_not_want_to_hear_of_it() {
    within(20, || async {
        let limits = Limits {
            processor: Duration::from_secs(1),
            ..limits()
        };
        let mut helper = prisoner_with(limits).await;
        let error = ask(&mut helper, &Do::SpinOn).await.unwrap_err();
        let is_right = if cfg!(target_os = "macos") {
            matches!(error, Error::ComputedTooLong)
        } else {
            matches!(error, Error::Died(Died::Signal(libc::SIGKILL)))
        };
        assert!(is_right, "{error:?}");
    });
}

/// Starts a prisoner that finds these system calls missing.
#[cfg(target_os = "linux")]
async fn on_a_kernel_without(error: i32, calls: &[i64]) -> Result<Helper, Error> {
    let folder = tempfile::tempdir().unwrap();
    let calls: Vec<_> = calls.iter().map(ToString::to_string).collect();
    let name: std::path::PathBuf = format!("without-{error}-{}", calls.join("-")).into();
    let link = folder.path().join(name);
    std::os::unix::fs::symlink(common::OLD_KERNEL, &link).unwrap();
    Helper::start(Program::at(link), limits()).await
}

#[test]
#[cfg(target_os = "linux")]
fn without_landlock_it_runs_and_says_so() {
    within(20, || async {
        // Too old, and switched off.
        for error in [libc::ENOSYS, libc::EOPNOTSUPP] {
            let mut helper = on_a_kernel_without(error, &[libc::SYS_landlock_create_ruleset])
                .await
                .unwrap();
            assert_eq!(helper.confinement().files, Files::Once);
            // The first lock is enough.
            assert_eq!(
                ask(&mut helper, &Do::Open("/etc/passwd".to_owned()))
                    .await
                    .unwrap(),
                Say::Denied(libc::ENOSYS)
            );
            let result = ask(&mut helper, &Do::ConnectTcp("127.0.0.1:9".to_owned())).await;
            assert!(matches!(result, Err(Error::BrokeRules)));
        }
    });
}

#[test]
#[cfg(target_os = "linux")]
fn without_anything_else_it_does_not_run_and_says_what_is_missing() {
    within(30, || async {
        for (error, call, step) in [
            (libc::ENOSYS, libc::SYS_seccomp, Step::Calls),
            (libc::EACCES, libc::SYS_seccomp, Step::Calls),
            (libc::ENOSYS, libc::SYS_close_range, Step::Handles),
            (libc::EPERM, libc::SYS_landlock_restrict_self, Step::Access),
            (libc::EPERM, libc::SYS_prlimit64, Step::Memory),
            (libc::EAGAIN, libc::SYS_clone3, Step::Watch),
        ] {
            let result = on_a_kernel_without(error, &[call]).await;
            let Err(Error::NotConfined(refusal)) = &result else {
                panic!("call {call}: {result:?}")
            };
            assert_eq!(refusal.step, step, "call {call}");
            assert_eq!(refusal.code, error, "call {call}: {refusal}");
        }
    });
}

/// Starts a helper that does what a script says.
async fn liar(script: &str, limits: Limits) -> Result<Helper, Error> {
    let program = Program::at(LIAR)
        .with_file(&file(script.as_bytes()))
        .unwrap();
    Helper::start(program, limits).await
}

/// What an honest helper says from its start to the end of a job with two answers and some content.
fn transcript() -> (Vec<u8>, usize) {
    let mut all = vec![0x81, 2, 0, 0, 0, 2, 7];
    let ready = all.len();
    let answer = postcard::to_allocvec(&Say::Number(5)).unwrap();
    for (kind, body) in [
        (0x83, &answer[..]),
        (0x84, b"content"),
        (0x83, &answer[..]),
        (0x85, b""),
    ] {
        all.push(kind);
        all.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        all.extend(body);
    }
    (all, ready)
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::new();
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

/// The answers and the content of a whole job.
type Whole = (Vec<Say>, Vec<u8>);

/// One job for a helper that follows a script.
async fn one_job(script: &str, limits: Limits) -> Result<Whole, Error> {
    let mut helper = liar(script, limits).await?;
    let got = all(&mut helper, &Do::Echo, repeat(3).take(100)).await;
    got.end.map(|()| (got.answers, got.content))
}

#[test]
fn the_transcript_is_what_an_honest_helper_says() {
    within(20, || async {
        let (all, ready) = transcript();
        let script = format!("w {}\ne\nw {}\nh", hex(&all[..ready]), hex(&all[ready..]));
        let (answers, content) = one_job(&script, limits()).await.unwrap();
        assert_eq!(answers, [Say::Number(5), Say::Number(5)]);
        assert_eq!(content, b"content");
    });
}

/// Cut off after every single byte of it, in each way a process can stop.
#[test]
fn wherever_it_stops_the_caller_hears_of_it() {
    within(110, || async {
        let (all, ready) = transcript();
        let short = Limits {
            // Many processes at once take their time on the other systems.
            start: Duration::from_secs(if cfg!(target_os = "linux") { 2 } else { 20 }),
            job: Duration::from_millis(1500),
            ..limits()
        };
        let mut tests = tokio::task::JoinSet::new();
        for cut in 0..all.len() {
            for end in ["x 9", "k", "h", "c\nh"] {
                let first = hex(&all[..cut.min(ready)]);
                let script = if cut <= ready {
                    format!("w {first}\n{end}")
                } else {
                    format!("w {first}\ne\nw {}\n{end}", hex(&all[ready..cut]))
                };
                tests.spawn(async move { (cut, end, one_job(&script, short).await) });
                // Not all at once: a busy machine would make honest work look slow.
                if tests.len() >= 16 {
                    check(tests.join_next().await.unwrap().unwrap());
                }
            }
        }
        while let Some(done) = tests.join_next().await {
            check(done.unwrap());
        }
    });
}

fn check((cut, end, result): (usize, &str, Result<Whole, Error>)) {
    let error = result.expect_err("it never said that it was done");
    let right = match end {
        "x 9" => matches!(error, Error::Died(Died::Code(9))),
        "k" => {
            let end = if cfg!(windows) {
                End::Aborted
            } else {
                End::Killed
            };
            matches!(error, Error::Died(died) if died == end.died())
        }
        "h" => matches!(error, Error::TimedOut(_)),
        _ => matches!(error, Error::Died(Died::Silent)),
    };
    assert!(right, "after {cut} bytes, {end:?}: {error:?}");
}

#[test]
fn nonsense_is_called_nonsense() {
    within(60, || async {
        const READY: &str = "w 81020000000207\n";
        let first = |script: &str, right: fn(&Error) -> bool| (script.to_owned(), right);
        let later = |script: &str, right: fn(&Error) -> bool| (format!("{READY}{script}"), right);
        let place = |error: &Error| matches!(error, Error::Nonsense(Lie::OutOfPlace));
        let size = |error: &Error| matches!(error, Error::Nonsense(Lie::Size));
        let form = |error: &Error| matches!(error, Error::Nonsense(Lie::Form));
        for (script, right) in [
            // Instead of being ready: text, a kind there is not, one of my-mail's own, an answer nobody asked for.
            first(&format!("w {}\nh", hex(b"Hello, world")), place),
            first("w 0000000000\nh", place),
            first("w 0100000000\nh", place),
            first("w 8500000000\nh", place),
            // Ready in a way there is not; with too much; for a size that would take all memory.
            first("w 81020000000907\nh", form),
            first("w 8103000000020700\nh", size),
            first("w 81ffffffff\nh", size),
            // It could not lock itself in, for a reason there is not.
            first("w 8205000000ff00000000\nh", form),
            // In a job: ready once more; refusing now; a piece without content; one that is too long.
            later("e\nw 81020000000207\nh", place),
            later("e\nw 82050000000000000000\nh", place),
            later("e\nw 8400000000\nh", size),
            later("e\nw 8401000100\nh", size),
            later("e\nw 83ffffffff\nh", size),
            later("e\nw 8501000000\nh", size),
            // An answer of no kind there is, one with something behind it, an empty one.
            later("e\nw 830100000063\nh", form),
            later("e\nw 8303000000000500\nh", form),
            later("e\nw 8300000000\nh", form),
            // Never at an end.
            later("e\nf 830200000000ff\nh", |error| {
                matches!(error, Error::Nonsense(_))
            }),
            later("e\nf 8401000000aa\nh", |error| {
                matches!(error, Error::TooMuch)
            }),
            // From another version, and refusing.
            first("w 82050000000000000000\nh", |error| {
                matches!(error, Error::OtherVersion)
            }),
            first("w 82050000000626000000\nh", |error| {
                matches!(error, Error::NotConfined(refusal)
                    if refusal.step == Step::Calls && refusal.code == 0x26)
            }),
        ] {
            let tight = Limits {
                content_out: 1000,
                ..limits()
            };
            let error = one_job(&script, tight).await.unwrap_err();
            assert!(right(&error), "{script}: {error:?}");
        }
    });
}

#[test]
#[cfg(target_os = "linux")]
fn a_lock_that_only_says_it_worked_is_found_out() {
    within(20, || async {
        // Error 0: the call does nothing and says that all is well.
        for call in [libc::SYS_seccomp, libc::SYS_landlock_restrict_self] {
            let result = on_a_kernel_without(0, &[call]).await;
            assert!(
                matches!(&result, Err(Error::NotConfined(refusal)) if refusal.step == Step::Proof),
                "call {call}: {result:?}"
            );
        }
    });
}

#[test]
fn the_place_of_a_panic_carries_nothing_out() {
    within(20, || async {
        for said in [
            "hunter2/passphrase.rs:17",
            "KEY-3f9a77c0de",
            "src/a.rs:4294967295",
        ] {
            let frame = format!("86{:02x}000000{}", said.len(), hex(said.as_bytes()));
            let error = one_job(&format!("w 81020000000207\ne\nw {frame}\nh"), limits())
                .await
                .unwrap_err();
            assert!(
                matches!(error, Error::Panicked(Place::Elsewhere)),
                "{error:?}"
            );
            let shown = format!("{error} {error:?}");
            for part in ["hunter2", "3f9a", "4294967295"] {
                assert!(!shown.contains(part), "{shown}");
            }
        }
    });
}

#[test]
fn time_that_is_up_is_up_even_when_an_answer_is_there() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        // The helper answers only once there is something in its file, so never before this test wants it.
        let gate = file(b"");
        let program = Program::at(PRISONER).with_file(&gate).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        let process = number(&mut helper).await;
        let (asked, was_asked) = tokio::sync::oneshot::channel();
        let content = Asked(Some(asked));
        let mut job = helper
            .job::<Say, _, _>(&Do::AnswerOnceWritten, content)
            .unwrap();
        // It asks, waits all the time there is, and is dropped before it can look at the clock.
        let all_the_time = async {
            was_asked.await.unwrap();
            tokio::time::pause();
            let mut passes = std::pin::pin!(tokio::time::advance(limits().job));
            // The first look at it moves the clock. A second would let others see that.
            std::future::poll_fn(|context| {
                let _ = passes.as_mut().poll(context);
                std::task::Poll::Ready(())
            })
            .await;
        };
        tokio::select! {
            biased;
            () = all_the_time => {}
            early = job.next() => panic!("{early:?}"),
        }
        tokio::time::resume();
        // Now the answer comes and waits: the helper has ended, which it does after answering.
        gate.fill(b"now");
        over(process).await;
        let result = job.next().await;
        assert!(matches!(result, Err(Error::TimedOut(_))), "{result:?}");
    });
}

/// No content. It says when it is asked for some, which is when the request is on its way.
struct Asked(Option<tokio::sync::oneshot::Sender<()>>);

impl tokio::io::AsyncRead for Asked {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if let Some(asked) = self.0.take() {
            let _ = asked.send(());
        }
        std::task::Poll::Ready(Ok(()))
    }
}

#[test]
fn done_before_it_has_everything_is_a_lie() {
    within(20, || async {
        let mut helper = liar("w 81020000000207\nw 8500000000\nh", limits())
            .await
            .unwrap();
        // More than a pipe holds: it cannot all be on its way.
        let got = all(&mut helper, &Do::Echo, repeat(3).take(10_000_000)).await;
        assert!(
            matches!(got.end, Err(Error::Nonsense(Lie::TooSoon))),
            "{:?}",
            got.end
        );
    });
}
