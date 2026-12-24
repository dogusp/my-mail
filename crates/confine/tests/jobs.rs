//! Honest work: requests, answers and content with a real helper.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

mod common;

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use common::{Do, PRISONER, Say, all, ask, file, limits, number, prisoner, prisoner_with, within};
use my_mail_confine::{Error, Event, Helper, Limits, Program};
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf, empty, repeat};

#[test]
fn a_helper_does_one_job_after_the_other_in_one_process() {
    within(20, || async {
        let mut helper = prisoner().await;
        let first = number(&mut helper).await;
        for size in [0, 1, 100, 1_000_000] {
            let bytes = vec![42; size];
            let answer = ask(&mut helper, &Do::Repeat(bytes.clone())).await;
            assert_eq!(answer.unwrap(), Say::Bytes(bytes));
        }
        assert_eq!(number(&mut helper).await, first);
        assert!(helper.is_running());
        helper.end().await;
        common::gone(first).await;
    });
}

#[test]
fn content_goes_through_in_both_directions_at_once() {
    within(60, || async {
        let mut helper = prisoner().await;
        // Around the edges of a piece, and far more than fits into both pipes and all buffers.
        for size in [0, 1, 65_535, 65_536, 65_537, 131_072, 50_000_000_usize] {
            let content: Vec<u8> = (0..=250).cycle().take(size).collect();
            let got = all(&mut helper, &Do::Echo, &content[..]).await;
            got.end.unwrap();
            assert!(got.content == content, "{size}");
            assert_eq!(got.answers, [Say::Number(size as u64)]);
        }
    });
}

#[test]
fn a_helper_need_not_read_what_it_is_given() {
    within(30, || async {
        let mut helper = prisoner().await;
        let got = all(&mut helper, &Do::Nothing, repeat(1).take(5_000_000)).await;
        got.end.unwrap();
        assert!(got.answers.is_empty() && got.content.is_empty());
        // It gives much while nobody has taken the content from it yet.
        let got = all(&mut helper, &Do::Give(5_000_000), repeat(1).take(5_000_000)).await;
        got.end.unwrap();
        assert_eq!(got.content.len(), 5_000_000);
        number(&mut helper).await;
    });
}

/// Gives one byte at a time, and makes the reader wait before each.
struct Drops(u8, bool);

impl AsyncRead for Drops {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        room: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.1 = !self.1;
        if self.1 {
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        if self.0 > 0 {
            self.0 -= 1;
            room.put_slice(&[self.0]);
        }
        Poll::Ready(Ok(()))
    }
}

#[test]
fn nothing_is_lost_when_a_waiting_call_is_dropped_again_and_again() {
    within(30, || async {
        let mut helper = prisoner().await;
        let mut job = helper
            .job::<Say, _, _>(&Do::Echo, Drops(200, false))
            .unwrap();
        let (mut content, mut answers) = (Vec::new(), Vec::new());
        loop {
            // The first look at it, and then it is dropped.
            let event = tokio::select! {
                biased;
                event = job.next() => event.unwrap(),
                () = tokio::task::yield_now() => continue,
            };
            match event {
                Some(Event::Content(piece)) => content.extend(piece),
                Some(Event::Answer(answer)) => answers.push(answer),
                None => break,
            }
        }
        assert!(content.iter().copied().eq((0..200).rev()));
        assert_eq!(answers, [Say::Number(200)]);
        assert!(job.next().await.unwrap().is_none(), "it stays done");
    });
}

#[test]
fn a_request_that_is_too_large_is_never_sent() {
    within(20, || async {
        let mut helper = prisoner_with(Limits {
            message: 1000,
            ..limits()
        })
        .await;
        let big = Do::Repeat(vec![0; 1000]);
        assert!(matches!(
            helper.job::<Say, _, _>(&big, empty()),
            Err(Error::RequestTooBig)
        ));
        number(&mut helper).await;
        // Exactly as large as it may be: the kind of the request and the length of the list take three bytes.
        let fits = Do::Repeat(vec![0; 997]);
        assert!(ask(&mut helper, &fits).await.is_ok());
    });
}

#[test]
fn an_answer_that_is_too_large_is_told_to_the_helper() {
    within(20, || async {
        let mut helper = prisoner_with(Limits {
            message: 1000,
            ..limits()
        })
        .await;
        let answer = ask(&mut helper, &Do::AnswerWith(1000)).await.unwrap();
        assert!(matches!(answer, Say::Text(_)), "{answer:?}");
        let answer = ask(&mut helper, &Do::AnswerWith(997)).await.unwrap();
        assert!(matches!(answer, Say::Bytes(_)));
    });
}

#[test]
fn a_file_is_handed_over_and_can_only_be_read() {
    within(20, || async {
        let content = b"what is in the file";
        let file = file(content);
        let program = Program::at(PRISONER).with_file(&file).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        for (from, part) in [(0, &content[..]), (8, b"in the file"), (100, b"")] {
            let answer = ask(&mut helper, &Do::ReadFile { from, count: 100 }).await;
            assert_eq!(answer.unwrap(), Say::Bytes(part.to_vec()));
        }
        assert_eq!(
            ask(&mut helper, &Do::WriteFile).await.unwrap(),
            Say::Denied(if cfg!(windows) { 5 } else { 9 })
        );
        // A second helper can have it after the first.
        helper.end().await;
        let program = Program::at(PRISONER).with_file(&file).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        let answer = ask(&mut helper, &Do::ReadFile { from: 0, count: 4 }).await;
        assert_eq!(answer.unwrap(), Say::Bytes(b"what".to_vec()));
    });
}

