//! Answers to messages that are files.

use my_mail_compose::AnswerKind;
use my_mail_model::MessageId;

use super::super::*;
use super::protected::{
    WORDS, blocked, everybody, has_file, kept_here, nothing_on_disk, opened, protect,
};
use super::support::*;
use crate::reading::FileMail;

const MAIL: &str = "From: \"Ada\" <ada@example.com>\r\nTo: ann@example.com\r\nSubject: Offer\r\n\
    Message-ID: <offer@example.com>\r\nIn-Reply-To: <ask@example.com>\r\nMIME-Version: 1.0\r\n\
    Content-Type: multipart/mixed; boundary=b\r\n\r\n\
    --b\r\nContent-Type: text/html\r\n\r\n<p>The offer</p>\r\n\
    --b\r\nContent-Type: application/pdf; name=offer.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n\
    --b--\r\n";

fn take(bench: &Bench) -> MessageId {
    take_this(bench, MAIL)
}

fn take_this(bench: &Bench, mail: &str) -> MessageId {
    let path = bench.dir.path().join("offer.eml");
    std::fs::write(&path, mail).unwrap();
    let mail = FileMail::open(&path).unwrap();
    let id = mail.id();
    bench.from_files.add(std::sync::Arc::new(mail));
    id
}

#[tokio::test]
async fn a_message_in_a_file_is_answered_from_an_account() {
    let mut bench = Bench::new().await;
    let message = take(&bench);
    let kind = AnswerKind::Reply;
    let (compose, content) = bench.open(Start::Answer { message, kind }).await;
    let state = bench.state(compose, |_| true).await;
    assert_eq!(
        (state.subject.as_str(), state.kind),
        ("Re: Offer", DraftKind::Reply)
    );
    let to: Vec<_> = state.to.recipients().map(ToString::to_string).collect();
    assert_eq!(to.len(), 1);
    assert!(to[0].contains("ada@example.com"));
    assert!(content.quote.contains("The offer") && content.quote_from == "Ada");
    assert!(state.files.is_empty(), "a reply takes no files along");
}

#[tokio::test]
async fn it_is_forwarded_with_its_files_which_no_server_has() {
    let mut bench = Bench::new().await;
    let message = take(&bench);
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    // The window of the file may be closed meanwhile.
    bench.from_files.remove(message);
    bench.address(compose, "bob@example.com");
    bench.write(compose, "Look");
    let draft = bench.saved(compose).await.draft.unwrap();
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let files = &row.files;
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].name.as_str(), files[0].size), ("offer.pdf", 3));
    assert!(files[0].origin.is_none(), "nobody is asked for it");
    let stored = files[0].stored.clone().unwrap();
    let mut content = Vec::new();
    let mut file = bench.store.open_draft_file(&stored).unwrap();
    std::io::Read::read_to_end(&mut file, &mut content).unwrap();
    assert_eq!(content, b"ABC");
}

#[tokio::test]
async fn one_that_is_closed_is_not_answered() {
    let mut bench = Bench::new().await;
    let message = take(&bench);
    bench.from_files.remove(message);
    let compose = bench.next_compose();
    let kind = AnswerKind::Reply;
    let start = Start::Answer { message, kind };
    bench.send(WritingCommand::Open { compose, start });
    let problem = bench
        .find(|event| match event {
            WritingEvent::NotOpened { problem, .. } => Some(problem.reason),
            _ => None,
        })
        .await;
    assert_eq!(problem, crate::ProblemReason::NotFound);
}

// ----- Encrypted ones -----

const SEALED: &str = "From: \"Ada\" <ada@example.com>\r\nTo: ann@example.com\r\nSubject: ...\r\n\
    Message-ID: <sealed@example.com>\r\nMIME-Version: 1.0\r\n\
    Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n\
    --b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
    --b\r\nContent-Type: application/octet-stream; name=encrypted.asc\r\n\r\n\
    -----BEGIN PGP MESSAGE-----\r\n\r\nwx4=\r\n-----END PGP MESSAGE-----\r\n--b--\r\n";

