//! What leaves my-mail in a file that is attached. A message the user sent has its Bcc in their own copy of it; attached to another mail
//! it would tell everybody who else was written to. The user is asked about that ([`hidden_in`]), and what they want taken out is not in the
//! copy that goes ([`WithoutBcc`]). The file itself stays as it is: what a user saves for themselves has all of it.
//!
//! **Both read the header with the same eyes**: whom one of them would leave out is who the other one finds.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use my_mail_mime::Mime;
use my_mail_model::{ClaimedAddress, DisplayName, Mailbox};

/// The fields that name whom the others are not to know of.
const HIDDEN: [&[u8]; 2] = [b"bcc", b"resent-bcc"];

/// A field's name longer than this is none of those. What comes after it is not kept.
const LONGEST: usize = 64;

/// So much of a header is looked at, and as much of what is left out of it: more than any mail program writes.
const MOST: usize = 1024 * 1024;

/// Opens a file the user chose. Only a regular one: anything else may never end.
pub(crate) fn regular(path: &Path) -> io::Result<File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    File::open(path)
}

/// Whether a file is a message, by its name. my-mail's own are called so, also those that are dragged.
pub(crate) fn is_message(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|own| own.eq_ignore_ascii_case("eml"))
}

/// Where in the message it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// In the first bytes of a line of the header, which are held back.
    Name,
    /// Behind them.
    Line,
    /// Past the header.
    Body,
}

/// Reads a message without its Bcc. Every other byte is as it was.
pub(crate) struct WithoutBcc<R> {
    source: BufReader<R>,
    at: At,
    held: Vec<u8>,
    /// The field that is read is left out.
    is_hidden: bool,
    ready: Vec<u8>,
    given: usize,
    /// What was left out, at most [`MOST`] of it: a `Bcc` field for each of those.
    left_out: Vec<u8>,
}

/// People whom an attached message names where its readers see them, and its writer didn't mean them to.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Hidden {
    /// At least one.
    pub(crate) people: Vec<Mailbox>,
    /// The message is signed.
    pub(crate) is_signed: bool,
}

/// Whom a message names in its Bcc. `None` when it is nobody. It reads no further than the header.
pub(crate) fn hidden_in(message: impl Read) -> io::Result<Option<Hidden>> {
    let mut reader = WithoutBcc::new(message);
    let mut header = Vec::new();
    let mut piece = [0; 8 * 1024];
    while reader.at != At::Body {
        let count = reader.read(&mut piece)?;
        if count == 0 {
            break;
        }
        let room = MOST.saturating_sub(header.len()).min(count);
        header.extend_from_slice(&piece[..room]);
    }
    let people = people_in(&reader.left_out);
    Ok((!people.is_empty()).then(|| Hidden {
        people,
        is_signed: is_signed(&header),
    }))
}

/// Everybody in these fields. What nobody can make out is one somebody, by what stands there.
fn people_in(fields: &[u8]) -> Vec<Mailbox> {
    let is_blank = |line: &[u8]| {
        let words = line.strip_prefix(b"Bcc:").unwrap_or(line);
        words.trim_ascii().is_empty()
    };
    if fields.split(|byte| *byte == b'\n').all(is_blank) {
        return Vec::new();
    }
    let mut message = fields.to_vec();
    message.extend_from_slice(b"\r\n\r\n");
    let read = Mime::read(message).ok().map(|mime| mime.message().bcc());
    if let Some(found) = read
        && (!found.mailboxes.is_empty() || !found.groups.is_empty())
    {
        return found.mailboxes;
    }
    let text = String::from_utf8_lossy(fields).replace("Bcc:", " ");
    vec![Mailbox {
        name: DisplayName::new(text.trim()),
        address: ClaimedAddress::new(""),
    }]
}

/// Whether the message with this header is signed as a whole, in either of the two ways.
fn is_signed(header: &[u8]) -> bool {
    let header = header.strip_prefix(b"\xef\xbb\xbf").unwrap_or(header);
    let Ok(mime) = Mime::read(header.to_vec()) else {
        return false;
    };
    let message = mime.message();
    // As it is written: without its parts, a multipart is not taken for one.
    let kind = message.header("content-type").unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let is = |name: &str| kind.eq_ignore_ascii_case(name);
    is("multipart/signed")
        || (is("application/pkcs7-mime") || is("application/x-pkcs7-mime"))
            && message
                .root()
                .parameter("smime-type")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("signed-data"))
}

impl<R: Read> WithoutBcc<R> {
    pub(crate) fn new(source: R) -> Self {
        Self {
            source: BufReader::new(source),
            at: At::Name,
            held: Vec::new(),
            is_hidden: false,
            ready: Vec::new(),
            given: 0,
            left_out: Vec::new(),
        }
    }

