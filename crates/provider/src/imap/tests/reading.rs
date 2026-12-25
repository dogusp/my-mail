//! Opening messages: what the server says of one in parts has to give what the whole message gives.

use std::fmt::Write as _;
use std::pin::Pin;
use std::task::{Context, Poll};

use my_mail_mime::{Disposition, Mime, Part};
use my_mail_store::{AttachmentKind, AttachmentRecord, BodyKind};
use tokio::io::AsyncWrite;

use super::common::{EVERYTHING, PLAIN, Parts, Trick};
use super::pages::dice_of;
use super::*;
use crate::error::ErrorKind;
use crate::reading::{Body, DownloadError};
use crate::sender_check::SenderCheck;

/// A value as a server writes it.
fn string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A header field of a part on one line, without its name.
fn field(part: &Part<'_>, name: &str) -> Option<String> {
    let header = std::str::from_utf8(part.raw_header()).unwrap();
    let header = header.replace("\r\n ", " ").replace("\r\n\t", " ");
    header.lines().find_map(|line| {
        let (own, value) = line.split_once(':')?;
        own.eq_ignore_ascii_case(name)
            .then(|| value.trim().to_owned())
    })
}

/// The first word of a field, and its parameters as a server lists them.
fn words(value: &str) -> (String, String) {
    let mut all = value.split(';').map(str::trim);
    let first = all.next().unwrap().to_owned();
    let list: Vec<String> = all
        .filter_map(|one| one.split_once('='))
        .map(|(name, value)| format!("{} {}", string(name), string(value.trim_matches('"'))))
        .collect();
    let list = if list.is_empty() {
        "NIL".to_owned()
    } else {
        format!("({})", list.join(" "))
    };
    (first, list)
}

fn describe(part: &Part<'_>, sections: &mut std::collections::BTreeMap<String, Vec<u8>>) -> String {
    let kind = field(part, "content-type").unwrap_or_else(|| "text/plain".to_owned());
    let (kind, parameters) = words(&kind);
    let (media, subtype) = kind.split_once('/').unwrap();
    let disposition = field(part, "content-disposition").map_or("NIL".to_owned(), |value| {
        let (word, parameters) = words(&value);
        format!("({} {parameters})", string(&word))
    });
    if part.is_multipart() {
        let children: String = part
            .children()
            .map(|child| describe(&child, sections))
            .collect();
        return format!(
            "({children} {} {parameters} {disposition} NIL NIL)",
            string(subtype)
        );
    }
    let number = part.path().unwrap().to_string();
    sections.insert(number.clone(), part.raw_body().to_vec());
    let id = field(part, "content-id").map_or("NIL".to_owned(), |id| string(&id));
    let encoding = field(part, "content-transfer-encoding").unwrap_or_else(|| "7bit".to_owned());
    let size = part.raw_body().len();
    let mut more = String::new();
    if let Some(message) = part.message() {
        let root = message.root();
        sections.insert(format!("{number}.HEADER"), root.raw_header().to_vec());
        let nobody = ["NIL"; 10].join(" ");
        more = format!(" ({nobody}) {} 3", describe(&root, sections));
    } else if media.eq_ignore_ascii_case("text") {
        more = " 3".to_owned();
    }
    format!(
        "({} {} {parameters} {id} NIL {} {size}{more} NIL {disposition} NIL NIL)",
        string(media),
        string(subtype),
        string(&encoding)
    )
}

/// How a server describes this message.
fn parts(raw: &[u8]) -> Parts {
    let mime = Mime::read(raw.to_vec()).unwrap();
    let mut sections = std::collections::BTreeMap::new();
    let structure = describe(&mime.message().root(), &mut sections);
    Parts {
        structure,
        sections,
    }
}

fn message(rest: &str) -> Vec<u8> {
    format!(
        "From: Ada <ada@example.org>\r\nReply-To: list@example.org\r\nBcc: Bo <bo@example.org>\r\n\
         Subject: Parts\r\nMessage-ID: <parts@example.org>\r\nMIME-Version: 1.0\r\n{}",
        rest.replace('\n', "\r\n")
    )
    .into_bytes()
}

/// A server with these messages in the inbox.
async fn with(messages: &[Vec<u8>]) -> (Fake, ImapMailbox, ServerId) {
    let fake = Fake::new(EVERYTHING);
    for raw in messages {
        fake.inbox(|inbox| {
            inbox.add(raw);
            inbox.mails.last_mut().unwrap().parts = Some(parts(raw));
        });
    }
    let (mailbox, _, inbox) = ready(&fake).await;
    (fake, mailbox, inbox)
}

fn id(folder: &ServerId, uid: u32) -> ServerId {
    format!("{folder}.7.{uid}").parse().unwrap()
}

async fn body(mailbox: &ImapMailbox, id: &ServerId) -> Body {
    mailbox.body(id).await.unwrap().unwrap()
}

fn names(files: &[AttachmentRecord]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|file| (file.server_id.as_str(), file.file_name.as_str()))
        .collect()
}

const LETTER: &str = "Content-Type: multipart/mixed; boundary=\"out\"

--out
Content-Type: multipart/alternative; boundary=\"alt\"

--alt
Content-Type: text/plain; charset=utf-8

Plain words
--alt
Content-Type: multipart/related; boundary=\"rel\"

--rel
Content-Type: text/html; charset=iso-8859-9
Content-Transfer-Encoding: quoted-printable

<p>Merhaba d=FCnya, =FEimdi</p><img src=3D\"cid:pic@example.org\">
--rel
Content-Type: image/png; name=\"logo.png\"
Content-ID: <pic@example.org>
Content-Disposition: inline; filename=\"logo.png\"
Content-Transfer-Encoding: base64