/// Answers the file, in which there is what `opened` says, and `subject`.
async fn answers(
    bench: &mut Bench,
    kind: AnswerKind,
    is_open: bool,
    subject: Option<&'static str>,
) -> (ComposeId, Content) {
    let message = take_this(bench, SEALED);
    {
        let mut state = bench.locks.state();
        state.inside = Some(std::sync::Arc::new(move || opened(false, is_open)));
        state.subject = subject;
    }
    bench.open(Start::Answer { message, kind }).await
}

/// What was opened is quoted, its files go along, and the answer is encrypted by itself.
#[tokio::test]
async fn an_encrypted_one_is_answered_encrypted() {
    let mut bench = Bench::new().await;
    bench.locks.with(&["ada@example.com"]);
    let subject = Some("Offer for the takeover");
    let (compose, content) = answers(&mut bench, AnswerKind::Reply, true, subject).await;
    assert!(content.quote.contains(WORDS), "{}", content.quote);
    let is_on = |state: &DraftState| state.protection.wanted == MailProtection::Encrypted;
    let state = bench.state(compose, is_on).await;
    assert_eq!(state.subject, "Re: Offer for the takeover");
    bench.write(compose, "Yes");
    kept_here(&mut bench, compose).await;
    nothing_on_disk(&bench);
    protect(&bench, compose, MailProtection::None);
    let state = blocked(&mut bench, compose).await;
    assert!(state.protection.bar == ProtectionBar::AnswerGoesReadable);
    assert_eq!(state.subject, "Re: Encrypted message");
    // What lies at the server is closed.
    let is_closed = |mail: &Mail| {
        let raw = mail.raw.as_deref().unwrap_or_default();
        let is_there = |words: &str| {
            raw.windows(words.len())
                .any(|part| part == words.as_bytes())
        };
        is_there("multipart/encrypted") && !is_there(WORDS) && !mail.html.contains(WORDS)
    };
    assert!(bench.graph.mails().iter().all(is_closed));
}

#[tokio::test]
async fn an_encrypted_one_is_forwarded_with_its_files() {
    let mut bench = Bench::new().await;
    bench.locks.with(&["sam@example.com"]);
    let (compose, _) = answers(&mut bench, AnswerKind::Forward, true, None).await;
    bench.address(compose, "sam@example.com");
    let state = kept_here(&mut bench, compose).await;
    let names: Vec<_> = state.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["plan.txt"], "and not what was encrypted");
    has_file(&bench, state.draft.unwrap()).await;
    nothing_on_disk(&bench);
}

/// It can't be opened, or the account has no key: nothing of it is quoted, and that is said.
#[tokio::test]
async fn of_an_encrypted_one_that_is_closed_nothing_is_quoted() {
    for (has_key, is_open, notice) in [
        (true, false, QuoteNotice::LeftOutClosed),
        (false, true, QuoteNotice::LeftOutNoKey),
    ] {
        let mut bench = Bench::new().await;
        if has_key {
            bench.locks.with(&["ada@example.com"]);
        }
        let (compose, content) = answers(&mut bench, AnswerKind::Reply, is_open, None).await;
        assert_eq!(content.quote, "");
        let is_told = |state: &DraftState| state.protection.quote == notice;
        let state = bench.state(compose, is_told).await;
        let is_on = state.protection.wanted == MailProtection::Encrypted;
        assert_eq!(is_on, has_key);
        assert_eq!(state.files, [] as [crate::writing::view::FileRow; 0]);
        bench.stop().await;
    }
}

