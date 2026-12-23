//! What the programs save, written by hand.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::{DAY, look, open, options, put, read};
use my_mail_import::{
    Aside, FolderId, Labels, Means, OpenError, Options, Role, Sign, Source, State, What, Why,
};
use my_mail_model::Timestamp;

#[allow(clippy::unnecessary_wraps)] // As an entry has it.
fn date(millis: i64) -> Option<Timestamp> {
    Some(Timestamp::from_unix_millis(millis))
}

#[tokio::test]
async fn an_mbox_file_of_every_kind() {
    let folder = tempfile::tempdir().unwrap();
    // The first is mboxrd, the second mboxcl2, the last has no line end.
    let text = "\n\nFrom mara@example.com Mon Mar  3 10:12:00 2014\nSubject: one\n\n>From here\n>>From there\n\n\
        From alex@example.org Tue Mar  4 10:12:00 2014\nSubject: two\nContent-Length: 48\n\n\
        From here\nFrom mara Mon Mar 3 1999 is not one\nend\n\n\
        From x@example.org Wed Mar  5 10:12:00 2014\nSubject: three\n\nlast";
    let path = put(folder.path(), "rowing-club.mbox", text);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.folders(), [(String::new(), 3)]);
    assert_eq!((seen.done, seen.of), (text.len() as u64, text.len() as u64));
    let day = 24 * 60 * 60 * 1000;
    let dates = seen.entries.iter().map(|entry| entry.date);
    assert!(dates.eq([date(DAY), date(DAY + day), date(DAY + 2 * day)]));
    let starts = seen
        .entries
        .iter()
        .map(|entry| &text[usize::try_from(entry.key.at).unwrap()..][..8]);
    assert!(starts.eq(["From mar", "From ale", "From x@e"]));

    // In any order, and as often as one likes.
    for (index, expected) in [
        (2, "Subject: three\r\n\r\nlast"),
        (0, "Subject: one\r\n\r\nFrom here\r\n>From there\r\n"),
        (
            1,
            "Subject: two\r\nContent-Length: 48\r\n\r\nFrom here\r\nFrom mara Mon Mar 3 1999 is not one\r\nend\r\n",
        ),
        (2, "Subject: three\r\n\r\nlast"),
    ] {
        let (message, losses, bytes) = read(&mut source, &seen.entries[index]).await;
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
        assert_eq!(Some(message.date), seen.entries[index].date);
        assert_eq!(losses.first(), None);
        assert_eq!(message.number, None);
    }
}

#[tokio::test]
async fn thunderbird() {
    let folder = tempfile::tempdir().unwrap();
    let saved = |status: &str, subject: &str, more: &str| {
        // The line says when the message was put there.
        format!(
            "From - Sat Dec 12 08:00:00 2020\r\nX-Mozilla-Status: {status}\r\nX-Mozilla-Status2: 00000000\r\n\
             X-Mozilla-Keys:                 \r\nSubject: {subject}\r\n{more}\r\ntext\r\n\r\n"
        )
    };
    let came = "Received: by mx; Mon, 3 Mar 2014 10:12:00 +0000\r\nDate: Mon, 3 Mar 2014 09:00:00 +0000\r\n";
    let inbox = [
        saved("0001", "one", came),
        saved("0009", "gone", came),
        saved("0006", "two", "Date: Mon, 3 Mar 2014 10:12:00 +0000\r\n"),
        saved("0000", "three", ""),
    ]
    .concat();
    let root = folder.path();
    put(root, "Local Folders/Inbox", inbox);
    put(root, "Local Folders/Inbox.msf", "index");
    put(
        root,
        "Local Folders/Inbox.sbd/Rome",
        saved("0001", "four", came),
    );
    put(root, "Local Folders/Inbox.sbd/Rome.msf", "");
    put(root, "Local Folders/Trash", "");
    put(root, "Local Folders/Trash.msf", "");
    put(root, "Local Folders/Archives.msf", "");
    put(
        root,
        "Local Folders/Archives.sbd/2014",
        saved("0001", "five", came),
    );
    put(root, "Local Folders/Junk", saved("0001", "six", came));
    put(root, "Local Folders/msgFilterRules.dat", "rules");
    put(
        root,
        "Local Folders/notes",
        "From today on nothing is as it was",
    );
    put(root, "Local Folders/empty", "");
    let mut source = open(&[root]).await;
    let seen = look(&mut source).await;
    let expected = [
        ("Local Folders", 0),
        ("Local Folders|Inbox", 3),
        ("Local Folders|Junk", 1),
        ("Local Folders|Trash", 0),
        ("Local Folders|Archives", 0),
        ("Local Folders|Archives|2014", 1),
        ("Local Folders|Inbox|Rome", 1),
    ];
    assert_eq!(
        seen.folders(),
        expected.map(|(name, count)| (name.to_owned(), count))
    );
    let roles = seen
        .overview
        .folders()
        .iter()
        .filter_map(|folder| folder.role);
    assert!(roles.eq([Role::Junk, Role::Deleted]));
    assert_eq!(
        seen.left_out(),
        [
            (
                What::Aside(Aside::Index),
                Some(1),
                "Archives.msf".to_owned()
            ),
            (What::Deleted, Some(1), String::new()),
            (What::Aside(Aside::Index), Some(1), "Inbox.msf".to_owned()),
            (What::Aside(Aside::Index), Some(1), "Trash.msf".to_owned()),
            (What::Files, Some(1), "empty".to_owned()),
            (
                What::Aside(Aside::Settings),
                Some(1),
                "msgFilterRules.dat".to_owned()
            ),
            (What::Files, Some(1), "notes".to_owned()),
            (What::Aside(Aside::Index), Some(1), "Rome.msf".to_owned()),
        ]
    );

    let put_there = Timestamp::from_unix_millis(1_607_760_000_000);
    let dates = seen.entries[..3].iter().map(|entry| entry.date);
    assert!(dates.eq([date(DAY), date(DAY), Some(put_there)]));
    let (message, _, bytes) = read(&mut source, &seen.entries[1]).await;
    assert_eq!(
        message.state,
        State {
            is_read: false,
            is_flagged: true,
            is_answered: true,
            is_draft: false
        }
    );
    // The program's own fields stay: nothing is changed.
    assert!(bytes.starts_with(b"X-Mozilla-Status: 0006\r\n") && bytes.ends_with(b"text\r\n"));
}