iVBORw0KGgoAAAAN
--rel--
--alt
Content-Type: text/calendar; method=REQUEST

BEGIN:VCALENDAR
--alt--
--out
Content-Type: text/plain; name=\"notes.txt\"
Content-Disposition: attachment; filename*=utf-8''g%C3%BCn.txt

A file and no text
--out
Content-Type: message/rfc822

Subject: The other one
Content-Type: text/plain

Inside
--out
Content-Type: text/plain

The list's footer <3
--out--
";

#[tokio::test(start_paused = true)]
async fn only_what_is_shown_is_fetched() {
    let (fake, mailbox, inbox) = with(&[message(LETTER)]).await;
    let one = id(&inbox, 1);
    let text = body(&mailbox, &one).await;
    assert_eq!(text.kind, BodyKind::Html);
    assert_eq!(
        text.content,
        "<p>Merhaba d\u{fc}nya, \u{15f}imdi</p><img src=\"cid:pic@example.org\">\
         <div>The list's footer &lt;3</div>"
    );
    assert_eq!(text.reply_to[0].address.as_str(), "list@example.org");
    assert_eq!(text.bcc[0].address.as_str(), "bo@example.org");
    let asked = |section: &str| fake.count(&format!("BODY.PEEK[{section}]"));
    assert_eq!(
        [
            asked("1.2.1"),
            asked("4"),
            asked("2"),
            asked("1.2.2"),
            asked("")
        ],
        [1, 1, 0, 0, 0]
    );

    let files = mailbox.attachments(&one).await.unwrap();
    assert_eq!(
        names(&files),
        [
            ("1.2.2", "logo.png"),
            ("2", "g\u{fc}n.txt"),
            ("3", "The other one.eml")
        ]
    );
    assert!(files[0].is_inline && !files[1].is_inline);
    assert_eq!(files[0].content_id.as_deref(), Some("pic@example.org"));
    assert_eq!((files[0].size, files[1].size), (12, 18));
    assert_eq!(files[2].kind, AttachmentKind::Item);
}

/// Messages of every kind, for which the parts have to say the same as the whole.
pub(crate) fn kinds() -> Vec<Vec<u8>> {
    let mut all = vec![
        message("\nJust words\nand more\n"),
        message("Content-Type: text/html\n\n<p>Just HTML</p>\n"),
        message("Content-Type: text/plain; format=flowed; delsp=yes\n\nOne \nline\n"),
        message("Content-Type: application/pdf; name=a.pdf\n\n%PDF\n"),
        message(LETTER),
        // A signed letter, whose text is shown and whose files are found.
        message(&format!(
            "Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=\"sig\"\n\n\
             --sig\n{LETTER}\n--sig\nContent-Type: application/pgp-signature; name=\"s.asc\"\n\nxx\n--sig--\n"
        )),
        message(
            "Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=\"sig\"\n\n\
             --sig\nContent-Type: text/plain\n\nSigned words\n--sig\n\
             Content-Type: application/pgp-signature\n\nxx\n--sig--\n",
        ),
        message(
            "Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"e\"\n\n\
             --e\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--e\n\
             Content-Type: application/octet-stream; name=\"encrypted.asc\"\n\nsecret\n--e--\n",
        ),
        message(
            "Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\n\
             Content-Transfer-Encoding: base64\n\nAAAA\n",
        ),
        // Apple Mail: a picture between two pieces of text.
        message(
            "Content-Type: multipart/mixed; boundary=\"a\"\n\n--a\nContent-Type: text/html\n\n<b>1</b>\n--a\n\
             Content-Type: image/png\nContent-ID: <between@example.org>\nContent-Disposition: inline\n\
             Content-Transfer-Encoding: base64\n\niVBORw0KGgoAAAAN\n--a\nContent-Type: text/html\n\n<b>2</b>\n--a--\n",
        ),
        // One that is called a picture and is none.
        message(
            "Content-Type: multipart/mixed; boundary=\"a\"\n\n--a\nContent-Type: text/html\n\n<b>1</b>\n--a\n\
             Content-Type: image/png; name=\"x.png\"\nContent-ID: <no@example.org>\n\
             Content-Disposition: inline; filename=\"x.png\"\n\nMZ program\n--a--\n",
        ),
        // Nothing is in it.
        message(
            "Content-Type: multipart/mixed; boundary=\"a\"\n\n--a\nContent-Type: text/plain\n\n\n--a--\n",
        ),
    ];
    // More texts than are fetched one by one.
    let mut many = "Content-Type: multipart/mixed; boundary=\"m\"\n\n".to_owned();
    for number in 0..40 {
        write!(many, "--m\nContent-Type: text/plain\n\nPiece {number}\n").unwrap();
    }
    all.push(message(&(many + "--m--\n")));
    all
}

pub(crate) fn as_a_whole(raw: &[u8]) -> Body {
    crate::imap::reading::body_of(&Mime::read(raw.to_vec()).unwrap(), "127.0.0.1")
}

/// The same, with the size a server says beside it.
fn as_the_server_has_it(raw: &[u8]) -> Body {
    let mut body = as_a_whole(raw);
    body.names.as_mut().unwrap().size = Some(raw.len() as u64);
    body
}

