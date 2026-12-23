//! Healthy mailboxes as mail programs write them are never called damaged, and of real damage a good part is noticed.
#![allow(clippy::unwrap_used, clippy::panic)]
// The numbers it measures are its result.
#![allow(clippy::print_stdout)]

mod common;

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;

use common::{look, open, put};
use my_mail_import::{What, Why};

/// A number from outside, for measuring: `IMPORT_SEED` begins elsewhere, `IMPORT_DAMAGES` is how often each kind of damage
/// is done. The numbers in ARCHITECTURE are those of 500.
fn number(name: &str, otherwise: usize) -> usize {
    let value = std::env::var(name).ok();
    value.and_then(|own| own.parse().ok()).unwrap_or(otherwise)
}

/// The same numbers every time.
struct Dice(u64);

impl Dice {
    fn new(start: u64) -> Self {
        Self(start + 1_000_003 * number("IMPORT_SEED", 0) as u64)
    }

    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 11) % end as u64).unwrap()
    }

    /// Whether something happens that happens so many times in a hundred.
    fn is(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn one<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writer {
    Thunderbird,
    Takeout,
    Mutt,
    Apple,
    Procmail,
}

const WRITERS: [Writer; 5] = [
    Writer::Thunderbird,
    Writer::Takeout,
    Writer::Mutt,
    Writer::Apple,
    Writer::Procmail,
];

/// The fields of a message, folded in the ways servers do it.
fn fields(dice: &mut Dice, index: usize) -> String {
    let fold = dice.one(&["\n\t", "\n ", "\n        "]);
    let mut own = format!(
        "Return-Path: <mara@example.com>\nReceived: from mx.example.com (mx.example.com [192.0.2.1]){fold}by in.example.com \
         with ESMTPS id {index}{fold}for <alex@example.org>;{fold}Mon, 3 Mar 2014 10:12:00 +0000 (UTC)\n"
    );
    if dice.is(50) {
        let _ = writeln!(
            own,
            "Received: by 192.0.2.7 with SMTP id q7;{fold}Mon, 03 Mar 2014 10:11:59 +0000"
        );
    }
    if dice.is(40) {
        let _ = writeln!(
            own,
            "DKIM-Signature: v=1; a=rsa-sha256; d=example.com;{fold}h=from:to;{fold}b=dGV4dA=="
        );
    }
    if dice.is(10) {
        // Written on one line of its own by Exchange and by Lotus Notes.
        let _ = writeln!(own, "X-Date:{fold}Mon Mar  3 10:12:00 2014");
    }
    let subject = dice.one(&[
        "Offer",
        "From here on",
        "Re: Mon Mar 3 10:12:00 2014",
        "=?UTF-8?Q?B=C3=BCro?=",
    ]);
    let _ = write!(
        own,
        "From: Mara <mara@example.com>\nTo: alex@example.org\nSubject: {subject} {index}\nDate: Mon, 3 Mar 2014 10:12:00 +0000\n\
         Message-ID: <{index}@example.com>\n"
    );
    own
}

/// Something people write.
fn text(dice: &mut Dice, index: usize) -> String {
    let mut own = format!("Dear Alex,\n\nthis is number {index}.\n");
    for _ in 0..dice.below(4) {
        own += dice.one(&[
            "\nFrom here on it is easy.\n",
            "\nFrom Monday\nTo: Friday\nSubject: holidays\n",
            "\n> From mara@example.com Mon Mar  3 10:12:00 2014\n> Subject: x\n> From: y\n",
            "\n-----Original Message-----\nFrom: Mara\nSent: Monday, March 3, 2014 10:12 AM\nTo: Alex\nSubject: x\n\nyes\n",
            "\nOn Mon Mar  3 10:12:00 2014 mara@example.com wrote:\nFrom: x\nTo: y\nSubject: z\n",
            "\nOn Monday, 3 March 2014 at 10:12, Mara wrote:\nSubject: y\n",
            "\n2014-03-03 10:12 meeting 2014\nTo: all\nDate: soon\n",
            "\ncommit 1f2e3d\nAuthor: Mara <mara@example.com>\nDate:   Mon Mar 3 10:12:00 2014 +0000\n\n    text\n",
            "\nStarts 10:12 on 3 March 2014\nX-Note: y\nDate: x\n",
            "\nForm alex@example.org\nSubject: a word that is nearly another\nTo: x\n",
            "\nFrom mara@example.com on Mon Mar 3\nTo: Alex\nSubject: x\n",
            "\nFrom Mon Mar 3 on\nTo: x\nDate: y\n",
            "\nJust\nsome\n\n\n\nlines\n",
        ]);
    }
    for _ in 0..dice.below(12) {
        own += "And one more line of text that has the usual length of a line in a mail.\n";
    }
    own
}

/// What is in a message: more fields, and the text after them.
fn body(dice: &mut Dice, index: usize) -> (String, Vec<u8>) {
    let of = |own: &str| own.as_bytes().to_vec();
    let kind = dice.below(10);
    let boundary = format!("=_b{index}");
    let parts = format!("Content-Type: multipart/mixed;\n\tboundary=\"{boundary}\"\n");
    match kind {
        0..=3 => (String::new(), of(&text(dice, index))),
        // Nothing, or nothing but an empty line.
        4 => (String::new(), of(dice.one(&["", "\n"]))),
        5 => {
            let (header, inner) = (fields(dice, index), text(dice, index));
            let mail = format!(
                "--{boundary}\n\nsee below\n--{boundary}\nContent-Type: message/rfc822\n\n{header}\n{inner}\n--{boundary}--\n"
            );
            (parts, of(&mail))
        }
        6 => {
            let (inner, end) = (text(dice, index), dice.one(&["", "\nSent by a list.\n"]));
            let mail = format!(
                "--{boundary}\nContent-Type: multipart/alternative; boundary=in{index}\n\n--in{index}\n\n{inner}\n--in{index}\n\
                 Content-Type: text/html\n\n<p>x</p>\n--in{index}--\n\n--{boundary}--\n{end}"
            );
            (parts, of(&mail))
        }
        7 => {
            let lines =
                "dGhpcyBpcyBhIHBhcnQgb2YgYSBmaWxlIHRoYXQgaXMgbG9uZ2VyIHRoYW4gb25lIGxpbmU=\n";
            let file = lines.repeat(1 + dice.below(60));
            let head = "Content-Transfer-Encoding: base64\n\n";
            (
                parts,
                of(&format!("--{boundary}\n{head}{file}\n--{boundary}--\n")),
            )
        }
        8 => {
            // A file as it is: every byte but zero.
            let mut mail = of(&format!(
                "--{boundary}\nContent-Transfer-Encoding: binary\n\n"
            ));
            for _ in 0..dice.below(6000) {
                mail.push(u8::try_from(1 + dice.below(255)).unwrap());
            }
            mail.extend([0xff; 100]);
            mail.extend(of(&format!("\n--{boundary}--\n")));
            (parts, mail)
        }
        _ => (
            "Content-Transfer-Encoding: 8bit\n".to_owned(),
            b"Gr\xfc\xdfe aus K\xf6ln\n\xc3\xa7\xc3\xb6p\n".to_vec(),
        ),
    }
}

/// A mailbox with so many messages, as this program writes it.
fn mailbox(dice: &mut Dice, writer: Writer, count: usize) -> Vec<u8> {
    let mut all = Vec::new();
    // Mail that was imported or edited by hand: the last one ends as it likes. Those that only add to a file never do.
    let is_loose = matches!(
        writer,
        Writer::Thunderbird | Writer::Takeout | Writer::Apple
    ) && dice.is(30);
    for index in 0..count {
        let (more, mut body) = body(dice, index);
        let mut header = fields(dice, index);
        // The length the sender's server wrote, long ago.
        if writer != Writer::Mutt && dice.is(15) {
            let _ = writeln!(header, "Content-Length: {}", dice.below(90_000));
        }
        header += &more;
        let date = "Mon Mar  3 10:12:00 2014";
        let (line, top) = match writer {
            Writer::Thunderbird => (
                format!("From - {date}"),
                "X-Mozilla-Status: 0001\nX-Mozilla-Status2: 00000000\nX-Mozilla-Keys:            \n",
            ),
            Writer::Takeout => (
                format!("From {}@xxx Mon Mar 03 10:12:00 +0000 2014", 1482 + index),
                "X-GM-THRID: 1482\nX-Gmail-Labels: Inbox,Opened\n",
            ),
            _ => (format!("From mara@example.com {date}"), ""),
        };
        if writer == Writer::Mutt {
            let lines = body.split(|byte| *byte == b'\n').count() - 1;
            let _ = write!(
                header,
                "Status: RO\nContent-Length: {}\nLines: {lines}\n",
                body.len()
            );
        } else {
            // All but mutt mark such lines.
            body = marked(&body);
        }
        all.extend(format!("{line}\n{top}{header}\n").bytes());
        all.extend(body);
        all.push(b'\n');
    }
    if is_loose {
        let ends = 1 + dice.below(2);
        for _ in 0..ends {
            all.pop_if(|byte| *byte == b'\n');
        }
    }
    if matches!(writer, Writer::Thunderbird | Writer::Takeout) && dice.is(50) {
        let lines = all.split_inclusive(|byte| *byte == b'\n');
        let lines = lines.map(|line| match line.strip_suffix(b"\n") {
            Some(line) => [line, b"\r\n"].concat(),
            None => line.to_vec(),
        });
        all = lines.collect::<Vec<_>>().concat();
    }
    all
}

fn marked(body: &[u8]) -> Vec<u8> {
    let lines = body.split_inclusive(|byte| *byte == b'\n');
    let lines = lines.map(|line| {
        let mark: &[u8] = if line.starts_with(b"From ") {
            b">"
        } else {
            b""
        };
        [mark, line].concat()
    });
    lines.collect::<Vec<_>>().concat()
}

/// What came of a mailbox.
struct Out {
    messages: Vec<Vec<u8>>,
    /// What the person is told of damage.
    damage: Vec<String>,
    is_noted: bool,
}

async fn bring(path: &Path) -> Out {
    let mut source = open(&[path]).await;
    let seen = look(&mut source).await;
    let left_out = seen.losses.left_out.iter();
    let mut damage = left_out
        .filter(|own| !matches!(own.what, What::Aside(_) | What::Files))
        .map(|own| format!("{:?}", own.what))
        .collect::<Vec<_>>();
    let mut messages = Vec::new();
    for entry in &seen.entries {
        let (_, losses, bytes) = common::read(&mut source, entry).await;
        let told = losses.iter().filter(|loss| loss.what != Why::Date);
        damage.extend(told.map(|loss| format!("{:?}", loss.what)));
        messages.push(bytes);
    }
    Out {
        messages,
        damage,
        is_noted: !seen.record.notes().is_empty(),
    }
}

#[tokio::test]
async fn no_healthy_mailbox_is_called_damaged() {
    let folder = tempfile::tempdir().unwrap();
    let mut dice = Dice::new(0x9e37_79b9);
    let (mut alarms, mut notes) = (0, 0);
    for index in 0..2000 {
        let writer = WRITERS[index % WRITERS.len()];
        let count = 1 + dice.below(12);
        let path = put(folder.path(), "a.mbox", mailbox(&mut dice, writer, count));
        let out = bring(&path).await;
        assert_eq!(out.messages.len(), count, "{index} {writer:?}");
        if !out.damage.is_empty() {
            println!("{index} {writer:?} {count}: {:?}", out.damage);
            alarms += 1;
        }
        notes += usize::from(out.is_noted);
    }
    println!("of 2000 healthy mailboxes {alarms} are called damaged, {notes} have a note");
    assert_eq!(alarms, 0);
}

/// What happens to a file.
#[derive(Debug, Clone, Copy)]
enum Harm {
    /// Zeros, as a bad disk leaves them.
    Hole,
    /// A copy that was not finished.
    Cut,
    /// A part of another place of the file, or of anything.
    Other,
    /// A part is gone, and what was after it follows at once.
    Gone,
}

#[tokio::test]
async fn real_damage_is_noticed_as_often_as_it_can_be() {
    let folder = tempfile::tempdir().unwrap();
    let mut dice = Dice::new(0x7f4a_7c15);
    for (harm, least) in [
        (Harm::Hole, 100),
        (Harm::Cut, 60),
        (Harm::Other, 0),
        (Harm::Gone, 0),
    ] {
        let (mut real, mut told, mut noted, mut fewer, mut silent) = (0, 0, 0, 0, 0);
        for index in 0..number("IMPORT_DAMAGES", 60) {
            let count = 5 + dice.below(30);
            let mut bytes = mailbox(&mut dice, WRITERS[index % WRITERS.len()], count);
            let path = put(folder.path(), "a.mbox", &bytes);
            let whole = bring(&path).await.messages;
            // Not in the first line: then the file is another one.
            let at = 200 + dice.below(bytes.len() - 200);
            let end = (at + (512 << dice.below(6))).min(bytes.len());
            match harm {
                Harm::Hole => bytes[at..end].fill(0),
                Harm::Cut => bytes.truncate(at),
                Harm::Other if dice.is(50) => {
                    let from = dice.below(bytes.len() - (end - at));
                    bytes.copy_within(from..from + end - at, at);
                }
                Harm::Other => {
                    bytes[at..end].fill_with(|| u8::try_from(1 + dice.below(255)).unwrap());
                }
                Harm::Gone => drop(bytes.drain(at..end)),
            }
            let path = put(folder.path(), "a.mbox", &bytes);
            let out = bring(&path).await;
            let came = out.messages.iter().collect::<HashSet<_>>();
            if whole.iter().all(|own| came.contains(own)) {
                continue;
            }
            real += 1;
            let is_told = !out.damage.is_empty();
            told += usize::from(is_told);
            noted += usize::from(!is_told && out.is_noted);
            let is_fewer = out.messages.len() < count;
            fewer += usize::from(is_fewer);
            silent += usize::from(is_fewer && !is_told);
        }
        println!(
            "{harm:?}: {real} real, {told} told, {noted} only noted; {fewer} with fewer messages, {silent} of them untold"
        );
        assert!(told * 100 >= real * least, "{harm:?}: {told} of {real}");
    }
}