#[tokio::test]
async fn google_takeout() {
    let folder = tempfile::tempdir().unwrap();
    let mail = |labels: &str| {
        format!(
            "From 1482949488932441110@xxx Mon Mar 03 10:12:00 +0000 2014\r\nX-GM-THRID: 14\r\n\
             X-Gmail-Labels: {labels}\r\nMessage-ID: <a@example.com>\r\nDate: Sun, 2 Mar 2014 10:12:00 +0000\r\n\r\ntext\r\n\r\n"
        )
    };
    let text = [
        mail("Inbox,Opened"),
        mail("Important,Opened,Work/Travel,Inbox"),
        mail("Work/Travel,Trash"),
        mail("Archived,Opened,Category Updates"),
        mail("=?UTF-8?Q?B=C3=BCro,Unread?="),
        mail("Spam,Unread"),
        mail("/,Opened"),
    ]
    .concat();
    let name = "Takeout/Mail/All mail Including Spam and Trash.mbox";
    let path = put(folder.path(), name, text);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    let expected = [
        ("", 2),
        ("Inbox", 1),
        ("Work", 0),
        ("Work|Travel", 1),
        ("Trash", 1),
        ("Büro", 1),
        ("Spam", 1),
    ];
    assert_eq!(
        seen.folders(),
        expected.map(|(name, count)| (name.to_owned(), count))
    );
    let roles = seen.overview.folders().iter().map(|folder| folder.role);
    assert!(roles.eq([
        None,
        None,
        None,
        None,
        Some(Role::Deleted),
        None,
        Some(Role::Junk)
    ]));
    assert!(seen.entries.iter().all(|entry| entry.date == date(DAY)));
    let (message, _, _) = read(&mut source, &seen.entries[1]).await;
    assert_eq!(
        message.labels,
        ["Important", "Opened", "Work/Travel", "Inbox"]
    );
    assert_eq!(message.number.unwrap().as_str(), "<a@example.com>");
    assert!(message.state.is_read);
    assert_eq!(seen.losses.question, None);
}