/// What a draft needs to go on: its name and size, what it answers, and who is in Bcc.
#[tokio::test(start_paused = true)]
async fn an_opened_draft_says_what_it_answers() {
    let raw = message(
        "In-Reply-To: <b@example.org>\nReferences: <a@example.org>\n <b@example.org>\n\
         Content-Type: text/plain\n\nWords\n",
    );
    let bare = message("Content-Type: text/plain\n\nWords\n");
    let huge = format!("X-Long: {}\n", "a ".repeat(2_000_000));
    let huge = message(&(huge + "Content-Type: text/plain\n\nWords\n"));
    let (fake, mailbox, inbox) = with(&[raw.clone(), bare, huge]).await;
    let id_of = |text: &str| my_mail_model::InternetId::new(text).unwrap();
    // By its parts, and then, where the server's words make no sense, as a whole.
    for _ in 0..2 {
        let read = body(&mailbox, &id(&inbox, 1)).await;
        assert!(read.is_whole);
        assert_eq!(read.bcc[0].address.as_str(), "bo@example.org");
        let names = read.names.unwrap();
        assert_eq!(names.internet_id, Some(id_of("<parts@example.org>")));
        assert_eq!(names.in_reply_to, [id_of("<b@example.org>")]);
        let before = [id_of("<a@example.org>"), id_of("<b@example.org>")];
        assert_eq!(names.references, before);
        assert_eq!(names.size, Some(raw.len() as u64));
        fake.inbox(|inbox| {
            inbox.mails[0].parts.as_mut().unwrap().structure = "(NIL)".to_owned();
        });
    }
    let names = body(&mailbox, &id(&inbox, 2)).await.names.unwrap();
    assert!(names.in_reply_to.is_empty() && names.references.is_empty());
    // A header nobody reads to its end: its text is shown, and nothing is written on it.
    let read = body(&mailbox, &id(&inbox, 3)).await;
    assert_eq!((read.names, read.content.trim_end()), (None, "Words"));
}

#[tokio::test(start_paused = true)]
async fn parts_say_what_the_whole_says() {
    let kinds = kinds();
    let (fake, mailbox, inbox) = with(&kinds).await;
    let mut files = Vec::new();
    for (uid, raw) in (1..).zip(&kinds) {
        let one = id(&inbox, uid);
        let (by_parts, whole) = (body(&mailbox, &one).await, as_a_whole(raw));
        assert_eq!(by_parts.content, whole.content, "{uid}");
        assert_eq!(by_parts.is_protected, whole.is_protected, "{uid}");
        files.push(mailbox.attachments(&one).await.unwrap());
    }
    // Where the server's words make no sense, the whole message is read: the same files, and their real sizes.
    for number in 0..kinds.len() {
        fake.inbox(|inbox| {
            inbox.mails[number].parts.as_mut().unwrap().structure = "(NIL)".to_owned();
        });
    }
    for ((uid, raw), files) in (1..).zip(&kinds).zip(&files) {
        let one = id(&inbox, uid);
        assert_eq!(
            body(&mailbox, &one).await,
            as_the_server_has_it(raw),
            "{uid}"
        );
        let whole = mailbox.attachments(&one).await.unwrap();
        assert!(
            names(&whole).ends_with(&names(files)[names(files).len().min(1)..]),
            "{uid}"
        );
        for file in files {
            let own = whole
                .iter()
                .find(|own| own.server_id == file.server_id)
                .unwrap();
            assert_eq!(own.file_name, file.file_name);
            assert!(
                own.size.abs_diff(file.size) <= 3,
                "{uid} {} {}",
                own.size,
                file.size
            );
        }
    }
    // What is signed is shown, and what is encrypted is a file.
    assert_eq!(
        names(&files[5]),
        [
            ("1.1.2.2", "logo.png"),
            ("1.2", "g\u{fc}n.txt"),
            ("1.3", "The other one.eml")
        ]
    );
    assert_eq!(names(&files[6]), []);
    assert_eq!(names(&files[7]), [("2", "encrypted.asc")]);
    assert_eq!(names(&files[8]), [("1", "smime.p7m")]);
    assert_eq!(names(&files[3]), [("1", "a.pdf")]);
    assert_eq!(names(&files[10]), [("2", "x.png")]);
}

