//! Files somebody made to do harm, limits, changes, and what happens after a restart.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::fmt::Write as _;
use std::fs::{File, FileTimes};
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::{Seen, everything, look, open, options, put, read};
use my_mail_import::{Entry, OpenError, Options, ReadError, Record, Source, Step, What};
use proptest::prelude::*;

const LINE: &str = "From mara@example.com Mon Mar  3 10:12:00 2014\n";

fn mails(count: usize) -> String {
    (0..count).fold(String::new(), |mut all, index| {
        let _ = write!(
            all,
            "{LINE}Subject: {index}\nMessage-ID: <{index}@example.com>\n\ntext {index}\n\n"
        );
        all
    })
}

async fn refused(places: &[PathBuf]) -> OpenError {
    Source::open(places.to_vec(), options()).await.unwrap_err()
}

async fn failed(source: &mut Source, entry: &Entry) -> ReadError {
    let out = tempfile::tempfile().unwrap();
    source.read(entry.key, &out).await.unwrap_err()
}

#[tokio::test]
async fn files_that_are_no_mail() {
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        ("a.pdf", &b"%PDF-1.7\nSubject: x\n"[..]),
        ("a.txt", b"From today on\nnothing is as it was\n"),
        ("a2.txt", b"From today on"),
        ("b.txt", b"title: x\n\ntext"),
        ("c.eml", b""),
        ("d.eml", b"\xff\xfeS\0u\0b\0j\0"),
        ("e.eml", b"\n\nSubject: x\n\n"),
        ("f.eml", b"\n\n!BDN"),
        ("g.pst", b"not one"),
    ] {
        let path = put(folder.path(), name, bytes);
        assert!(
            matches!(refused(&[path]).await, OpenError::Unknown),
            "{name}"
        );
    }
    let path = put(folder.path(), "h.mbox", vec![b'\n'; 1_100_000]);
    assert!(matches!(refused(&[path]).await, OpenError::Unknown));
    assert!(matches!(refused(&[]).await, OpenError::Unknown));
    let gone = refused(&[folder.path().join("gone")]).await;
    assert!(matches!(gone, OpenError::Missing));
    // One that is fine does not help one that is not.
    let fine = put(folder.path(), "i.mbox", mails(1));
    let wrong = folder.path().join("a.pdf");
    assert!(matches!(refused(&[fine, wrong]).await, OpenError::Unknown));
}