/// More than is ever opened: it isn't even asked for, and nothing around it is quoted.
#[tokio::test]
async fn an_encrypted_one_that_is_too_large_is_not_opened() {
    let mut bench = Bench::new().await;
    bench.locks.with(&["ada@example.com"]);
    let path = bench.dir.path().join("large.eml");
    std::fs::write(&path, SEALED).unwrap();
    // Nothing but zeros after it, which take no room on the disk.
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len(my_mail_seal::MESSAGE as u64 + 1).unwrap();
    let mail = FileMail::open(&path).unwrap();
    let message = mail.id();
    bench.from_files.add(std::sync::Arc::new(mail));
    bench.locks.state().inside = Some(std::sync::Arc::new(|| opened(false, true)));
    let kind = AnswerKind::Reply;
    let (compose, content) = bench.open(Start::Answer { message, kind }).await;
    assert_eq!(content.quote, "");
    let is_told = |state: &DraftState| state.protection.quote == QuoteNotice::LeftOutClosed;
    bench.state(compose, is_told).await;
}

// ----- Signed ones -----

const SIGNED: &str = "From: \"Ada\" <ada@example.com>\r\nReply-To: ray@example.com\r\nTo: tom@example.com\r\n\
    Cc: ana@example.com\r\nSubject: Offer\r\nMessage-ID: <signed@example.com>\r\nMIME-Version: 1.0\r\n\
    Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=b\r\n\r\n\
    --b\r\nContent-Type: text/plain\r\n\r\nThe offer\r\n\
    --b\r\nContent-Type: application/pkcs7-signature; name=smime.p7s\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n\
    --b--\r\n";

/// Whom an answer goes to that can't look inside.
fn to_ada_alone() -> [Vec<String>; 2] {
    [vec!["ada@example.com".to_owned()], Vec::new()]
}

/// Whoever had the file can have written anybody outside, and nobody can check that.
#[tokio::test]
async fn a_signed_one_that_is_too_large_is_answered_to_its_sender_alone() {
    let mut bench = Bench::new().await;
    let path = bench.dir.path().join("large.eml");
    std::fs::write(&path, SIGNED).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len(my_mail_seal::MESSAGE as u64 + 1).unwrap();
    let mail = FileMail::open(&path).unwrap();
    let message = mail.id();
    bench.from_files.add(std::sync::Arc::new(mail));
    bench.locks.state().inside = Some(std::sync::Arc::new(|| opened(false, true)));
    assert_eq!(everybody(&mut bench, message).await, to_ada_alone());
}

#[tokio::test]
async fn a_signed_one_nobody_can_look_into_is_answered_to_its_sender_alone() {
    let mut bench = Bench::new().await;
    bench.locks.state().is_missing = true;
    bench.kill().await;
    bench.start();
    let message = take_this(&bench, SIGNED);
    assert_eq!(everybody(&mut bench, message).await, to_ada_alone());
}

/// It was looked at, and what is signed is only a part of it, as in a mail that a list of people sent on: then it is as any mail. One that
/// isn't signed at all is, too, whether somebody could look or not.
#[tokio::test]
async fn one_that_is_not_signed_as_a_whole_is_answered_by_what_stands_outside() {
    let around =
        "Content-Type: multipart/mixed; boundary=a\r\n\r\n--a\r\nContent-Type: multipart/signed;";
    let partly = SIGNED.replace("Content-Type: multipart/signed;", around)
        + "--a\r\nContent-Type: text/plain\r\n\r\nSent to a list\r\n--a--\r\n";
    let (head, _) = SIGNED.split_once("Content-Type: multipart/signed").unwrap();
    let plain = format!("{head}Content-Type: text/plain\r\n\r\nThe offer\r\n");
    for (mail, is_missing) in [(&partly, false), (&plain, false), (&plain, true)] {
        let mut bench = Bench::new().await;
        bench.locks.state().is_missing = is_missing;
        bench.kill().await;
        bench.start();
        let message = take_this(&bench, mail);
        let expected = [
            vec!["ray@example.com".to_owned(), "tom@example.com".to_owned()],
            vec!["ana@example.com".to_owned()],
        ];
        assert_eq!(everybody(&mut bench, message).await, expected, "{mail}");
        bench.stop().await;
    }
}