#[tokio::test]
async fn google_takeout_in_another_language() {
    let folder = tempfile::tempdir().unwrap();
    let mail = |labels: &str| {
        format!(
            "From 1@xxx Mon Mar 03 10:12:00 +0000 2014\r\nX-GM-THRID: 14\r\nX-Gmail-Labels: {labels}\r\n\
             Message-ID: <a@example.com>\r\n\r\ntext\r\n\r\n"
        )
    };
    let text = [
        mail("=?UTF-8?Q?=E3=82=B4=E3=83=9F=E7=AE=B1/=E5=8F=A4?="),
        mail("=?UTF-8?Q?=E3=82=B4=E3=83=9F=E7=AE=B1,=E6=9C=AA=E8=AA=AD?="),
    ];
    let path = put(folder.path(), "all.mbox", text.concat());
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    let question = seen.losses.question.as_ref().unwrap();
    assert!(question.are_all);
    let labels = question.labels.iter().map(|asked| asked.label.as_str());
    assert_eq!(labels.collect::<Vec<_>>(), ["ゴミ箱", "ゴミ箱/古", "未読"]);
    assert!(
        seen.overview
            .folders()
            .iter()
            .all(|folder| folder.role.is_none())
    );
    let (message, _, _) = read(&mut source, &seen.entries[1]).await;
    assert!(message.state.is_read);

    // The person says what they are.
    let mut answers = Labels::default();
    answers.insert("ゴミ箱".to_owned(), Means::Deleted);
    answers.insert("ゴミ箱/古".to_owned(), Means::Folder);
    answers.insert("未読".to_owned(), Means::Unread);
    let options = Options {
        labels: answers,
        ..options()
    };
    let mut source = Source::open(vec![path], options.clone()).await.unwrap();
    let seen = look(&mut source).await;
    assert_eq!(seen.losses.question, None);
    let roles = seen.overview.folders().iter().map(|folder| folder.role);
    assert!(roles.eq([None, Some(Role::Deleted), None]));
    let record = seen.record.clone();
    // Whoever goes on need not know the answers any more, not even after they were stored.
    let record = serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    let mut source = Source::resume(record, common::options()).await.unwrap();
    let (message, _, _) = read(&mut source, &seen.entries[1]).await;
    assert!(!message.state.is_read);
}

#[tokio::test]
async fn apple_mail() {
    let folder = tempfile::tempdir().unwrap();
    let mail = "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: one\n\ntext\n\n";
    let root = folder.path();
    put(root, "Work.mbox/mbox", mail);
    put(root, "Work.mbox/table_of_contents", "x");
    put(root, "Work/Rome.mbox/mbox", mail.repeat(2));
    put(root, "Sent Messages.mbox/mbox", mail);
    let mut source = open(&[root]).await;
    let seen = look(&mut source).await;
    let expected = [("Sent Messages", 1), ("Work", 1), ("Work|Rome", 2)];
    let mut folders = seen.folders();
    folders.sort();
    assert_eq!(
        folders,
        expected.map(|(name, count)| (name.to_owned(), count))
    );
    assert_eq!(
        seen.left_out(),
        [(
            What::Aside(Aside::Index),
            Some(1),
            "table_of_contents".to_owned()
        )]
    );
    // One of them alone, chosen as the folder it is.
    let mut source = open(&[&root.join("Work.mbox")]).await;
    assert_eq!(look(&mut source).await.folders(), [(String::new(), 1)]);
}

#[tokio::test]
async fn single_messages() {
    let folder = tempfile::tempdir().unwrap();
    let marked = put(
        folder.path(),
        "offer-2014.eml",
        "\u{feff}Subject: one\nDate: Mon, 3 Mar 2014 10:12:00 +0000\n\nbare\rline\n",
    );
    let undated = put(folder.path(), "b.eml", "Subject: two\r\n\r\nFrom here\r\n");
    let lined = put(
        folder.path(),
        "c.EML",
        "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: three\n\ntext\n",
    );
    let mut source = open(&[&marked, &undated, &lined]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.folders(), [(String::new(), 3)]);
    let dates = seen.entries.iter().map(|entry| entry.date);
    assert!(dates.eq([date(DAY), None, date(DAY)]));
    let (_, losses, bytes) = read(&mut source, &seen.entries[0]).await;
    // The mark belongs to the file, not to the message.
    assert_eq!(
        bytes,
        b"Subject: one\r\nDate: Mon, 3 Mar 2014 10:12:00 +0000\r\n\r\nbare\rline\r\n"
    );
    assert_eq!(losses.first(), None);
    let (message, losses, bytes) = read(&mut source, &seen.entries[1]).await;
    assert_eq!(bytes, b"Subject: two\r\n\r\nFrom here\r\n");
    // It gets the date of its file, and that is a loss.
    let changed = std::fs::metadata(&undated).unwrap().modified().unwrap();
    assert_eq!(message.date, Timestamp::from(changed));
    assert_eq!(losses[0].what, Why::Date);
    let (_, _, bytes) = read(&mut source, &seen.entries[2]).await;
    assert_eq!(bytes, b"Subject: three\r\n\r\ntext\r\n");

    // A folder of them is a folder.
    let mut source = open(&[folder.path()]).await;
    assert_eq!(look(&mut source).await.folders(), [(String::new(), 3)]);
}