/// A part of a random message, on lines without their end.
fn random(dice: &mut impl FnMut(u32) -> u32, depth: u32, out: &mut String) {
    let kind = dice(if depth > 3 { 6 } else { 9 });
    let extra = [
        "",
        "\nContent-Disposition: inline",
        "\nContent-Disposition: attachment; filename=\"f.bin\"",
    ][dice(3) as usize];
    let number = dice(1000);
    match kind {
        0..=2 => write!(out, "Content-Type: text/plain{extra}\n\nplain {number}").unwrap(),
        3 | 4 => write!(out, "Content-Type: text/html{extra}\n\n<i>{number}</i>").unwrap(),
        5 => write!(
            out,
            "Content-Type: image/png{extra}\nContent-ID: <{number}@example.org>\n\
             Content-Transfer-Encoding: base64\n\niVBORw0KGgoAAAAN"
        )
        .unwrap(),
        _ => {
            let subtype = ["mixed", "alternative", "related"][dice(3) as usize];
            let line = format!("b{depth}x{number}");
            writeln!(
                out,
                "Content-Type: multipart/{subtype}; boundary=\"{line}\""
            )
            .unwrap();
            for _ in 0..=dice(3) {
                write!(out, "\n--{line}\n").unwrap();
                random(dice, depth + 1, out);
            }
            write!(out, "\n--{line}--").unwrap();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn whatever_a_message_is_made_of_its_parts_say_what_the_whole_says() {
    let mut dice = dice_of(20_261_223);
    let messages: Vec<Vec<u8>> = (0..150)
        .map(|_| {
            let mut text = String::new();
            random(&mut dice, 0, &mut text);
            message(&(text + "\n"))
        })
        .collect();
    let (_fake, mailbox, inbox) = with(&messages).await;
    for (uid, raw) in (1..).zip(&messages) {
        let text = String::from_utf8_lossy(raw);
        let one = body(&mailbox, &id(&inbox, uid)).await;
        assert_eq!(one, as_the_server_has_it(raw), "{text}");
        // Nothing disappears: what is no text and no other form of it is a file.
        let files = mailbox.attachments(&id(&inbox, uid)).await.unwrap();
        let mime = Mime::read(raw.clone()).unwrap();
        for part in mime.parts().filter(|part| {
            part.disposition() == Some(Disposition::Attachment) && !part.is_multipart()
        }) {
            let number = part.path().unwrap().to_string();
            assert!(
                files.iter().any(|file| file.server_id.as_str() == number),
                "{number} of {text}"
            );
        }
    }
}

/// A file that takes so many bytes.
struct Full(usize);

impl AsyncWrite for Full {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.0 < bytes.len() {
            return Poll::Ready(Err(std::io::ErrorKind::StorageFull.into()));
        }
        self.0 -= bytes.len();
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// A message with a file of 700,000 bytes, in base64, and the file.
fn large() -> (Vec<u8>, Vec<u8>) {
    let line = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ejAxMjM0\n";
    let count = 12_280;
    let file = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz01234".repeat(count);
    let raw = message(&format!(
        "Content-Type: multipart/mixed; boundary=\"a\"\n\n--a\n\nSee the file\n--a\n\
         Content-Type: application/zip; name=\"big.zip\"\nContent-Disposition: attachment\n\
         Content-Transfer-Encoding: base64\n\n{}--a--\n",
        line.repeat(count)
    ));
    (raw, file)
}

#[tokio::test(start_paused = true)]
async fn a_file_is_written_as_it_arrives() {
    let (raw, file) = large();
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    let one = id(&inbox, 1);
    let files = mailbox.attachments(&one).await.unwrap();
    assert!(files[0].size.abs_diff(file.len() as u64) < 10);
    let zip = files[0].server_id.clone();
    let mut told = Vec::new();
    let mut out = Vec::new();
    let size = mailbox
        .download(&one, Some(&zip), &mut out, 1_000_000, |now| told.push(now))
        .await
        .unwrap();
    assert_eq!((size, &out), (file.len() as u64, &file));
    assert!(told.len() > 2 && told.is_sorted_by_key(|now| now.received));
    assert!(
        told.iter()
            .all(|now| now.total.is_some_and(|total| total >= now.received))
    );
    assert_eq!(told.last().unwrap().received, size);

    out.clear();
    let size = mailbox
        .download(&one, None, &mut out, 10_000_000, |_| ())
        .await
        .unwrap();
    assert_eq!((size, &out), (raw.len() as u64, &raw));

    // Too large, a full disk, and a connection that breaks: never the end of a file.
    let error = mailbox
        .download(&one, Some(&zip), &mut out, 300_000, |_| ())
        .await
        .unwrap_err();
    assert!(
        matches!(error, DownloadError::TooLarge { limit: 300_000 }),
        "{error:?}"
    );
    let error = mailbox
        .download(&one, Some(&zip), &mut Full(200_000), 1_000_000, |_| ())
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::Write(_)), "{error:?}");
    fake.trick(&format!("BODY.PEEK[{zip}]<262144"), Trick::Cut);
    let error = mailbox
        .download(&one, Some(&zip), &mut out, 1_000_000, |_| ())
        .await
        .unwrap_err();
    let DownloadError::Provider(error) = error else {
        panic!("{error:?}")
    };
    assert_eq!(error.kind(), ErrorKind::Offline);

    // The same from a server that cannot describe it.
    fake.inbox(|inbox| inbox.mails[0].parts.as_mut().unwrap().structure = "(NIL)".to_owned());
    out.clear();
    mailbox
        .download(&one, Some(&zip), &mut out, 1_000_000, |_| ())
        .await
        .unwrap();
    assert_eq!(out, file);
    let error = mailbox
        .download(&one, Some(&zip), &mut out, 1_000, |_| ())
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::TooLarge { limit: 1_000 }));
}

#[tokio::test(start_paused = true)]
async fn what_is_gone_is_said_to_be_gone() {
    let fake = Fake::with_mails(PLAIN, 3);
    let (mailbox, holder, inbox) = ready(&fake).await;
    fake.inbox(|inbox| {
        inbox.remove(1);
        inbox.flag(2, "\\Deleted", true);
    });
    let mut out = Vec::new();
    for gone in [id(&inbox, 1), id(&inbox, 2), "AAMk".parse().unwrap()] {
        assert_eq!(mailbox.body(&gone).await.unwrap(), None);
        let error = mailbox.attachments(&gone).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound);
        let error = mailbox
            .download(&gone, None, &mut out, 1_000, |_| ())
            .await
            .unwrap_err();
        assert!(
            matches!(error, DownloadError::Provider(error) if error.kind() == ErrorKind::NotFound)
        );
    }
    let here = id(&inbox, 3);
    for none in ["2", "1.1", "x"] {
        let none: ServerId = none.parse().unwrap();
        let error = mailbox
            .download(&here, Some(&none), &mut out, 1_000, |_| ())
            .await
            .unwrap_err();
        assert!(
            matches!(error, DownloadError::Provider(error) if error.kind() == ErrorKind::NotFound)
        );
    }
    assert_eq!(out, Vec::<u8>::new());
    // A part that will not come is not an empty text.
    fake.trick(
        "BODY.PEEK[1]",
        Trick::Say("* 1 FETCH (UID 3 BODY[1] NIL)\r\n{tag} OK done\r\n".to_owned()),
    );
    fake.trick(
        "BODY.PEEK[]",
        Trick::Say("* 1 FETCH (UID 3 BODY[] NIL)\r\n{tag} OK done\r\n".to_owned()),
    );
    assert_eq!(
        mailbox.body(&here).await.unwrap_err().kind(),
        ErrorKind::ServiceUnavailable
    );
    assert_eq!(body(&mailbox, &here).await.content, "Hello number 3\r\n");
    // Another numbering says nothing of the message.
    fake.inbox(|inbox| inbox.validity = 8);
    let mailbox = {
        let again = super::mailbox(&fake).await;
        again.paths().renew(holder.paths.clone());
        again
    };
    assert_eq!(
        mailbox.body(&here).await.unwrap_err().kind(),
        ErrorKind::CursorExpired
    );
}

