//! What stands in the way when nothing starts: the only place that sees the parts of the lock one by one.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::wire::{Kind, VERSION, frame};

const HELLO: Hello = Hello {
    memory: 256 << 20,
    message: 1000,
    processor: 60,
    file: false,
};

/// Starts the prisoner by a plan, and tells what it said first, or how it ended.
async fn by(plan: Plan) -> String {
    // Cargo puts it above the folder of this test, and makes it with the other tests (`cargo test`, not `--lib`).
    let this = std::env::current_exe().unwrap();
    let mut places = this
        .ancestors()
        .map(|folder| folder.join("confine-test-prisoner.exe"));
    let program = places.find(|path| path.is_file()).unwrap();
    let mut started = match start_by(plan, &program, None, &HELLO) {
        Ok(started) => started,
        Err(why) => return format!("not made: {why:?}"),
    };
    if let Err(error) = joined(&mut started).await {
        return format!("not joined: {error:?}");
    }
    let hello = frame(Kind::Hello, &HELLO.pack(VERSION)).unwrap();
    let sent = started.input.write_all(&hello).await;
    let mut said = [0; 10];
    let read = started.output.read(&mut said);
    let read = tokio::time::timeout(Duration::from_secs(10), read).await;
    let said = match read {
        Ok(Ok(count)) if count > 0 => format!("said {:02x?}", &said[..count]),
        other => format!("said nothing: {other:?}, sent {sent:?}"),
    };
    // It ends when the channel does.
    drop((started.input, started.output));
    let ended = tokio::time::timeout(Duration::from_secs(10), started.child.wait()).await;
    match ended {
        Ok(Ok(Ended::So(Died::Code(code)))) => format!("{said}, and ended with {code:#x}"),
        other => format!("{said}, and {other:?}"),
    }
}

/// Only the last one is what my-mail does. The others say, if it fails, which part of it is why.
#[tokio::test]
async fn it_starts_with_every_part_of_the_lock() {
    let mut all = Vec::new();
    for plan in [
        Plan {
            rights: Rights::ToStart,
            is_strict: false,
            mitigations: 0,
        },
        Plan {
            rights: Rights::ToStart,
            mitigations: 0,
            ..FULL
        },
        Plan {
            mitigations: 0,
            ..FULL
        },
        Plan {
            is_strict: false,
            ..FULL
        },
        Plan {
            mitigations: without::ALL & !without::WINDOWS,
            ..FULL
        },
        Plan {
            mitigations: without::ALL & !without::NEW_CODE,
            ..FULL
        },
        Plan {
            mitigations: without::ALL & !without::WRONG_HANDLES,
            ..FULL
        },
        Plan {
            mitigations: without::ALL & !without::FOREIGN_LIBRARIES,
            ..FULL
        },
        FULL,
    ] {
        all.push(format!("{plan:x?}: {}", by(plan).await));
    }
    let last = all.last().unwrap();
    assert!(
        last.contains("said [81, 02, 00, 00, 00, 02, 00]") && last.ends_with("ended with 0x0"),
        "{all:#?}"
    );
}

#[test]
fn a_lock_is_proven_only_by_its_own_error() {
    let fails = |code: u32| Err::<(), _>(io::Error::from_raw_os_error(code.cast_signed()));
    assert_eq!(denied(fails(5), ERROR_ACCESS_DENIED), Ok(()));
    let step = Step::Proof;
    for (attempt, code) in [
        (fails(2), 2),
        (Err(io::ErrorKind::Other.into()), 0),
        (Ok(()), 0),
    ] {
        let refused = Err(Refusal { step, code });
        assert_eq!(denied(attempt, ERROR_ACCESS_DENIED), refused);
    }
}

#[test]
fn only_an_error_of_the_program_is_called_one() {
    let error = |code: u32| io::Error::from_raw_os_error(code.cast_signed());
    assert!(matches!(
        not_made(error(ERROR_FILE_NOT_FOUND)),
        NotStarted::Io(_)
    ));
    let refused = Refusal {
        step: Step::Access,
        code: 87,
    };
    assert!(matches!(not_made(error(87)), NotStarted::Refused(why) if why == refused));
}

#[test]
fn a_report_of_a_crash_leaves_the_heap_out() {
    raw::crash_quietly().unwrap();
    assert!(raw::reports_leave_the_heap_out().unwrap());
}

/// As Windows keeps it for the user: a value with the name of the program that is not 0.
#[test]
fn windows_is_told_to_write_no_reports_about_a_program() {
    const LIST: &str =
        r"HKCU\Software\Microsoft\Windows\Windows Error Reporting\ExcludedApplications";
    let name = format!("my-mail-test-{}.exe", std::process::id());
    let reg = |what: &str, more: &[&str]| {
        let arguments = [what, LIST, "/v", &name];
        std::process::Command::new("reg")
            .args(arguments)
            .args(more)
            .output()
            .unwrap()
    };
    assert!(!reg("query", &[]).status.success());
    raw::no_reports_about(&Path::new(r"C:\somewhere").join(&name)).unwrap();
    let listed = reg("query", &[]);
    assert!(reg("delete", &["/f"]).status.success());
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listed.contains("0x1"), "{listed}");
    assert!(raw::no_reports_about(Path::new(r"C:\")).is_err());
}