#[tokio::test]
async fn several_things_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let mail = "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: one\n\ntext\n\n";
    let first = put(folder.path(), "a/Work.mbox", mail);
    let second = put(folder.path(), "b/work.mbox", mail);
    let third = put(folder.path(), "c/Work.mbox", mail);
    let fourth = put(folder.path(), "d/one.eml", "Subject: x\n\n");
    put(folder.path(), "e/Rome/Inbox", mail);
    let fifth = folder.path().join("e");
    let mut source = open(&[&first, &second, &third, &fourth, &fifth]).await;
    let seen = look(&mut source).await;
    let expected = [
        ("Work", 1),
        ("work (2)", 1),
        ("Work (3)", 1),
        ("", 1),
        ("e", 0),
        ("e|Rome", 0),
        ("e|Rome|Inbox", 1),
    ];
    assert_eq!(
        seen.folders(),
        expected.map(|(name, count)| (name.to_owned(), count))
    );
    for entry in &seen.entries {
        read(&mut source, entry).await;
    }
}

#[tokio::test]
async fn an_end_that_is_not_certain_is_named() {
    let folder = tempfile::tempdir().unwrap();
    // By its length the first one holds the second.
    let second = "From alex@example.org Mon Mar  3 10:12:00 2014\nSubject: two\n\ntext\n";
    let text = format!(
        "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: one\nContent-Length: {}\n\ntext\n\n{second}",
        6 + second.len()
    );
    let path = put(folder.path(), "a.mbox", text);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 2);
    let (_, losses, _) = read(&mut source, &seen.entries[0]).await;
    assert_eq!(losses[0].what, Why::End);
    let (_, losses, _) = read(&mut source, &seen.entries[1]).await;
    assert_eq!(losses.first(), None);
}

#[tokio::test]
async fn a_line_from_the_beginning_of_time_says_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let text = "From mara@example.com Thu Jan  1 00:00:00 1970\nDate: Mon, 3 Mar 2014 10:12:00 +0000\n\ntext\n";
    let path = put(folder.path(), "a.mbox", text);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries[0].date, date(DAY));
}

#[tokio::test]
async fn an_empty_mailbox_is_one() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "a.mbox", "");
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.folders(), [(String::new(), 0)]);
    assert_eq!(seen.overview.folders()[0].id, FolderId::TOP);
}

const MAIL: &str = "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: one\n\ntext\n\n";

#[tokio::test]
async fn a_mailbox_is_one_whatever_its_name_is() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    for name in [
        "example.com.html",
        "old.dat",
        ".Archive",
        "site.ini.sbd/Rome",
        ".Sent/cur/1",
    ] {
        put(root, name, MAIL);
    }
    // These are what the names say.
    put(root, "filterlog.html", "<html>");
    put(root, "popstate.dat", "# POP3 State File");
    put(root, ".parentlock", "");
    put(root, "X.mozmsgs/1.wdseml", "Subject: one\n\ntext\n");
    put(root, "X.mozmsgs/2.eml", "Subject: two\n\ntext\n");
    put(root, "photo.jpg", b"\xff\xd8");
    let seen = look(&mut open(&[root]).await).await;
    assert_eq!(seen.entries.len(), 6);
    assert_eq!(
        files(&seen),
        [
            (
                What::Aside(Aside::SearchCopy),
                "1.wdseml".to_owned(),
                Some(19)
            ),
            (
                What::Aside(Aside::Hidden),
                ".parentlock".to_owned(),
                Some(0)
            ),
            (
                What::Aside(Aside::Settings),
                "filterlog.html".to_owned(),
                Some(6)
            ),
            (What::Files, "photo.jpg".to_owned(), Some(2)),
            (
                What::Aside(Aside::Settings),
                "popstate.dat".to_owned(),
                Some(17)
            ),
        ]
    );
}

#[tokio::test]
async fn deleted_mail_and_junk_are_known_at_every_place() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    for name in [
        "Trash",
        "Trash.sbd/Rome",
        "Trash.sbd/Rome.sbd/May",
        "[Gmail].sbd/Spam",
        "[Gmail].sbd/Papelera",
        "Deleted Items",
        "Junk/2014.mbox",
    ] {
        put(root, name, MAIL);
    }
    put(root, "Work", MAIL);
    let seen = look(&mut open(&[root]).await).await;
    let is_wanted =
        |folder: &my_mail_import::Folder| !matches!(folder.role, Some(Role::Deleted | Role::Junk));
    assert_eq!(seen.entries.len(), 8);
    assert_eq!(seen.overview.sum_of(is_wanted).messages, 1);
}

#[tokio::test]
async fn a_line_that_nobody_marked_splits_a_message_and_that_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let split = "From alex Tue Mar  4 11:12:00 2014 we go\nmore of the text\n\n";
    let text = [MAIL, split, MAIL, MAIL].concat();
    let path = put(folder.path(), "a.mbox", text);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    let mut losses = Vec::new();
    for entry in &seen.entries {
        let (_, own, _) = read(&mut source, entry).await;
        losses.push(own.iter().map(|loss| loss.what).collect::<Vec<_>>());
    }
    assert_eq!(losses, [vec![Why::End], vec![Why::End], vec![], vec![]]);
}