#[tokio::test]
async fn what_is_packed_is_told_apart() {
    let folder = tempfile::tempdir().unwrap();
    let mut tar = vec![0; 512];
    tar[..5].copy_from_slice(b"a.eml");
    tar[257..262].copy_from_slice(b"ustar");
    for (name, bytes) in [
        ("takeout.zip", &b"PK\x03\x04\x14\0\0\0"[..]),
        ("empty.zip", b"PK\x05\x06\0\0"),
        ("spanned.zip", b"PK\x07\x08\0\0"),
        ("takeout.tgz", b"\x1f\x8b\x08\0"),
        ("a.7z", b"7z\xbc\xaf\x27\x1c\0"),
        ("a.rar", b"Rar!\x1a\x07\x01\0"),
        ("a.bz2", b"BZh91AY"),
        ("a.xz", b"\xfd7zXZ\0\0"),
        ("a.zst", b"\x28\xb5\x2f\xfd\0"),
        ("a.tar", &tar),
        // The name decides nothing.
        ("a.mbox", b"PK\x03\x04\x14\0\0\0"),
    ] {
        let path = put(folder.path(), name, bytes);
        assert!(
            matches!(refused(&[path]).await, OpenError::Packed),
            "{name}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn links_and_strange_things_in_a_folder_are_left_out() {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let folder = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let secret = put(outside.path(), "secret.mbox", mails(1));
    let root = folder.path().join("saved");
    put(&root, "Inbox", mails(1));
    symlink(&secret, root.join("Private")).unwrap();
    symlink(outside.path(), root.join("Home")).unwrap();
    symlink(&root, root.join("Circle")).unwrap();
    // Nobody writes into it: opening it would wait for ever.
    let pipe = root.join("Pipe");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let locked = put(&root, "Locked", mails(1));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o0)).unwrap();
    let closed = root.join("Closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o0)).unwrap();
    // From a time before UTF-8. A Mac's disk takes no such name.
    let name: &[u8] = if cfg!(target_os = "macos") {
        "Büro".as_bytes()
    } else {
        b"B\xfcro"
    };
    let old = root.join(std::ffi::OsStr::from_bytes(name));
    std::fs::write(&old, mails(1)).unwrap();
    put(&root, "archive.pst", b"!BDN");

    let mut source = open(&[&root]).await;
    let seen = look(&mut source).await;
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        seen.folders(),
        [("Büro".to_owned(), 1), ("Inbox".to_owned(), 1)]
    );
    let mut left_out = seen.left_out();
    left_out.sort_by_key(|(_, _, name)| name.clone());
    assert_eq!(
        left_out,
        [
            (What::Links, Some(1), "Circle".to_owned()),
            (What::Unreadable, Some(1), "Closed".to_owned()),
            (What::Links, Some(1), "Home".to_owned()),
            (What::Unreadable, Some(1), "Locked".to_owned()),
            (What::Files, Some(1), "Pipe".to_owned()),
            (What::Links, Some(1), "Private".to_owned()),
            (What::Outlook, Some(1), "archive.pst".to_owned()),
        ]
    );
    // The name that is no text is found again after a restart.
    let record = stored(&seen);
    let mut source = Source::resume(record.clone(), options()).await.unwrap();
    for entry in &seen.entries {
        read(&mut source, entry).await;
    }
    // What was a file is a link now.
    std::fs::remove_file(root.join("Inbox")).unwrap();
    symlink(&secret, root.join("Inbox")).unwrap();
    let error = Source::resume(record, options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Read(_)), "{error:?}");
    // The one the person chose may be a link.
    let mut source = open(&[&root.join("Private")]).await;
    assert_eq!(look(&mut source).await.entries.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn what_became_a_link_or_a_pipe_after_the_look_is_not_read() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("saved");
    put(&root, "Rome/Inbox", mails(1));
    let (_, seen) = looked(&root).await;
    let record = stored(&seen);
    // The folder on the way to the file, with the same file behind it.
    std::fs::rename(root.join("Rome"), folder.path().join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(folder.path().join("elsewhere"), root.join("Rome")).unwrap();
    let error = Source::resume(record.clone(), options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Read(_)), "{error:?}");
    std::fs::remove_file(root.join("Rome")).unwrap();
    std::fs::create_dir(root.join("Rome")).unwrap();
    let pipe = root.join("Rome/Inbox");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let resumed = tokio::time::timeout(Duration::from_secs(5), Source::resume(record, options()));
    let Ok(resumed) = resumed.await else {
        // Lets go of who waits for the other end.
        File::options().read(true).write(true).open(&pipe).unwrap();
        panic!("it waits for the pipe");
    };
    assert!(matches!(resumed, Err(OpenError::Read(_))));
}

#[tokio::test]
async fn a_folder_of_nothing_and_a_very_deep_one() {
    let folder = tempfile::tempdir().unwrap();
    let mut source = open(&[folder.path()]).await;
    let seen = look(&mut source).await;
    assert!(seen.folders().is_empty() && seen.entries.is_empty());
    let deep = ["d"; 64].join("/");
    put(folder.path(), &format!("{deep}/Inbox"), mails(1));
    put(folder.path(), &format!("{deep}/e/Inbox"), mails(1));
    let mut source = open(&[folder.path()]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 1);
    // The file of the deepest folder is in that folder itself then.
    assert_eq!(
        seen.left_out(),
        [
            (What::Rest, None, "e".to_owned()),
            (What::Folders, Some(1), String::new()),
        ]
    );
}

/// The record as it comes out of the database.
fn stored(seen: &Seen) -> Record {
    let record = seen.record.clone();
    assert!(!format!("{record:?}").contains("Inbox"));
    let text = serde_json::to_string(&record).unwrap();
    let back = serde_json::from_str::<Record>(&text).unwrap();
    assert_eq!(back, record);
    back
}