/// Whatever a server answers that is not what was asked for, no file is said to be whole that is not, and no text is another's.
#[tokio::test(start_paused = true)]
async fn an_answer_that_is_not_the_one_asked_for_is_never_a_file() {
    let text = "0123456789".repeat(20);
    let raw = message(&format!(
        "Content-Type: multipart/mixed; boundary=\"a\"\n\n--a\n\nWords\n--a\n\
         Content-Type: application/octet-stream; name=\"a.bin\"\nContent-Disposition: attachment\n\n{text}\n--a--\n"
    ));
    let (fake, mailbox, inbox) = with(&[raw.clone(), raw]).await;
    let one = id(&inbox, 1);
    let file: ServerId = "2".parse().unwrap();
    let get = async || {
        let mut out = Vec::new();
        let done = mailbox
            .download(&one, Some(&file), &mut out, 1_000, |_| ())
            .await;
        (done, String::from_utf8(out).unwrap())
    };
    let say = |line: &str| Trick::Say(format!("{line}\r\n{{tag}} OK done\r\n"));
    for other in [
        // Another part, another message, another place in it, and nothing at all.
        "* 1 FETCH (UID 1 BODY[1]<0> {5}\r\nWords)",
        "* 2 FETCH (UID 2 BODY[2]<0> {5}\r\n01234)",
        "* 1 FETCH (UID 1 BODY[2]<7> {5}\r\n01234)",
        "* 1 FETCH (UID 1 BODY[2] NIL)",
        "* 1 FETCH (UID 1 FLAGS ())",
        "* OK",
    ] {
        fake.trick("BODY.PEEK[2]<0", say(other));
        let (done, out) = get().await;
        match done {
            // It was in the whole message.
            Ok(_) => assert_eq!(out, text, "{other}"),
            Err(DownloadError::Provider(error)) => {
                assert_ne!(error.kind(), ErrorKind::NotFound, "{other}");
                assert_eq!(out, "", "{other}");
            }
            Err(error) => panic!("{other}: {error:?}"),
        }
        fake.trick(
            "BODY.PEEK[1]<0",
            say(&other
                .replace("[2]", "[x]")
                .replace("[1]", "[2]")
                .replace("[x]", "[1]")),
        );
        if let Ok(body) = mailbox.body(&one).await {
            assert_eq!(body.unwrap().content, "Words", "{other}");
        }
    }
    // Less at once than was asked for: the rest is fetched too, and the end is where nothing comes any more.
    fake.trick(
        "BODY.PEEK[2]<0",
        say("* 1 FETCH (UID 1 BODY[2]<0> {10}\r\n0123456789)"),
    );
    let (done, out) = get().await;
    assert_eq!((done.unwrap(), out), (200, text.clone()));
    // It ends early, which is no end of the file: the rest is in the whole message.
    for end in ["BODY[2]<10> \"\"", "BODY[2] NIL"] {
        fake.trick(
            "BODY.PEEK[2]<0",
            say("* 1 FETCH (UID 1 BODY[2]<0> {10}\r\n0123456789)"),
        );
        fake.trick("BODY.PEEK[2]<10", say(&format!("* 1 FETCH (UID 1 {end})")));
        let (done, out) = get().await;
        assert_eq!((done.unwrap(), out.as_str()), (200, text.as_str()), "{end}");
    }
    assert_eq!(get().await.1, text);
    assert_eq!(body(&mailbox, &one).await.content, "Words");
}

/// A message that goes while it is read is gone, whatever came of it by then.
#[tokio::test(start_paused = true)]
async fn a_message_that_goes_while_it_is_read_is_gone() {
    let (raw, _) = large();
    for removes in [true, false] {
        let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
        let one = id(&inbox, 1);
        let file: ServerId = "2".parse().unwrap();
        let mut out = Vec::new();
        let error = mailbox
            .download(&one, Some(&file), &mut out, 10_000_000, |_| {
                fake.inbox(|inbox| {
                    if removes {
                        inbox.remove(1);
                    } else {
                        // It is marked by another program, and can still be read to its end.
                        inbox.flag(1, "\\Deleted", true);
                    }
                });
            })
            .await;
        if removes {
            let Err(DownloadError::Provider(error)) = error else {
                panic!("{error:?}");
            };
            assert_eq!(error.kind(), ErrorKind::NotFound);
        } else {
            assert_eq!(error.unwrap(), out.len() as u64);
        }
        assert_eq!(mailbox.body(&one).await.unwrap(), None);
    }
}