#[test]
fn each_helper_and_my_mail_have_a_place_of_their_own_in_the_file() {
    use std::io::{Read, Seek, SeekFrom};
    within(20, || async {
        let mut file = file(b"0123456789");
        file.seek(SeekFrom::Start(7)).unwrap();
        let mut helpers = Vec::new();
        for _ in 0..2 {
            let program = Program::at(PRISONER).with_file(&file).unwrap();
            helpers.push(Helper::start(program, limits()).await.unwrap());
        }
        for (from, helper) in helpers.iter_mut().enumerate() {
            let from = from as u64;
            let answer = ask(helper, &Do::ReadFile { from, count: 3 }).await;
            assert!(matches!(answer, Ok(Say::Bytes(_))));
        }
        let mut rest = String::new();
        file.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "789");
    });
}

#[test]
#[cfg(unix)]
fn a_place_that_is_not_a_full_path_is_refused_though_there_is_a_program() {
    within(20, || async {
        // A helper runs in `/`, so from there this is the right one.
        let relative = PRISONER.strip_prefix('/').unwrap();
        let error = Helper::start(Program::at(relative), limits())
            .await
            .unwrap_err();
        assert!(
            matches!(&error, Error::Start(error) if error.kind() == io::ErrorKind::InvalidInput),
            "{error:?}"
        );
    });
}

#[test]
fn a_helper_can_keep_a_secret_out_of_the_swap_space() {
    within(20, || async {
        let mut helper = prisoner().await;
        assert_eq!(
            ask(&mut helper, &Do::KeepSecret).await.unwrap(),
            Say::Number(1)
        );
    });
}

#[test]
fn without_a_file_there_is_none() {
    within(20, || async {
        let mut helper = prisoner().await;
        assert_eq!(
            ask(&mut helper, &Do::ReadFile { from: 0, count: 1 })
                .await
                .unwrap(),
            Say::Text("no file".to_owned())
        );
    });
}

/// It was deleted after it was opened. (Not on macOS, see `breakout_macos.rs`.)
#[test]
#[cfg(target_os = "linux")]
fn a_file_without_a_name_is_handed_over() {
    within(20, || async {
        let named = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(named.path(), "content").unwrap();
        let file = std::fs::File::open(named.path()).unwrap();
        drop(named);
        let program = Program::at(PRISONER).with_file(&file).unwrap();
        let mut helper = Helper::start(program, limits()).await.unwrap();
        let answer = ask(&mut helper, &Do::ReadFile { from: 0, count: 9 }).await;
        assert_eq!(answer.unwrap(), Say::Bytes(b"content".to_vec()));
    });
}

#[test]
#[cfg(target_os = "linux")]
fn only_a_plain_file_open_for_reading_is_handed_over() {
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
    let only_a_place = std::fs::File::from(
        rustix::fs::open(&path, rustix::fs::OFlags::PATH, rustix::fs::Mode::empty()).unwrap(),
    );
    for unfit in [to_write, both, a_folder, a_device, only_a_place] {
        assert!(matches!(
            Program::at(PRISONER).with_file(&unfit),
            Err(Error::UnfitFile)
        ));
    }
}

#[test]
#[cfg(unix)]
fn it_is_started_with_nothing_of_ours() {
    within(20, || async {
        // Open in this process, and not marked to be closed: any library may do that.
        let leak = std::fs::File::open("/etc/passwd").unwrap();
        let leak = rustix::io::dup(&leak).unwrap();
        assert!(
            !rustix::io::fcntl_getfd(&leak)
                .unwrap()
                .contains(rustix::io::FdFlags::CLOEXEC)
        );
        let mut helper = prisoner().await;
        let Say::Text(belongings) = ask(&mut helper, &Do::Belongings).await.unwrap() else {
            unreachable!()
        };
        // Three standard handles that lead nowhere, both ends of the channel, and the watch's copy of one. On macOS the watch
        // also has the queue it waits at.
        let (known, open) = belongings.rsplit_once(", ").unwrap();
        assert_eq!(known, "0 arguments, 0 variables");
        let open: u32 = open.strip_suffix(" open").unwrap().parse().unwrap();
        let right = if cfg!(target_os = "macos") { 7 } else { 6 };
        assert_eq!(open, right, "{belongings}");
    });
}

#[test]
fn what_a_library_prints_does_not_disturb_the_channel() {
    within(20, || async {
        let mut helper = prisoner().await;
        assert_eq!(ask(&mut helper, &Do::Print).await.unwrap(), Say::Allowed);
        number(&mut helper).await;
    });
}