async fn looked(path: &Path) -> (Source, Seen) {
    let mut source = open(&[path]).await;
    let seen = look(&mut source).await;
    (source, seen)
}

#[tokio::test]
async fn it_goes_on_after_a_restart_with_the_same_file_only() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "Inbox", mails(100));
    let (mut source, seen) = looked(&path).await;
    let record = stored(&seen);
    let expected = read(&mut source, &seen.entries[60]).await;
    drop(source);

    let mut again = Source::resume(record.clone(), options()).await.unwrap();
    let key = seen.entries[60].key.to_string().parse().unwrap();
    let entry = Entry {
        key,
        ..seen.entries[60].clone()
    };
    assert_eq!(read(&mut again, &entry).await, expected);

    // Touched, but not changed. Whoever reads it goes on; in another run nobody knows what was written meanwhile.
    let file = File::options().write(true).open(&path).unwrap();
    let times = FileTimes::new().set_modified(SystemTime::now() - Duration::from_hours(5));
    file.set_times(times).unwrap();
    assert_eq!(read(&mut again, &entry).await.2, expected.2);
    let error = Source::resume(record.clone(), options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Changed));

    // Moved, and chosen again.
    let moved = folder.path().join("moved");
    std::fs::rename(&path, &moved).unwrap();
    let error = Source::resume(record.clone(), options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Missing));
    let record = record.moved_to(std::slice::from_ref(&moved));
    assert_eq!(record.places(), std::slice::from_ref(&moved));
    Source::resume(record.clone(), options()).await.unwrap();
    // From now on the time of the copy counts.
    let noted = record.clone().with_times();
    Source::resume(noted.clone(), options()).await.unwrap();
    let file = File::options().write(true).open(&moved).unwrap();
    file.set_modified(SystemTime::now()).unwrap();
    Source::resume(record.clone(), options()).await.unwrap();
    let error = Source::resume(noted, options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Changed));

    // One more message came.
    let mut file = File::options().append(true).open(&moved).unwrap();
    file.write_all(mails(1).as_bytes()).unwrap();
    let error = Source::resume(record, options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Changed));
    // The one that is still open notices it too, for every message.
    let error = failed(&mut again, &entry).await;
    assert!(matches!(error, ReadError::Source(OpenError::Changed)));
    assert!(!error.is_about_message());
    let error = failed(&mut again, &entry).await;
    assert!(matches!(error, ReadError::Source(OpenError::Missing)));
}

#[tokio::test]
async fn a_place_where_no_message_begins_is_a_changed_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "Inbox", mails(60_000));
    let (_, seen) = looked(&path).await;
    let record = stored(&seen);
    let metadata = std::fs::metadata(&path).unwrap();
    let between = metadata.len() - (2 << 20);
    assert!(between > 2 << 20);
    // In the middle, where the checksum does not reach; and the time says nothing.
    let is_unseen = |at: u64| {
        let within = at.saturating_sub(1 << 20) % (between / 16);
        within > 64 << 10 && within + 4 < between / 16
    };
    let mut middle = seen.entries[30_000..].iter();
    let entry = middle.find(|entry| is_unseen(entry.key.at)).unwrap();
    let mut file = File::options().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(entry.key.at)).unwrap();
    file.write_all(b"xxxx").unwrap();
    file.set_modified(metadata.modified().unwrap()).unwrap();
    let mut source = Source::resume(record, options()).await.unwrap();
    let error = failed(&mut source, entry).await;
    assert!(matches!(error, ReadError::Source(OpenError::Changed)));
    let mut unknown = entry.clone();
    unknown.key.file = 7;
    assert!(matches!(
        failed(&mut source, &unknown).await,
        ReadError::Damaged
    ));
    read(&mut source, &seen.entries[29_000]).await;
}