/// Whoever closes the window ends the download, and the next one is whole.
#[tokio::test(start_paused = true)]
async fn a_download_that_was_ended_harms_no_other() {
    let (raw, file) = large();
    let (fake, mailbox, inbox) = with(&[raw]).await;
    let one = id(&inbox, 1);
    // A server that refuses more, so none may be left behind.
    fake.state().most_connections = 3;
    let zip: ServerId = "2".parse().unwrap();
    for _ in 0..10 {
        let (began, begins) = tokio::sync::oneshot::channel();
        let mut began = Some(began);
        let mut out = Vec::new();
        let download = mailbox.download(&one, Some(&zip), &mut out, 10_000_000, |_| {
            began.take().map(|began| began.send(()));
        });
        tokio::select! {
            biased;
            _ = begins => {}
            done = download => panic!("{done:?}"),
        }
        // The server hears that the connection was closed.
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    let mut out = Vec::new();
    mailbox
        .download(&one, Some(&zip), &mut out, 10_000_000, |_| ())
        .await
        .unwrap();
    assert_eq!(out, file);
}

/// A server that fails at a part, as at a charset it does not know, still has the message.
#[tokio::test(start_paused = true)]
async fn what_is_refused_in_parts_is_read_from_the_whole() {
    let raw = message(LETTER);
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    let one = id(&inbox, 1);
    let no = || Trick::Say("{tag} NO what charset is that\r\n".to_owned());
    fake.trick("BODY.PEEK[1.2.1]", no());
    assert_eq!(body(&mailbox, &one).await, as_the_server_has_it(&raw));
    let file: ServerId = "2".parse().unwrap();
    let mut out = Vec::new();
    let mut told = Vec::new();
    fake.trick("BODY.PEEK[2]", no());
    let done = mailbox.download(&one, Some(&file), &mut out, 1_000, |now| told.push(now));
    assert_eq!(done.await.unwrap(), 18);
    assert_eq!(out, b"A file and no text");
    assert_eq!(told.last().unwrap().received, 18);
    // Both are refused: that is said, and nothing is written.
    out.clear();
    fake.trick("BODY.PEEK[2]", no());
    fake.trick("BODY.PEEK[]", no());
    let done = mailbox.download(&one, Some(&file), &mut out, 1_000, |_| ());
    assert!(matches!(done.await, Err(DownloadError::Provider(_))));
    assert_eq!(out, Vec::<u8>::new());
    // Too large to be read whole: the refusal stands.
    fake.trick("BODY.PEEK[1.2.1]", no());
    fake.trick(
        "RFC822.SIZE",
        Trick::Swap("RFC822.SIZE ", "RFC822.SIZE 9000"),
    );
    assert!(mailbox.body(&one).await.is_err());
}

/// Every copy of a file and a text the server gives ends early, in the part and in the message.
fn ends_early(fake: &Fake, section: &str, length: usize) {
    fake.inbox(|inbox| {
        let mail = &mut inbox.mails[0];
        let part = mail
            .parts
            .as_mut()
            .unwrap()
            .sections
            .get_mut(section)
            .unwrap();
        let start = mail
            .raw
            .windows(part.len())
            .position(|bytes| bytes == part.as_slice())
            .unwrap();
        mail.said_size = Some(mail.raw.len());
        mail.raw.truncate(start + length);
        part.truncate(length);
    });
}

fn with_a_file(encoding: &str, text: &str) -> Vec<u8> {
    message(&format!(
        "Content-Type: multipart/mixed; boundary=\"a\"\n\n--a\n\nWords and more words\n--a\n\
         Content-Type: application/octet-stream; name=\"a.bin\"\nContent-Disposition: attachment\n\
         Content-Transfer-Encoding: {encoding}\n\n{text}\n--a--\n"
    ))
}

async fn save_as(
    mailbox: &ImapMailbox,
    one: &ServerId,
    file: Option<&str>,
) -> (Result<u64, DownloadError>, Vec<u8>) {
    let file: Option<ServerId> = file.map(|file| file.parse().unwrap());
    let mut out = Vec::new();
    let done = mailbox
        .download(one, file.as_ref(), &mut out, 1_000_000, |_| ())
        .await;
    (done, out)
}

#[tokio::test(start_paused = true)]
async fn a_file_that_ends_early_is_never_called_whole() {
    for (encoding, text) in [
        ("8bit", "0123456789".repeat(20)),
        ("base64", "QUJD".repeat(50)),
    ] {
        let raw = with_a_file(encoding, &text);
        let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
        let one = id(&inbox, 1);
        ends_early(&fake, "2", 10);
        for file in [Some("2"), None] {
            for _ in 0..2 {
                let (done, _) = save_as(&mailbox, &one, file).await;
                let Err(DownloadError::Provider(error)) = done else {
                    panic!("{file:?}: {done:?}");
                };
                // It can be tried again, and is not said to be gone.
                assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
            }
        }
        // The server is well again.
        fake.inbox(|inbox| {
            inbox.mails[0].parts = Some(parts(&raw));
            inbox.mails[0].raw.clone_from(&raw);
        });
        let (done, out) = save_as(&mailbox, &one, None).await;
        assert_eq!((done.unwrap(), out), (raw.len() as u64, raw.clone()));
        assert!(save_as(&mailbox, &one, Some("2")).await.0.is_ok());
    }
}

/// Only the part ends early: what was written stays, and the rest comes from the whole message, decoded without a seam.
#[tokio::test(start_paused = true)]
async fn the_rest_of_a_file_comes_from_the_whole_message() {
    for (encoding, text, decoded) in [
        ("8bit", "0123456789".repeat(20), "0123456789".repeat(20)),
        ("base64", "QUJD".repeat(50), "ABC".repeat(50)),
        ("quoted-printable", "=41B".repeat(50), "AB".repeat(50)),
    ] {
        for length in [0, 1, 6, 9, 10, 199] {
            let (fake, mailbox, inbox) = with(&[with_a_file(encoding, &text)]).await;
            fake.inbox(|inbox| {
                let parts = inbox.mails[0].parts.as_mut().unwrap();
                parts.sections.get_mut("2").unwrap().truncate(length);
            });
            let (done, out) = save_as(&mailbox, &id(&inbox, 1), Some("2")).await;
            assert_eq!(done.unwrap(), decoded.len() as u64, "{encoding} {length}");
            assert_eq!(
                String::from_utf8(out).unwrap(),
                decoded,
                "{encoding} {length}"
            );
        }
    }
    // Another file than the one that began.
    let (fake, mailbox, inbox) = with(&[with_a_file("8bit", &"0123456789".repeat(20))]).await;
    fake.inbox(|inbox| {
        let parts = inbox.mails[0].parts.as_mut().unwrap();
        *parts.sections.get_mut("2").unwrap() = b"9999".to_vec();
    });
    let (done, _) = save_as(&mailbox, &id(&inbox, 1), Some("2")).await;
    assert!(matches!(done, Err(DownloadError::Provider(_))), "{done:?}");
}

/// Some servers only guess how long a message is.
#[tokio::test(start_paused = true)]
async fn a_wrong_size_does_not_make_a_message_shorter_or_impossible() {
    let raw = with_a_file("8bit", &"0123456789".repeat(20));
    for said in [1, raw.len() - 1, raw.len() + 1, 100_000] {
        let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
        fake.inbox(|inbox| inbox.mails[0].said_size = Some(said));
        let one = id(&inbox, 1);
        let (done, out) = save_as(&mailbox, &one, None).await;
        assert_eq!(
            (done.unwrap(), out),
            (raw.len() as u64, raw.clone()),
            "{said}"
        );
        // Its parts are guessed as well: the message still ends as one does.
        fake.inbox(|inbox| {
            let parts = inbox.mails[0].parts.as_mut().unwrap();
            parts.structure = parts.structure.replace(" 200 ", " 900 ");
        });
        let (done, out) = save_as(&mailbox, &one, None).await;
        assert_eq!(
            (done.unwrap(), out),
            (raw.len() as u64, raw.clone()),
            "{said}"
        );
        let (done, out) = save_as(&mailbox, &one, Some("2")).await;
        assert_eq!((done.unwrap(), out.len()), (200, 200), "{said}");
    }
    // A server that gives little at once and names too small a size.
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    fake.inbox(|inbox| inbox.mails[0].said_size = Some(5));
    let start = String::from_utf8(raw[..10].to_vec()).unwrap();
    fake.trick(
        "BODY.PEEK[]<0",
        Trick::Say(format!(
            "* 1 FETCH (UID 1 BODY[]<0> {{10}}\r\n{start})\r\n{{tag}} OK done\r\n"
        )),
    );
    assert_eq!(save_as(&mailbox, &id(&inbox, 1), None).await.1, raw);
}

#[tokio::test(start_paused = true)]
async fn a_text_that_ends_early_is_shown_and_said_not_to_be_all() {
    let raw = with_a_file("8bit", "0123456789");
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    let one = id(&inbox, 1);
    assert!(body(&mailbox, &one).await.is_whole);
    // The part alone: the whole message has all of it.
    fake.inbox(|inbox| {
        let parts = inbox.mails[0].parts.as_mut().unwrap();
        parts.sections.get_mut("1").unwrap().truncate(5);
    });
    let read = body(&mailbox, &one).await;
    assert_eq!(
        (read.content.as_str(), read.is_whole),
        ("Words and more words", true)
    );
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    let one = id(&inbox, 1);
    ends_early(&fake, "1", 5);
    let read = body(&mailbox, &one).await;
    assert_eq!((read.content.as_str(), read.is_whole), ("Words", false));
    // Nothing came at all: that is no text to show.
    fake.inbox(|inbox| {
        let parts = inbox.mails[0].parts.as_mut().unwrap();
        parts.sections.get_mut("1").unwrap().clear();
    });
    assert!(mailbox.body(&one).await.is_err());
}

/// A message without parts has no line that closes it: its header and its text have to be there.
#[tokio::test(start_paused = true)]
async fn a_message_of_one_text_is_held_against_its_header() {
    let raw = message(
        "X-Long: a line the list does not ask for, and longer than the text\n\n0123456789\n",
    );
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    let one = id(&inbox, 1);
    fake.inbox(|inbox| inbox.mails[0].said_size = Some(raw.len() + 50));
    assert_eq!(save_as(&mailbox, &one, None).await.1, raw);
    fake.inbox(|inbox| inbox.mails[0].raw.truncate(raw.len() - 3));
    let (done, _) = save_as(&mailbox, &one, None).await;
    assert!(matches!(done, Err(DownloadError::Provider(_))), "{done:?}");
}

/// A mail with an invitation as another form of its text, with this in the header and with this text.
fn invites(header: &str, calendar: &str) -> Vec<u8> {
    message(&format!(
        "{header}Content-Type: multipart/alternative; boundary=\"alt\"\n\n--alt\nContent-Type: text/plain\n\n\
         Please come\n--alt\n{calendar}\n--alt--\n"
    ))
}

const CALENDAR: &str = "Content-Type: text/calendar; charset=iso-8859-9; method=REQUEST\n\
    Content-Transfer-Encoding: quoted-printable\n\nSUMMARY:=DDzmir";

#[tokio::test(start_paused = true)]
async fn an_invitation_comes_with_the_text() {
    let (fake, mailbox, inbox) = with(&[invites("", CALENDAR)]).await;
    let one = id(&inbox, 1);
    let read = body(&mailbox, &one).await;
    assert_eq!(read.content, "Please come");
    let invitation = read.invitation.unwrap();
    assert!(invitation.is_whole);
    // Nothing proves who sent it: the usual case.
    assert_eq!(invitation.sender, SenderCheck::Unknown);
    let [calendar] = invitation.parts.as_slice() else {
        panic!("{invitation:?}");
    };
    assert_eq!(calendar.method, "REQUEST");
    assert_eq!(calendar.text, "SUMMARY:\u{130}zmir");
    // It is a file only for whoever asks for it as one.
    assert_eq!(calendar.file.server_id.as_str(), "2");
    assert_eq!(calendar.file.media_type, "text/calendar");
    assert_eq!(mailbox.attachments(&one).await.unwrap(), []);
    assert_eq!(fake.count("BODY.PEEK[2]"), 1);
    let shown = format!("{invitation:?}");
    assert!(!shown.contains("zmir") && !shown.contains("SUMMARY"));
}

#[tokio::test(start_paused = true)]
async fn what_is_no_invitation_is_not_fetched() {
    let nested = format!("Content-Type: message/rfc822\n\nSubject: x\n{CALENDAR}");
    let signed = format!(
        "Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=\"sig\"\n\n--sig\n\
         {CALENDAR}\n--sig\nContent-Type: application/pgp-signature\n\nxx\n--sig--"
    );
    let raws: Vec<Vec<u8>> = [
        CALENDAR.replace("; method=REQUEST", ""),
        CALENDAR.replace("text/calendar", "application/ics"),
        CALENDAR.replace("SUMMARY:=DDzmir", ""),
        nested,
        signed,
    ]
    .iter()
    .map(|calendar| invites("", calendar))
    .collect();
    let (fake, mailbox, inbox) = with(&raws).await;
    for uid in 1..=5 {
        let read = body(&mailbox, &id(&inbox, uid)).await;
        assert_eq!(read.invitation, None, "{uid}");
        assert_eq!(read.content, "Please come");
    }
    assert_eq!(fake.count("BODY.PEEK[2"), 0);
}

#[tokio::test(start_paused = true)]
async fn an_invitation_that_is_too_large_is_a_file() {
    let large = CALENDAR.replace("=DDzmir", &"a".repeat(4 * 1024 * 1024));
    let two = format!("{CALENDAR}\n--alt\n{large}");
    let (fake, mailbox, inbox) = with(&[invites("", &two)]).await;
    let invitation = body(&mailbox, &id(&inbox, 1)).await.invitation.unwrap();
    assert!(invitation.is_whole);
    assert_eq!(invitation.parts.len(), 1);
    assert_eq!(fake.count("BODY.PEEK[3]"), 0);
}

#[tokio::test(start_paused = true)]
async fn an_invitation_that_is_refused_is_looked_for_in_the_whole() {
    let raw = invites("", CALENDAR);
    let (fake, mailbox, inbox) = with(std::slice::from_ref(&raw)).await;
    let one = id(&inbox, 1);
    let no = || Trick::Say("{tag} NO not this one\r\n".to_owned());
    fake.trick("BODY.PEEK[2]", no());
    assert_eq!(body(&mailbox, &one).await, as_the_server_has_it(&raw));
    // Nowhere to be had: the text is shown, and it is known that something is missing.
    fake.trick("BODY.PEEK[2]", no());
    fake.trick("BODY.PEEK[]", no());
    let read = body(&mailbox, &one).await;
    assert_eq!(
        (read.content.as_str(), read.is_whole),
        ("Please come", true)
    );
    let invitation = read.invitation.unwrap();
    assert!(invitation.parts.is_empty() && !invitation.is_whole);
}

#[tokio::test(start_paused = true)]
async fn who_sent_an_invitation_is_looked_at() {
    let forged = "Authentication-Results: 127.0.0.1; dmarc=pass header.from=example.org\n";
    let raws = [
        invites(forged, CALENDAR),
        invites("From: Eve <eve@example.net>\n", CALENDAR),
    ];
    let (_fake, mailbox, inbox) = with(&raws).await;
    let mut said = Vec::new();
    for uid in 1..=2 {
        let read = body(&mailbox, &id(&inbox, uid)).await;
        said.push(read.invitation.unwrap().sender);
    }
    assert_eq!(said, [SenderCheck::Unknown, SenderCheck::Failed]);
}

#[test]
fn a_header_without_its_end_proves_nothing() {
    let found = |sender| {
        Some(crate::reading::MailInvitation {
            parts: Vec::new(),
            sender,
            is_whole: true,
        })
    };
    let known = |sender, is_header_whole| {
        crate::imap::reading::known_of(found(sender), true, is_header_whole)
    };
    for sender in [
        SenderCheck::Checked,
        SenderCheck::Unknown,
        SenderCheck::Failed,
    ] {
        assert_eq!(known(sender, true), found(sender));
    }
    assert_eq!(
        known(SenderCheck::Checked, false),
        found(SenderCheck::Unknown)
    );
    assert_eq!(
        known(SenderCheck::Failed, false),
        found(SenderCheck::Failed)
    );
    assert_eq!(crate::imap::reading::known_of(None, true, false), None);
}