#[tokio::test]
async fn mailboxes_with_something_before_the_first_message() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    put(root, "Mark.mbox", format!("\u{feff}{}", MAIL.repeat(500)));
    put(
        root,
        "Uucp.mbox",
        "From mara Mon Mar 3 10:12:00 2014\n>From x remote from y\nSubject: a\n\nb\n",
    );
    let mut source = open(&[root]).await;
    let seen = look(&mut source).await;
    assert_eq!(
        seen.folders(),
        [("Mark".to_owned(), 500), ("Uucp".to_owned(), 1)]
    );
    assert_eq!(seen.left_out(), []);
    for at in [0, 499, 500] {
        let (_, losses, bytes) = read(&mut source, &seen.entries[at]).await;
        assert!(losses.is_empty() && bytes.windows(9).any(|own| own == b"Subject: "));
    }
}

#[tokio::test]
async fn folders_that_are_too_many_are_counted_once() {
    let folder = tempfile::tempdir().unwrap();
    let labels = ["a"; 80].join("/");
    let mail = format!(
        "From 1@xxx Mon Mar 03 10:12:00 +0000 2014\nX-Gmail-Labels: {labels}\nSubject: x\n\nz\n\n"
    );
    let path = put(folder.path(), "a.mbox", mail.repeat(100));
    let seen = look(&mut open(&[&path]).await).await;
    assert_eq!(seen.entries.len(), 100);
    assert_eq!(seen.left_out(), [(What::Folders, Some(16), String::new())]);
}

#[tokio::test]
async fn a_hole_in_a_mailbox_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let mut bytes = MAIL.repeat(100).into_bytes();
    // Most of the message before it, and the next nine: the line of the last one does not begin one any more.
    bytes[MAIL.len() * 10 + 60..MAIL.len() * 19].fill(0);
    let path = put(folder.path(), "a.mbox", bytes);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 91);
    assert_eq!(seen.left_out(), [(What::Damaged, None, String::new())]);
    let (_, losses, _) = read(&mut source, &seen.entries[10]).await;
    assert!(losses.iter().any(|loss| loss.what == Why::Hole));
    let (_, losses, _) = read(&mut source, &seen.entries[11]).await;
    assert_eq!(losses.first(), None);
}

#[tokio::test]
async fn a_hole_from_one_line_to_another_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let mut bytes = MAIL.repeat(20).into_bytes();
    // From within one address to within another.
    bytes[MAIL.len() * 5 + 7..MAIL.len() * 9 + 7].fill(0);
    let path = put(folder.path(), "a.mbox", bytes);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 16);
    assert_eq!(seen.left_out(), [(What::Damaged, None, String::new())]);
    let (_, losses, _) = read(&mut source, &seen.entries[5]).await;
    assert!(losses.iter().any(|loss| loss.what == Why::Hole));
}

#[tokio::test]
async fn marks_of_a_mailbox_are_none_of_a_single_message() {
    let folder = tempfile::tempdir().unwrap();
    let mail = "Subject: one\nStatus: RO\nX-Status: TF\n\ntext\n";
    let line = "From mara@example.com Mon Mar  3 10:12:00 2014\n";
    for (name, text, expected) in [
        ("a.mbox", format!("{line}{mail}"), true),
        ("a.eml", mail.to_owned(), false),
    ] {
        let path = put(folder.path(), name, text);
        let mut source = open(&[&path]).await;
        let seen = look(&mut source).await;
        let (message, _, _) = read(&mut source, &seen.entries[0]).await;
        let state = message.state;
        assert_eq!((state.is_read, state.is_flagged), (expected, expected));
        // Whoever sent it may have written that himself.
        assert!(!state.is_draft);
    }
}

/// What is set aside or left out as a file: why, its name and its size.
fn files(seen: &common::Seen) -> Vec<(What, String, Option<u64>)> {
    let left_out = seen.losses.left_out.iter();
    let named =
        left_out.filter_map(|own| Some((own.what, own.name.as_ref()?.to_string(), own.size)));
    named.collect()
}