#[tokio::test]
async fn with_many_files_a_change_is_noticed_when_it_matters() {
    let folder = tempfile::tempdir().unwrap();
    for index in 0..150 {
        put(
            folder.path(),
            &format!("{index:03}.eml"),
            format!("Subject: {index}\n\n"),
        );
    }
    let (_, seen) = looked(folder.path()).await;
    assert_eq!(seen.entries.len(), 150);
    let record = stored(&seen);
    put(folder.path(), "007.eml", "Subject: other\n\n");
    std::fs::remove_file(folder.path().join("008.eml")).unwrap();
    let mut source = Source::resume(record, options()).await.unwrap();
    read(&mut source, &seen.entries[6]).await;
    let error = failed(&mut source, &seen.entries[7]).await;
    assert!(matches!(error, ReadError::Source(OpenError::Changed)));
    let error = failed(&mut source, &seen.entries[8]).await;
    assert!(matches!(error, ReadError::Source(OpenError::Missing)));
    read(&mut source, &seen.entries[9]).await;
}

#[tokio::test]
async fn a_record_leads_nowhere_else() {
    let folder = tempfile::tempdir().unwrap();
    put(folder.path(), "saved/Inbox", mails(1));
    put(folder.path(), "Other", mails(1));
    let (_, seen) = looked(&folder.path().join("saved")).await;
    let text = serde_json::to_string(&stored(&seen)).unwrap();
    for wrong in ["../Other", "/etc/passwd", "./../Other"] {
        let changed = text.replace("\"Inbox\"", &format!("\"{wrong}\""));
        assert_ne!(changed, text);
        let record = serde_json::from_str::<Record>(&changed).unwrap();
        let error = Source::resume(record, options()).await.unwrap_err();
        assert!(matches!(error, OpenError::Read(_)), "{wrong}: {error:?}");
    }
    let record = stored(&seen).moved_to(&[]);
    let error = Source::resume(record, options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Missing));
}

#[tokio::test]
async fn limits_and_a_place_to_write_that_is_none() {
    let folder = tempfile::tempdir().unwrap();
    let long = format!(
        "{LINE}Subject: long\n\n{}\n\n{}",
        "x".repeat(5000),
        mails(1)
    );
    let path = put(folder.path(), "Inbox", &long);
    let one = put(
        folder.path(),
        "one.eml",
        format!("Subject: x\n\n{}", "x".repeat(5000)),
    );
    for place in [&path, &one] {
        let options = Options {
            message: 1000,
            ..options()
        };
        let mut source = Source::open(vec![place.clone()], options).await.unwrap();
        let seen = look(&mut source).await;
        let error = failed(&mut source, &seen.entries[0]).await;
        assert!(matches!(error, ReadError::TooLarge));
        if let Some(next) = seen.entries.get(1) {
            read(&mut source, next).await;
        }
    }
    // Exactly as much as is allowed.
    let options = Options {
        message: 5014,
        ..options()
    };
    let mut source = Source::open(vec![one], options).await.unwrap();
    let seen = look(&mut source).await;
    read(&mut source, &seen.entries[0]).await;

    let (mut source, seen) = looked(&path).await;
    let read_only = File::open(&path).unwrap();
    let error = source.read(seen.entries[0].key, &read_only).await;
    assert!(matches!(error, Err(ReadError::Output(_))));
    read(&mut source, &seen.entries[0]).await;
    // A disk that is full.
    #[cfg(target_os = "linux")]
    {
        let full = File::options().write(true).open("/dev/full").unwrap();
        let error = source.read(seen.entries[0].key, &full).await;
        assert!(matches!(error, Err(ReadError::Output(_))), "{error:?}");
    }
}

#[tokio::test]
async fn nothing_is_written_into_the_source() {
    let folder = tempfile::tempdir().unwrap();
    put(folder.path(), "Inbox", mails(20));
    put(folder.path(), "Inbox.sbd/Rome.mbox", mails(3));
    put(folder.path(), "one.eml", "Subject: x\n\n");
    let before = everything(folder.path());
    let (mut source, seen) = looked(folder.path()).await;
    for entry in &seen.entries {
        read(&mut source, entry).await;
    }
    Source::resume(stored(&seen), options()).await.unwrap();
    assert_eq!(everything(folder.path()), before);
}