    fn leave_out(&mut self, bytes: &[u8]) {
        let room = MOST.saturating_sub(self.left_out.len()).min(bytes.len());
        self.left_out.extend_from_slice(&bytes[..room]);
    }

    fn take(&mut self, byte: u8) {
        match self.at {
            At::Body => self.ready.push(byte),
            At::Line => {
                if self.is_hidden {
                    self.leave_out(&[byte]);
                } else {
                    self.ready.push(byte);
                }
                if byte == b'\n' {
                    self.at = At::Name;
                }
            }
            At::Name => {
                self.held.push(byte);
                if self.held == b" " || self.held == b"\t" {
                    // It goes on with the field before it.
                    self.decided(self.is_hidden);
                } else if byte == b'\n' {
                    let is_end = self.held.iter().all(|own| matches!(own, b'\r' | b'\n'));
                    self.decided(false);
                    self.at = if is_end { At::Body } else { At::Name };
                } else if byte == b':' || self.held.len() == LONGEST {
                    self.decided(is_hidden(&self.held));
                }
            }
        }
    }

    fn decided(&mut self, is_hidden: bool) {
        self.is_hidden = is_hidden;
        self.at = At::Line;
        if is_hidden {
            let is_more = matches!(self.held.first(), Some(b' ' | b'\t'));
            self.leave_out(if is_more { b" " } else { b"Bcc:" });
            self.held.clear();
        } else {
            self.ready.append(&mut self.held);
        }
    }
}

/// Whether what stands before the colon, or as much of it as was looked at, is the name of a field that is left out.
fn is_hidden(name: &[u8]) -> bool {
    // Some programs begin a file with this mark.
    let name = name.strip_prefix(b"\xef\xbb\xbf").unwrap_or(name);
    let name = name.strip_suffix(b":").unwrap_or(name).trim_ascii();
    HIDDEN.iter().any(|own| name.eq_ignore_ascii_case(own))
}