#[tokio::test]
async fn a_file_with_mail_in_it_is_never_set_aside() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let mut bytes = MAIL.repeat(500).into_bytes();
    bytes[..512].fill(0);
    for name in ["example.com.html", "old.dat", ".Archive"] {
        put(root, name, &bytes);
    }
    // Only a header is left, and nobody can say where the message begins.
    put(
        root,
        "lost.dat",
        "\0\0\0\0\nSubject: one\nDate: Mon, 3 Mar 2014 10:12:00 +0000\n\ntext\n",
    );
    put(root, "prefs.dat", "x=1\n");
    let seen = look(&mut open(&[root]).await).await;
    let lost = 512_usize.div_ceil(MAIL.len());
    assert_eq!(seen.entries.len(), 3 * (500 - lost));
    let damaged = seen.losses.left_out.iter();
    let damaged = damaged.filter(|own| own.what == What::Damaged && own.count.is_none());
    assert_eq!(damaged.count(), 3);
    assert_eq!(
        files(&seen),
        [
            (What::Damaged, "lost.dat".to_owned(), Some(61)),
            (
                What::Aside(Aside::Settings),
                "prefs.dat".to_owned(),
                Some(4)
            ),
        ]
    );

    // Each of them alone.
    let mut source = open(&[&root.join("old.dat")]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 500 - lost);
    let (_, losses, bytes) = read(&mut source, &seen.entries[0]).await;
    assert!(losses.is_empty() && bytes.starts_with(b"Subject: one\r\n"));
    let error = Source::open(vec![root.join("lost.dat")], options()).await;
    assert!(matches!(error, Err(OpenError::Damaged)));
    let error = Source::open(vec![root.join("prefs.dat")], options()).await;
    assert!(matches!(error, Err(OpenError::Unknown)));
}

/// What the person hears of a file, what is only noted, and how many messages came.
async fn told(path: &std::path::Path) -> (bool, Vec<Sign>, usize) {
    let mut source = open(&[path]).await;
    let seen = look(&mut source).await;
    let mut is_told = !seen.left_out().is_empty();
    for entry in &seen.entries {
        is_told |= !read(&mut source, entry).await.1.is_empty();
    }
    let notes = seen.record.notes().iter().map(|note| note.sign);
    (is_told, notes.collect(), seen.entries.len())
}

#[tokio::test]
async fn a_hole_is_told_wherever_it_begins() {
    let folder = tempfile::tempdir().unwrap();
    let text = MAIL.repeat(30).into_bytes();
    for at in MAIL.len() * 5..MAIL.len() * 6 {
        let mut bytes = text.clone();
        bytes[at..at + 512].fill(0);
        let path = put(folder.path(), "a.mbox", bytes);
        let (is_told, _, count) = told(&path).await;
        assert!(is_told && count < 30, "{at}");
    }
    let path = put(folder.path(), "a.mbox", &text);
    assert_eq!(told(&path).await, (false, Vec::new(), 30));
}

#[tokio::test]
async fn a_torn_line_before_a_message_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let mail = MAIL.replace("Subject", "Date: Mon, 3 Mar 2014 10:12:00 +0000\nSubject");
    // Every letter of the word and the address; the others are only noted, or do no harm.
    let mut only_noted = 0;
    for at in mail.len()..mail.len() + 46 {
        for other in *b"x\n:" {
            let mut bytes = mail.repeat(3).into_bytes();
            bytes[at] = other;
            let path = put(folder.path(), "a.mbox", bytes);
            let (is_told, notes, count) = told(&path).await;
            if other == b'\n' && mail.repeat(2).as_bytes()[at + 1] == b' ' {
                // The rest of it begins with a space, as a folded line does: nobody can tell.
                continue;
            }
            assert!(is_told || !notes.is_empty() || count == 3, "{at} {other}");
            let is_word = at < mail.len() + 5;
            assert!(is_told || !is_word, "{at} {other}");
            only_noted += usize::from(!is_told && count < 3);
        }
    }
    assert!(only_noted > 0);
    // At the beginning of a file, where such a line looks like a field.
    for first in ["From:", "Frpm ", "From\n"] {
        let text = format!("{first}{}{mail}", &mail[5..]);
        let path = put(folder.path(), "a.mbox", text);
        let mut source = open(&[&path]).await;
        let seen = look(&mut source).await;
        assert_eq!(seen.left_out(), [(What::Damaged, None, String::new())]);
        assert_eq!(seen.entries.len(), 1, "{first}");
    }
    // Both the look and the message that has the other one in it say so.
    let torn = mail.replace("From ", "Frpm ");
    let text = [&*mail, &*torn, &*mail];
    let path = put(folder.path(), "a.mbox", text.concat());
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.left_out(), [(What::Damaged, None, String::new())]);
    assert_eq!(seen.record.notes(), []);
    let (_, losses, _) = read(&mut source, &seen.entries[0]).await;
    assert_eq!(losses.first().map(|loss| loss.what), Some(Why::End));
    let (_, losses, _) = read(&mut source, &seen.entries[1]).await;
    assert_eq!(losses.first(), None);
}

