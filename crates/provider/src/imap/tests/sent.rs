//! Whether a message left, by what Sent shows, and that a stranger's twin is never taken for ours.

use my_mail_model::{InternetId, Timestamp};

use super::common::{BARE, EVERYTHING, Parts, Trick, mail};
use super::*;
use crate::error::ErrorKind;

const NAME: &str = "9b1f2c7de04a4d518a6e3f70c2b5d8e1@example.org";
/// The date in the header, with the milliseconds my-mail knows and a header does not.
const WRITTEN: i64 = 1_798_099_200_250;
const DATE: &str = "Thu, 24 Dec 2026 08:00:00 +0000";

fn letter(date: &str, name: &str, body: &str) -> Vec<u8> {
    format!(
        "From: Ann <ann@example.org>\r\nSubject: Lunch\r\nDate: {date}\r\nMessage-ID: <{name}>\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

pub(super) fn ours() -> Vec<u8> {
    letter(DATE, NAME, "At one?")
}

pub(super) async fn look(
    mailbox: &ImapMailbox,
    folder: &ServerId,
    since: Option<FolderPosition>,
) -> Result<SentLook, ProviderError> {
    let sent = SentMessage {
        internet_id: &InternetId::new(&format!("<{NAME}>")).unwrap(),
        written_at: Timestamp::from_unix_millis(WRITTEN),
        size: ours().len() as u64,
        copy_size: ours().len() as u64 + 30,
        since,
    };
    mailbox.was_sent(folder, &sent).await
}

fn put(fake: &Fake, mails: &[Vec<u8>]) {
    fake.folder("Archive", |folder| {
        folder.mails.clear();
        for mail in mails {
            folder.add(mail);
        }
    });
}

/// With the server's own lines above it.
fn as_kept(added: usize) -> Vec<u8> {
    let mut kept = format!("X-Way: {}\r\n", "a".repeat(added)).into_bytes();
    kept.extend(ours());
    kept
}

#[tokio::test(start_paused = true)]
async fn a_copy_shows_that_it_was_sent_and_none_shows_nothing() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::new(capabilities);
        fake.folder("Archive", |folder| folder.add(&mail(1)));
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let since = mailbox.position(&folder).await.unwrap();
        assert_eq!((since.validity, since.next), (7, Some(2)));
        for since in [None, Some(since)] {
            put(&fake, &[mail(1)]);
            assert_eq!(
                look(&mailbox, &folder, since).await.unwrap(),
                SentLook::Nothing
            );
            for kept in [ours(), as_kept(20), as_kept(900)] {
                fake.folder("Archive", |folder| folder.mails.truncate(1));
                let uid = fake.folder("Archive", |folder| folder.add(&kept));
                let at = format!("{folder}.7.{uid}").parse().unwrap();
                assert_eq!(
                    look(&mailbox, &folder, since).await.unwrap(),
                    SentLook::Copy(at)
                );
            }
        }
    }
}

/// A message can carry this name only if somebody read ours, so it was sent. Which one is ours is another question.
#[tokio::test(start_paused = true)]
async fn a_stranger_s_twin_is_never_taken_for_our_copy() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let shorter = letter(DATE, NAME, "");
    let later = letter("Thu, 24 Dec 2026 08:00:01 +0000", NAME, "At one?");
    let undated = letter("soon", NAME, "At one?");
    for (mails, seen) in [
        // Beside ours.
        (vec![ours(), ours()], SentLook::Somewhere),
        (vec![ours(), as_kept(20)], SentLook::Somewhere),
        (vec![later.clone(), ours()], SentLook::Somewhere),
        // In its place.
        (vec![shorter], SentLook::Somewhere),
        (vec![as_kept(70_000)], SentLook::Somewhere),
        (vec![later], SentLook::Unsure),
        (vec![undated], SentLook::Unsure),
        // A name that only holds ours.
        (
            vec![letter(DATE, &format!("x{NAME}"), "At one?")],
            SentLook::Nothing,
        ),
    ] {
        put(&fake, &mails);
        assert_eq!(look(&mailbox, &folder, None).await.unwrap(), seen);
        let there = fake.folder("Archive", |folder| folder.mails.len());
        assert_eq!(there, mails.len());
    }
    // Neither is a draft, or what was deleted.
    for (flag, seen) in [
        ("\\Draft", SentLook::Unsure),
        ("\\Deleted", SentLook::Nothing),
    ] {
        put(&fake, &[ours()]);
        fake.folder("Archive", |folder| {
            let uid = folder.uids()[0];
            folder.flag(uid, flag, true);
        });
        assert_eq!(look(&mailbox, &folder, None).await.unwrap(), seen, "{flag}");
    }
}