impl<R: Read> Read for WithoutBcc<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        while self.given == self.ready.len() {
            self.ready.clear();
            self.given = 0;
            if self.at == At::Body {
                return self.source.read(to);
            }
            let bytes = self.source.fill_buf()?.to_vec();
            if bytes.is_empty() {
                if self.held.is_empty() {
                    return Ok(0);
                }
                // It ends inside a name.
                self.ready.append(&mut self.held);
            }
            self.source.consume(bytes.len());
            for byte in bytes {
                self.take(byte);
            }
        }
        let count = to.len().min(self.ready.len() - self.given);
        to[..count].copy_from_slice(&self.ready[self.given..self.given + count]);
        self.given += count;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives one byte after the other, so that everything is cut at every place.
    struct Slow<'a>(&'a [u8]);

    impl Read for Slow<'_> {
        fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
            let count = self.0.len().min(to.len()).min(1);
            let (now, rest) = self.0.split_at(count);
            to[..count].copy_from_slice(now);
            self.0 = rest;
            Ok(count)
        }
    }

    fn left(message: &str) -> String {
        let mut whole = Vec::new();
        let read = WithoutBcc::new(message.as_bytes()).read_to_end(&mut whole);
        assert_eq!(read.unwrap(), whole.len());
        let mut slowly = Vec::new();
        let mut slow = WithoutBcc::new(Slow(message.as_bytes()));
        slow.read_to_end(&mut slowly).unwrap();
        assert_eq!(whole, slowly);
        String::from_utf8(whole).unwrap()
    }

    #[test]
    fn whoever_is_in_bcc_is_left_out_and_nothing_else() {
        assert_eq!(
            left(
                "From: a@example.com\r\nBcc: Ben <ben@example.com>,\r\n\tdi@example.org,\r\n eva@example.org\r\n\
                 Subject: Bcc: is a word\r\n Bcc: here too\r\nRESENT-BCC : ben@example.com\r\nX-Bcc: kept\r\n\r\n\
                 Bcc: in the text\r\n"
            ),
            "From: a@example.com\r\nSubject: Bcc: is a word\r\n Bcc: here too\r\nX-Bcc: kept\r\n\r\nBcc: in the text\r\n"
        );
        // Of a program that ends lines with one sign only, as the last field, and as the first after a mark.
        assert_eq!(left("To: a\nbcc:b\n\nHello"), "To: a\n\nHello");
        assert_eq!(left("\u{feff}Bcc: b\nTo: a\n\n"), "To: a\n\n");
        let far = format!("Bcc{}: b\r\n c\r\nTo: a\r\n\r\n", " ".repeat(200));
        assert_eq!(left(&far), "To: a\r\n\r\n");
    }

    #[test]
    fn what_has_no_bcc_stays_as_it_is() {
        for whole in [
            "",
            "Bcc",
            "\r\n",
            "\r\nBcc: text",
            " odd\r\nTo: a",
            "no field at all\nTo: a\r\n\r\n\u{0}\u{1}",
            "Subject: a\r\r\nTo: b\r\r\n\r\r\nBcc: text",
        ] {
            assert_eq!(left(whole), whole);
        }
        let long = format!("{}: x\r\nTo: a\r\n\r\n", "Bcc-".repeat(100));
        assert_eq!(left(&long), long);
    }

    #[test]
    fn a_line_after_it_that_is_no_field_is_kept() {
        assert_eq!(left("Bcc: b\r\nnot a field\r\n\r\n"), "not a field\r\n\r\n");
        // However long it is.
        for length in LONGEST - 3..LONGEST + 3 {
            let line = "a".repeat(length);
            let whole = format!("{line}\nBcc: b\n\n");
            assert_eq!(left(&whole), format!("{line}\n\n"));
        }
    }

    /// Those who are named, by address or else by name, and whether the message is signed.
    fn found(message: &str) -> Option<(Vec<String>, bool)> {
        let whole = hidden_in(message.as_bytes()).unwrap();
        let slowly = hidden_in(Slow(message.as_bytes())).unwrap();
        assert!(whole == slowly);
        whole.map(|hidden| {
            let people = hidden.people.iter().map(|one| {
                let address = one.address.as_str();
                if address.is_empty() {
                    one.name.as_str().to_owned()
                } else {
                    address.to_owned()
                }
            });
            (people.collect(), hidden.is_signed)
        })
    }

    #[test]
    fn everybody_who_would_be_left_out_is_found() {
        let named = |people: &[&str]| {
            let people = people.iter().map(|one| (*one).to_owned());
            Some((people.collect(), false))
        };
        assert_eq!(
            found(
                "From: a@example.com\r\nBcc: Ben <ben@example.com>,\r\n\tdi@example.org\r\nSubject: Offer\r\n\
                 RESENT-BCC : eva@example.org\r\n\r\nBcc: in the text\r\n"
            ),
            named(&["ben@example.com", "di@example.org", "eva@example.org"])
        );
        assert_eq!(
            found("bcc:b@example.com\nTo: a\n\nHello"),
            named(&["b@example.com"])
        );
        assert_eq!(
            found("\u{feff}Bcc: b@example.com\n\n"),
            named(&["b@example.com"])
        );
        // It ends with it.
        assert_eq!(
            found("To: a\r\nBcc: b@example.com"),
            named(&["b@example.com"])
        );
        assert_eq!(
            found("Bcc: Team: ben@example.com, di@example.org;\r\n\r\n"),
            named(&["ben@example.com", "di@example.org"])
        );
        // Nobody can say who that is, and it says something.
        let odd = found("Bcc: \u{1}?\r\n\r\n").unwrap();
        assert_eq!(odd.0.len(), 1);
    }

    #[test]
    fn who_names_nobody_in_bcc_is_not_asked_about() {
        for message in [
            "",
            "To: a@example.com\r\n\r\nBcc: b@example.com\r\n",
            "Bcc:\r\nTo: a@example.com\r\n\r\n",
            "Bcc: \r\n \r\n\t\r\nTo: a@example.com\r\n\r\n",
            "Bcc: Undisclosed recipients:;\r\n\r\n",
            "X-Bcc: b@example.com\r\n\r\n",
            "Subject: a\r\n Bcc: b@example.com\r\n\r\n",
        ] {
            assert_eq!(found(message), None, "{message:?}");
        }
    }

    #[test]
    fn a_signed_message_is_known() {
        for (kind, is) in [
            (
                "multipart/signed; boundary=a; protocol=\"application/pgp-signature\"",
                true,
            ),
            (
                "application/pkcs7-mime; smime-type=Signed-Data; name=smime.p7m",
                true,
            ),
            ("application/pkcs7-mime; smime-type=enveloped-data", false),
            ("application/pkcs7-mime", false),
            ("multipart/mixed; boundary=a", false),
            ("text/plain", false),
        ] {
            let message = format!("Bcc: b@example.com\r\nContent-Type: {kind}\r\n\r\n");
            assert_eq!(found(&message).unwrap().1, is, "{kind}");
        }
    }

    #[test]
    fn a_header_without_an_end_is_not_kept() {
        let long = format!("Bcc: {}\r\n\r\n", "b@example.com, ".repeat(100_000));
        let mut reader = WithoutBcc::new(long.as_bytes());
        io::copy(&mut reader, &mut io::sink()).unwrap();
        assert_eq!(reader.left_out.len(), MOST);
        assert!(hidden_in(long.as_bytes()).unwrap().is_some());
    }

    #[test]
    fn a_message_is_known_by_its_name() {
        for (name, is) in [
            ("Offer.eml", true),
            ("Offer.EML", true),
            ("Offer.eml.txt", false),
            ("eml", false),
        ] {
            assert_eq!(is_message(Path::new(name)), is, "{name}");
        }
    }
}