#[tokio::test]
async fn a_look_can_be_stopped_and_begun_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "Inbox", mails(200_000));
    let mut source = open(&[&path]).await;
    let mut going = source.look();
    assert!(matches!(going.next().await, Ok(Step::Found(_))));
    drop(going);
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 200_000);
    // The source can be used at once after a call that was dropped.
    let out = tempfile::tempfile().unwrap();
    let call = source.read(seen.entries[0].key, &out);
    let _ = tokio::time::timeout(Duration::ZERO, call).await;
    read(&mut source, &seen.entries[1]).await;
}

#[tokio::test]
async fn a_file_that_grows_during_the_look() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "Inbox", mails(200_000));
    let mut source = open(&[&path]).await;
    let mut going = source.look();
    assert!(matches!(going.next().await, Ok(Step::Found(_))));
    let mut file = File::options().append(true).open(&path).unwrap();
    file.write_all(mails(1).as_bytes()).unwrap();
    let error = loop {
        match going.next().await {
            Ok(Step::Found(_)) => {}
            Ok(Step::End(_)) => panic!("nobody noticed"),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, OpenError::Changed));
    assert!(matches!(going.next().await, Err(OpenError::Over)));
}

fn run<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(work)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]

    /// What goes into an mbox file comes out of it, message by message.
    #[test]
    fn every_message_comes_back(texts in proptest::collection::vec("(Subject: [a-z]{0,9}\r\n)?(X: 1\r\n)\r\n((>?From [a-z0-9: ]{0,30}|[a-zé]{0,20}|)\r\n){0,6}", 1..12)) {
        let mut writer = my_mail_mime::MboxWriter::new(Vec::new());
        for text in &texts {
            let date = my_mail_model::Timestamp::from_unix_millis(common::DAY);
            writer.write_message(None, date, &mut text.as_bytes()).unwrap();
        }
        let bytes = writer.finish().unwrap();
        run(async {
            let folder = tempfile::tempdir().unwrap();
            let path = put(folder.path(), "a.mbox", bytes);
            let (mut source, seen) = looked(&path).await;
            assert_eq!(seen.entries.len(), texts.len());
            for (entry, text) in seen.entries.iter().zip(&texts).rev() {
                let (_, _, read) = read(&mut source, entry).await;
                assert_eq!(&String::from_utf8(read).unwrap(), text);
            }
        });
    }

    /// Whatever a file holds: every message that was found can be read, with the date that was told.
    #[test]
    fn what_is_found_can_be_read(lines in proptest::collection::vec(prop_oneof![
        Just("From a@b Mon Mar  3 10:12:00 2014".to_owned()),
        Just("From - Mon Mar  3 10:12:00 2014".to_owned()),
        Just("From nobody".to_owned()),
        Just("X-Mozilla-Status: 0009".to_owned()),
        Just("X-Gmail-Labels: a/b/,\"c".to_owned()),
        Just("Date: Mon, 3 Mar 2014 09:00:00 +0000".to_owned()),
        Just(String::new()),
        (0..200_u32).prop_map(|length| format!("Content-Length: {length}")),
        "[ -~]{0,20}",
    ], 0..40), ends in proptest::collection::vec(prop_oneof![Just("\n"), Just("\r\n")], 40)) {
        let pieces = lines.iter().zip(&ends).flat_map(|(line, end)| [line.as_str(), end]);
        let body = pieces.collect::<String>();
        let text = format!("{LINE}Subject: x\n{body}");
        run(async {
            let folder = tempfile::tempdir().unwrap();
            let path = put(folder.path(), "a.mbox", &text);
            let (mut source, seen) = looked(&path).await;
            let deleted = seen.losses.account.left_out;
            let begins = text.lines().filter(|line| line.starts_with("From ") && line.ends_with("2014"));
            assert!(seen.entries.len() as u64 + deleted <= 1 + begins.count() as u64);
            let mut last = None;
            for entry in &seen.entries {
                assert!(last < Some(entry.key));
                last = Some(entry.key);
                let (message, losses, _) = read(&mut source, entry).await;
                assert_eq!(entry.date.is_none(), !losses.is_empty() && losses[0].what == my_mail_import::Why::Date);
                assert!(entry.date.is_none_or(|date| date == message.date));
            }
        });
    }
}