/// One the server has and cannot describe may be a second copy, or the only one.
#[tokio::test(start_paused = true)]
async fn one_that_cannot_be_described_leaves_a_doubt() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    // It gives the name of the last one, and when it is to describe it, says something about no message, however often it is asked.
    for (count, described, seen) in [
        (2, "* 2 FETCH (UID 2", SentLook::Somewhere),
        (1, "* 1 FETCH (UID 3", SentLook::Unsure),
    ] {
        put(&fake, &vec![ours(); count]);
        for _ in 0..6 {
            fake.trick("RFC822.SIZE", Trick::Swap(described, "* 9 FETCH (X 9"));
        }
        assert_eq!(look(&mailbox, &folder, None).await.unwrap(), seen);
        fake.state().tricks.clear();
    }
    // One of which not even the name can be had, though the search finds it.
    put(&fake, &vec![ours(); 2]);
    fake.trick(
        "HEADER.FIELDS (MESSAGE-ID)",
        Trick::Swap("* 2 FETCH (UID 5", "* 9 FETCH (X 9"),
    );
    let error = look(&mailbox, &folder, None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}

#[tokio::test(start_paused = true)]
async fn a_search_that_is_behind_and_a_folder_numbered_anew_hide_nothing() {
    let fake = Fake::new(BARE);
    fake.folder("Archive", |folder| folder.add(&mail(1)));
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let since = mailbox.position(&folder).await.unwrap();
    fake.folder("Archive", |folder| folder.add(&ours()));
    let behind = Trick::Say("* SEARCH\r\n{tag} OK done\r\n".to_owned());
    for since in [Some(since), None] {
        fake.trick("HEADER Message-ID", behind.clone());
        assert!(matches!(
            look(&mailbox, &folder, since).await.unwrap(),
            SentLook::Copy(_)
        ));
    }
    fake.folder("Archive", |folder| {
        folder.validity = 9;
        folder.mails.remove(0);
        folder.mails[0].uid = 1;
        folder.next = 2;
    });
    // The number noted before means nothing now.
    mailbox.client().reset();
    let at = format!("{folder}.9.1").parse().unwrap();
    assert_eq!(
        look(&mailbox, &folder, Some(since)).await.unwrap(),
        SentLook::Copy(at)
    );
}

#[tokio::test(start_paused = true)]
async fn a_look_that_fails_says_so() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    put(&fake, &[ours()]);
    for _ in 0..3 {
        fake.trick("HEADER Message-ID", Trick::Cut);
    }
    let error = look(&mailbox, &folder, None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Offline);
    fake.state().tricks.clear();
    assert!(matches!(
        look(&mailbox, &folder, None).await.unwrap(),
        SentLook::Copy(_)
    ));
}

// ----- A message that names ours -----

async fn is_told_of(mailbox: &ImapMailbox, folder: &ServerId) -> Result<bool, ProviderError> {
    let sent = SentMessage {
        internet_id: &InternetId::new(&format!("<{NAME}>")).unwrap(),
        written_at: Timestamp::from_unix_millis(WRITTEN),
        size: 1,
        copy_size: 1,
        since: None,
    };
    mailbox.is_told_of(folder, &sent).await
}

/// A message from somebody else, with these header lines and this word in its text.
fn stranger(lines: &str, text: &str) -> Vec<u8> {
    format!("From: Bo <bo@example.com>\r\nMessage-ID: <other@example.com>\r\n{lines}\r\n{text}\r\n")
        .into_bytes()
}

/// What a server says of a report with one attached part of this type, which is encoded like this.
fn report(kind: (&str, &str), encoding: &str, content: &[u8]) -> Parts {
    let (media, subtype) = kind;
    let size = content.len();
    // A server need not look into it: then it is described as a file is.
    let part = |number: &str| {
        format!("(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" {number} 1 NIL NIL NIL NIL)")
    };
    let lines = if media == "TEXT" { " 5" } else { "" };
    Parts {
        structure: format!(
            "({}(\"{media}\" \"{subtype}\" NIL NIL NIL \"{encoding}\" {size}{lines} NIL NIL NIL NIL) \"REPORT\" NIL NIL NIL NIL)",
            part("9")
        ),
        sections: [("2".to_owned(), content.to_vec())].into(),
    }
}

fn put_report(fake: &Fake, parts: Parts) {
    put(
        fake,
        &[stranger(
            "Subject: Undelivered Mail Returned to Sender\r\n",
            "",
        )],
    );
    fake.folder("Archive", |folder| folder.mails[0].parts = Some(parts));
}

/// Nobody can answer what they do not have, nor give it back.
#[tokio::test(start_paused = true)]
async fn an_answer_or_a_report_shows_that_it_was_sent() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        put(&fake, &[]);
        assert!(!is_told_of(&mailbox, &folder).await.unwrap());
        for lines in [
            format!("In-Reply-To: <{NAME}>\r\n"),
            format!("References: <first@example.org> <{NAME}>\r\n <third@example.com>\r\n"),
        ] {
            put(&fake, &[mail(1), stranger(&lines, ""), mail(3)]);
            assert!(is_told_of(&mailbox, &folder).await.unwrap(), "{lines}");
        }
        let header = format!("Subject: Lunch\r\nMessage-ID: <{NAME}>\r\n\r\n");
        let in_two_lines = [
            "TWVzc2FnZS1JRDogPDliMWYyYzdkZTA0YTRkNTE4YTZlM2Y3MGMyYjVkOGUx",
            "QGV4YW1wbGUub3JnPg0KDQo=",
        ]
        .join("\r\n");
        for (kind, encoding, content) in [
            (("MESSAGE", "RFC822"), "7BIT", ours()),
            (("MESSAGE", "GLOBAL"), "8BIT", ours()),
            (
                ("TEXT", "RFC822-HEADERS"),
                "7BIT",
                header.clone().into_bytes(),
            ),
            (
                ("MESSAGE", "GLOBAL-HEADERS"),
                "BASE64",
                in_two_lines.into_bytes(),
            ),
        ] {
            put_report(&fake, report(kind, encoding, &content));
            assert!(is_told_of(&mailbox, &folder).await.unwrap(), "{kind:?}");
        }
    }
}