#[tokio::test]
async fn a_header_that_breaks_off_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let header = "Subject: one\nFrom: mara@example.com\nDate: Mon, 3 Mar 2014 10:12:00 +0000\n";
    let line = "From mara@example.com Mon Mar  3 10:12:00 2014\n";
    let whole = format!("{line}{header}\ntext\n\n");
    for (broken, is_damaged) in [
        // Another header goes on in the middle of a line, or another message begins there.
        (format!("{line}{header}X-Ma\n{header}\ntext\n\n"), true),
        (format!("{line}{header}"), true),
        (whole.clone(), false),
        (format!("{line}\n"), false),
        // No header at all.
        (format!("{line}nothing here\n"), false),
    ] {
        let path = put(folder.path(), "a.mbox", [&*whole, &broken, &whole].concat());
        let seen = look(&mut open(&[&path]).await).await;
        assert_eq!(seen.entries.len(), 3);
        let expected = is_damaged.then_some((What::Damaged, None, String::new()));
        assert_eq!(seen.left_out(), Vec::from_iter(expected), "{broken}");
    }
}

#[tokio::test]
async fn notes_have_an_end() {
    let folder = tempfile::tempdir().unwrap();
    // Such a line is in the text of each, and nothing is wrong.
    let text = "Hello\n\nFrom Monday\nTo: Friday\n";
    let mail = MAIL.split_once("\n\n").unwrap().0;
    for (count, expected) in [(3, 3), (1100, 1000)] {
        let path = put(
            folder.path(),
            "a.mbox",
            format!("{mail}\n\n{text}\n").repeat(count),
        );
        let (is_told, notes, came) = told(&path).await;
        assert!(!is_told && came == count);
        assert_eq!(notes, vec![Sign::UnclearEnd; expected]);
    }
}

#[tokio::test]
async fn a_mailbox_that_was_cut_off_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let line = "From mara@example.com Mon Mar  3 10:12:00 2014\n";
    let with = |field: &str, text: &str| format!("{line}Subject: two\n{field}\n{text}");
    let parts = "Content-Type: multipart/mixed;\n boundary=b\n";
    let long = "Content-Length: 900\n";
    let right = with("Content-Length: 5\n", "text\n\n").repeat(2);
    let wrong = with("Content-Length: 50\n", "text\n\n") + &right;
    let cut = Some(What::Cut);
    for (before, text, expected, noted) in [
        (MAIL, with("", "text\n\n"), None, &[][..]),
        (MAIL, with("", "text\r\n\r\n"), None, &[]),
        (MAIL, with(parts, "--b\n\ntext\n--b--\n\n"), None, &[]),
        // One sign alone.
        (MAIL, with("", "text\n"), None, &[Sign::NoEmptyLine]),
        (
            MAIL,
            with("", "te"),
            None,
            &[Sign::OpenLine, Sign::NoEmptyLine],
        ),
        (
            MAIL,
            with(parts, "--b\n\ntext\n\n"),
            None,
            &[Sign::OpenParts],
        ),
        (MAIL, with(long, "text\n\n"), None, &[Sign::Short]),
        (&right, with(long, "text\n\n"), None, &[Sign::Short]),
        (
            MAIL,
            format!("{line}Subject: two\n"),
            None,
            &[Sign::OpenHeader, Sign::NoEmptyLine],
        ),
        // An old length says nothing where the others have none.
        (
            MAIL,
            with(long, "te"),
            None,
            &[Sign::OpenLine, Sign::Short, Sign::NoEmptyLine],
        ),
        // Two.
        (&right, with(long, "te"), cut, &[]),
        // The others are too few, or not all are right.
        (
            &right[..right.len() / 2],
            with(long, "te"),
            None,
            &[Sign::OpenLine, Sign::Short, Sign::NoEmptyLine],
        ),
        (
            &wrong,
            with(long, "te"),
            None,
            &[Sign::OpenLine, Sign::Short, Sign::NoEmptyLine],
        ),
        (MAIL, with(parts, "--b\n\nte"), cut, &[]),
        (MAIL, format!("{line}Subject: t"), cut, &[]),
    ] {
        let path = put(root, "Work.mbox", format!("{before}{text}"));
        let mut source = open(&[root]).await;
        let seen = look(&mut source).await;
        let left_out = seen
            .losses
            .left_out
            .iter()
            .map(|own| (own.what, own.folder));
        let folder = seen.overview.folders()[0].id;
        assert_eq!(
            left_out.collect::<Vec<_>>(),
            Vec::from_iter(expected.map(|what| (what, Some(folder)))),
            "{text}"
        );
        let last = seen.entries.last().unwrap();
        let notes = seen.record.notes();
        assert!(
            notes
                .iter()
                .all(|note| note.file == 0 && note.at == Some(last.key.at))
        );
        assert_eq!(
            notes.iter().map(|note| note.sign).collect::<Vec<_>>(),
            noted,
            "{text}"
        );
        // The last message says so too, also after a restart, and no other one does.
        let mut source = Source::resume(seen.record.clone(), options())
            .await
            .unwrap();
        for entry in &seen.entries {
            let (_, losses, _) = read(&mut source, entry).await;
            let is_named = losses.iter().any(|loss| loss.what == Why::Cut);
            assert_eq!(is_named, expected.is_some() && entry == last, "{text}");
        }
        std::fs::remove_file(path).unwrap();
    }
}