#[test]
#[cfg(target_os = "linux")]
fn it_says_how_well_it_is_locked_in() {
    within(20, || async {
        let helper = prisoner().await;
        let files = helper.confinement().files;
        // As this kernel says of itself, where it can be asked: not in a Flatpak or a container.
        if let Ok(list) = std::fs::read_to_string("/sys/kernel/security/lsm") {
            assert_eq!(
                files != my_mail_confine::Files::Once,
                list.contains("landlock"),
                "{files:?}"
            );
        }
    });
}

#[test]
fn a_helper_that_is_not_there_is_an_error() {
    within(20, || async {
        let wrong = if cfg!(windows) {
            [
                r"C:\nowhere\helper.exe",
                "confine-test-prisoner.exe",
                r"C:\Windows\win.ini",
                r"C:\",
            ]
        } else {
            [
                "/nowhere/helper",
                "confine-test-prisoner",
                "/etc/passwd",
                "/",
            ]
        };
        for path in wrong {
            let error = Helper::start(Program::at(path), limits())
                .await
                .unwrap_err();
            assert!(matches!(error, Error::Start(_)), "{path}: {error:?}");
        }
        // Beside the test there is no helper, but there is a place for one.
        let program = Program::beside_this_one("my-mail-seal").unwrap();
        assert!(Helper::start(program, limits()).await.is_err());
    });
}

#[test]
fn content_that_cannot_be_read_ends_the_job() {
    within(20, || async {
        struct Bad;
        impl AsyncRead for Bad {
            fn poll_read(
                self: Pin<&mut Self>,
                _: &mut Context<'_>,
                _: &mut ReadBuf<'_>,
            ) -> Poll<io::Result<()>> {
                Poll::Ready(Err(io::ErrorKind::PermissionDenied.into()))
            }
        }
        let mut helper = prisoner().await;
        let got = all(&mut helper, &Do::Echo, Bad).await;
        assert!(
            matches!(&got.end, Err(Error::Content(error)) if error.kind() == io::ErrorKind::PermissionDenied),
            "{got:?}"
        );
        assert!(!helper.is_running());
    });
}

#[test]
fn a_job_nobody_waited_for_costs_nothing() {
    within(20, || async {
        let mut helper = prisoner().await;
        drop(helper.job::<Say, _, _>(&Do::Echo, empty()).unwrap());
        assert!(helper.is_running());
        number(&mut helper).await;
    });
}

#[test]
fn only_waiting_counts_as_time() {
    within(20, || async {
        let mut helper = prisoner_with(Limits {
            job: Duration::from_millis(500),
            ..limits()
        })
        .await;
        let mut job = helper
            .job::<Say, _, _>(&Do::Give(300_000), empty())
            .unwrap();
        let mut size = 0;
        while let Some(event) = job.next().await.unwrap() {
            if let Event::Content(piece) = event {
                size += piece.len();
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(size, 300_000);
    });
}

#[test]
#[cfg(windows)]
fn only_a_plain_file_open_for_reading_is_handed_over_here_too() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("file");
    let to_write = std::fs::File::create(&path).unwrap();
    let options = || {
        let mut options = std::fs::File::options();
        options.read(true);
        options
    };
    let both = options().write(true).open(&path).unwrap();
    let to_add = std::fs::File::options().append(true).open(&path).unwrap();
    // FILE_FLAG_BACKUP_SEMANTICS is what opens a folder.
    let a_folder = options().custom_flags(0x0200_0000).open(folder.path());
    let a_device = options().open("NUL").unwrap();
    // To read, and to delete it when it is closed.
    let to_delete = options().access_mode(0x0001 | 0x0001_0000).open(&path);
    for unfit in [
        to_write,
        both,
        to_add,
        a_folder.unwrap(),
        a_device,
        to_delete.unwrap(),
    ] {
        let result = Program::at(PRISONER).with_file(&unfit);
        assert!(
            matches!(result, Err(Error::UnfitFile)),
            "{unfit:?}: {result:?}"
        );
    }
    assert!(
        Program::at(PRISONER)
            .with_file(&options().open(&path).unwrap())
            .is_ok()
    );
}

#[test]
#[cfg(windows)]
#[allow(unsafe_code)]
fn it_is_started_with_nothing_of_ours_here_either() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    within(20, || async {
        // Open in this process alone, and marked to be given to every other: any library may do that.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("leak");
        let alone = || {
            let mut options = std::fs::File::options();
            options.write(true).create(true).share_mode(0);
            options.open(&path)
        };
        let leak = alone().unwrap();
        // SAFETY: an open handle of ours.
        let marked = unsafe {
            SetHandleInformation(
                leak.as_raw_handle(),
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            )
        };
        assert_ne!(marked, 0);
        let mut helper = prisoner().await;
        drop(leak);
        alone().expect("the helper has it open");

        let Say::Text(belongings) = ask(&mut helper, &Do::Belongings).await.unwrap() else {
            unreachable!()
        };
        // What Windows adds by itself depends on its version, so only ours are counted: both ends of the channel.
        let (known, open) = belongings.rsplit_once(", ").unwrap();
        assert!(known.starts_with("0 arguments, "), "{belongings}");
        assert_eq!(open, "2 open", "{belongings}");
    });
}