/// Everything else that has the name, or something like it, in it.
#[tokio::test(start_paused = true)]
async fn what_only_looks_like_a_sign_is_none() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    put(
        &fake,
        &[
            stranger("Subject: Hello\r\n", "Hello"),
            stranger(&format!("In-Reply-To: <x{NAME}>\r\n"), ""),
            stranger("", &format!("Message-ID: <{NAME}>")),
        ],
    );
    assert!(!is_told_of(&mailbox, &folder).await.unwrap());
    let other = letter(DATE, &format!("x{NAME}"), "");
    for (kind, content) in [
        // Another message came back.
        (("MESSAGE", "RFC822"), other),
        // Ours is only spoken of in its text.
        (
            ("MESSAGE", "RFC822"),
            letter(DATE, "other@example.com", &format!("Message-ID: <{NAME}>")),
        ),
        (("TEXT", "PLAIN"), ours()),
    ] {
        put_report(&fake, report(kind, "7BIT", &content));
        assert!(!is_told_of(&mailbox, &folder).await.unwrap(), "{kind:?}");
    }
}

/// The search finds what lies deeper than the newest; where the server does not search in texts, those are still looked at.
#[tokio::test(start_paused = true)]
async fn a_sign_is_found_by_the_search_or_without_it() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let answer = stranger(&format!("In-Reply-To: <{NAME}>\r\n"), "");
    let mut mails: Vec<_> = (2..=130).map(mail).collect();
    mails.insert(0, answer.clone());
    put(&fake, &mails);
    fake.folder("Archive", |folder| {
        folder.mails[0].received = "24-Dec-2026 09:00:00 +0000".to_owned();
    });
    assert!(is_told_of(&mailbox, &folder).await.unwrap());
    // One from before it was written is no answer to it, and is not looked for.
    fake.folder("Archive", |folder| {
        folder.mails[0].received = "20-Dec-2026 09:00:00 +0000".to_owned();
    });
    assert!(!is_told_of(&mailbox, &folder).await.unwrap());

    put(&fake, &[answer]);
    fake.trick(" TEXT ", Trick::Say("{tag} NO not here\r\n".to_owned()));
    assert!(is_told_of(&mailbox, &folder).await.unwrap());
    for _ in 0..3 {
        fake.trick("HEADER.FIELDS", Trick::Cut);
    }
    let error = is_told_of(&mailbox, &folder).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Offline);
}

fn thing(id: &InternetId) -> SentMessage<'_> {
    let size = ours().len() as u64;
    SentMessage {
        internet_id: id,
        written_at: Timestamp::from_unix_millis(WRITTEN),
        size,
        copy_size: size,
        since: None,
    }
}

/// The server's own copy came after ours: ours goes, and only when it is certain which of the two that is.
#[tokio::test(start_paused = true)]
async fn of_two_copies_ours_goes_and_only_when_both_are_known() {
    let id = InternetId::new(&format!("<{NAME}>")).unwrap();
    let later = letter("Thu, 24 Dec 2026 08:00:01 +0000", NAME, "At one?");
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        // The first is ours, by its number.
        for (mails, is_one_gone) in [
            (vec![ours(), as_kept(40)], true),
            (vec![ours(), ours()], true),
            (vec![ours()], false),
            (vec![ours(), as_kept(40), as_kept(40)], false),
            (vec![ours(), later.clone()], false),
            (vec![later.clone(), ours()], false),
            (vec![ours(), as_kept(70_000)], false),
        ] {
            put(&fake, &mails);
            let first = fake.folder("Archive", |folder| folder.mails[0].uid);
            let at = |uid: u32| format!("{folder}.7.{uid}").parse::<ServerId>().unwrap();
            let yielded = mailbox
                .yield_in_sent(&folder, &thing(&id), &at(first))
                .await;
            let stays = is_one_gone.then(|| at(first + 1));
            assert_eq!(yielded.unwrap(), stays, "{mails:?}");
            let there = super::keeping::there(&fake);
            let expected = if is_one_gone { &mails[1..] } else { &mails[..] };
            assert_eq!(there, expected);
        }
        // One by a number that is in the folder no more: nobody knows which is ours.
        put(&fake, &[ours(), ours()]);
        let gone = format!("{folder}.7.4000").parse().unwrap();
        let yielded = mailbox.yield_in_sent(&folder, &thing(&id), &gone).await;
        assert_eq!(yielded.unwrap(), None);
        assert_eq!(super::keeping::there(&fake).len(), 2);
    }
}