#[tokio::test]
async fn an_end_that_is_usual_is_none() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    // A file whose messages have no empty line between them.
    let single =
        "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: two\n\ntext\n".to_owned();
    for text in [
        single.clone(),
        single.repeat(3),
        format!("{single}{MAIL}{single}"),
    ] {
        let path = put(root, "a.mbox", text);
        assert_eq!(told(&path).await.1, []);
    }
}

#[tokio::test]
async fn a_single_message_that_was_cut_off_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let parts = "Content-Type: multipart/mixed;\n boundary=b\n";
    for (header, text, is_cut) in [
        ("", "\ntext", false),
        (parts, "\n--b\n\ntext\n", false),
        (parts, "\n--b\n\nte", true),
        ("X-A: b", "", true),
        ("X-A: b\n", "", false),
    ] {
        let mail = format!("Date: Mon, 3 Mar 2014 10:12:00 +0000\n{header}{text}");
        let path = put(root, "a.eml", mail);
        assert_eq!(told(&path).await.0, is_cut, "{text}");
    }
}

#[tokio::test]
async fn one_label_can_be_deleted_mail_and_a_folder() {
    let folder = tempfile::tempdir().unwrap();
    let mail = |labels: &str| {
        let line = "From 1@xxx Mon Mar 03 10:12:00 +0000 2014";
        format!("{line}\nX-GM-THRID: 14\nX-Gmail-Labels: {labels}\nSubject: x\n\ntext\n\n")
            .repeat(5)
    };
    // Kept, as the other labels are English; and deleted, as the word is German.
    let both = [mail("Opened,Archived,Papierkorb"), mail("Papierkorb")];
    for order in [[0, 1], [1, 0]] {
        let text = order.map(|index| both[index].as_str()).concat();
        let path = put(folder.path(), "a.mbox", text);
        let seen = look(&mut open(&[&path]).await).await;
        let deleted = seen
            .overview
            .sum_of(|folder| folder.role == Some(Role::Deleted));
        assert_eq!((deleted.messages, seen.entries.len()), (5, 10));
        let question = seen.losses.question.unwrap();
        let asked = &question.labels[0];
        assert_eq!(
            (asked.label.as_str(), asked.count, asked.guess),
            ("Papierkorb", 10, Some(Means::Deleted))
        );
        // Once it is answered, it is one folder.
        let mut options = options();
        options
            .labels
            .insert("Papierkorb".to_owned(), Means::Folder);
        let mut source = Source::open(vec![path], options).await.unwrap();
        let seen = look(&mut source).await;
        assert_eq!(
            seen.folders().last().unwrap(),
            &("Papierkorb".to_owned(), 10)
        );
        assert_eq!(seen.losses.question, None);
    }
}

#[tokio::test]
async fn a_folder_named_bin_is_asked_about() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    for name in [
        "home/bin/mail/Inbox",
        "home/bin/mail/Work",
        "Trash/Rome",
        "Bin",
    ] {
        put(root, name, MAIL);
    }
    put(root, "Kosz/notes.txt", "text");
    let seen = look(&mut open(&[root]).await).await;
    let question = seen.losses.question.unwrap();
    let asked = question
        .labels
        .iter()
        .map(|own| (own.label.as_str(), own.count, own.guess));
    let deleted = Some(Means::Deleted);
    assert_eq!(
        asked.collect::<Vec<_>>(),
        [("bin", 2, deleted), ("Bin", 1, deleted)]
    );
    let mut options = options();
    options.labels.insert("bin".to_owned(), Means::Folder);
    options.labels.insert("Bin".to_owned(), Means::Deleted);
    let mut source = Source::open(vec![root.to_owned()], options).await.unwrap();
    let seen = look(&mut source).await;
    assert_eq!(seen.losses.question, None);
    let deleted = seen
        .overview
        .sum_of(|folder| folder.role == Some(Role::Deleted));
    assert_eq!((deleted.messages, seen.entries.len()), (2, 4));
}
