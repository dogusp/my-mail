//! The header of a message: the one it came with where Outlook kept it, and otherwise one made from what it knows
//! ([MS-OXCMAIL] 2.1.3.2).
//!
//! `my-mail-mime` writes the fields; here they are taken apart, and what it cannot write is changed: a person without
//! an address, somebody who sent it for another, no date.

use std::collections::HashSet;
use std::io::{Read, Seek};

use my_mail_compose::{MessageIdHeader, Recipient, ThreadHeaders};
use my_mail_mime::{
    MAX_HEADER_BYTES, MAX_HEADER_FIELDS, MessageView, Mime, Outgoing, Seed, SentTime, WriteOptions,
};
use my_mail_model::{EmailAddress, Importance, Subject, Timestamp, address_key};

use super::people::{People, Person};
use super::{Composer, Header, Pages, id};
use crate::LossKind;
use crate::error::Fault;
use crate::ltp::Props;

/// The longest line, without its end (RFC 5322, 2.1.1).
const MAX_LINE: usize = 998;

/// A finished header, without the empty line at its end.
pub(super) struct Fields {
    pub(super) text: String,
    pub(super) header: Header,
    pub(super) has_made_number: bool,
    /// Where in the text there is room for the number, which is made from the files, and what it ends with. Until it is
    /// there the field is empty.
    pub(super) room: Option<(usize, String)>,
    /// The date in it, when the message had one only there.
    pub(super) date: Option<Timestamp>,
}

impl Fields {
    /// Takes out the number that was made from everything but the files.
    fn leave_room(&mut self, seed: &[u8; 32]) -> Result<(), Fault> {
        // It was written a moment ago, in a line that is short, and nothing else can have it: it is a checksum.
        let start = format!("<{}", digits(seed));
        let at = self.text.find(&format!("{start}@"));
        let at = at.ok_or(crate::Damage::Limit)?;
        let end = self.text[at..].find('>').ok_or(crate::Damage::Limit)?;
        let range = at..=at + end;
        let rest = self.text[at + start.len()..=at + end].to_owned();
        self.text.replace_range(range, &" ".repeat(end + 1));
        self.room = Some((at, rest));
        Ok(())
    }
}

/// What the header is made from.
pub(super) struct Details<'a> {
    pub(super) people: &'a People,
    pub(super) subject: Option<&'a str>,
    pub(super) sent: Option<Timestamp>,
    pub(super) pages: Pages,
    pub(super) seed: [u8; 32],
    pub(super) boundary: [u8; 32],
    /// The number the message has.
    pub(super) number: Option<MessageIdHeader>,
    /// The fields it came with.
    pub(super) kept: Option<Kept>,
    /// Whether a number that is made waits for the files.
    pub(super) is_open: bool,
}

/// The fields a message came with.
pub(super) struct Kept(Vec<Field>);

impl Kept {
    /// Its number, as it stands there.
    pub(super) fn number(&self) -> Option<&str> {
        let field = self.0.iter().find(|field| field.is("Message-ID"))?;
        Some(field.value())
    }
}

/// A field: its name, and all of it with the end of its last line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    name: String,
    text: String,
}

/// Takes a header apart. What is no field is left out: old Exchange servers put a title above it.
fn fields_of(header: &str) -> Vec<Field> {
    let mut fields = Vec::<Field>::new();
    let mut is_known = false;
    for line in header.split('\n') {
        let line = line.trim_end_matches(['\r', ' ', '\t', '\0']);
        if line.is_empty() {
            // The end, unless it has not begun. A header that goes on after an empty line is that of a part.
            if fields.is_empty() {
                continue;
            }
            break;
        }
        let line = line.replace(|c: char| c.is_control() && c != '\t', " ");
        if line.starts_with([' ', '\t']) {
            // The line of something that was left out goes with it.
            if let (true, Some(field)) = (is_known, fields.last_mut()) {
                field.text.push_str(&line);
                field.text.push_str("\r\n");
            }
            continue;
        }
        let name = line.split_once(':').map(|(name, _)| name.trim_end());
        let name = name
            .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_graphic()));
        is_known = name.is_some();
        if let Some(name) = name {
            fields.push(Field {
                name: name.to_owned(),
                text: format!("{line}\r\n"),
            });
        }
    }
    fields
}

impl Field {
    fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    fn value(&self) -> &str {
        let value = self.text.split_once(':').map(|(_, value)| value);
        value.unwrap_or_default().trim()
    }

    /// Whether it is about how the message is built. Those are written anew.
    fn is_structure(&self) -> bool {
        self.is("MIME-Version")
            || self
                .name
                .get(..8)
                .is_some_and(|start| start.eq_ignore_ascii_case("content-"))
    }

    /// The field in lines that are not too long; `None` when it cannot be broken anywhere.
    fn in_lines(&self) -> Option<String> {
        let mut out = String::with_capacity(self.text.len());
        for line in self.text.split_inclusive("\r\n") {
            let mut rest = line.trim_end_matches("\r\n");
            while rest.len() > MAX_LINE {
                let mut end = MAX_LINE;
                while !rest.is_char_boundary(end) {
                    end -= 1;
                }
                // Not at the space it begins with.
                let at = rest[1..end].rfind([' ', '\t'])? + 1;
                if rest[..at].trim().is_empty() {
                    return None;
                }
                out.push_str(&rest[..at]);
                out.push_str("\r\n");
                rest = &rest[at..];
            }
            out.push_str(rest);
            out.push_str("\r\n");
        }
        Some(out)
    }
}

/// Whether these are the fields a message comes with, and not a rest of them.
fn is_whole(fields: &[Field]) -> bool {
    let has = |name: &str| fields.iter().any(|field| field.is(name));
    has("From") && (has("Date") || has("Received"))
}

/// Stands for the address of somebody who has none, until it is taken out again. Nobody can have written it
/// before: it is made from the message.
struct NoAddress(String);

impl NoAddress {
    fn new(seed: &[u8; 32]) -> Self {
        Self(format!("nobody-{}@pst.invalid", digits(seed)))
    }

    /// A person as the writer takes them, or nobody.
    fn recipient(&self, person: &Person) -> Option<Recipient> {
        let address = match &person.address {
            Some(address) => address.clone(),
            None => self.0.parse::<EmailAddress>().ok()?,
        };
        let recipient = Recipient::new(&person.name, address);
        if person.address.is_none() && recipient.name().is_empty() {
            return None;
        }
        Some(recipient)
    }

    fn recipients(&self, people: &[Person]) -> Vec<Recipient> {
        people
            .iter()
            .filter_map(|person| self.recipient(person))
            .collect()
    }

    /// Writes people without an address as an empty group with their name, which is how a header says that
    /// (RFC 6854).
    fn take_out(&self, field: &mut Field) {
        let address = format!("<{}>", self.0);
        let mut parts = field.text.split(&address);
        let mut text = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            text.truncate(text.trim_end().len());
            text.push_str(":;");
            text.push_str(part);
        }
        field.text = text;
    }
}

/// The first half of a checksum, as the writer puts it into a number.
pub(super) fn digits(seed: &[u8; 32]) -> String {
    let half = u128::from_be_bytes(*seed.first_chunk().unwrap_or(&[0; 16]));
    format!("{half:032x}")
}

/// How important a message is.
const fn importance(number: Option<i64>) -> Importance {
    match number {
        Some(0) => Importance::Low,
        Some(2) => Importance::High,
        _ => Importance::Normal,
    }
}

/// How private a message is, as its header says it ([MS-OXCMAIL] 2.1.3.2.6).
const fn sensitivity(number: Option<i64>) -> Option<&'static str> {
    match number {
        Some(1) => Some("Personal"),
        Some(2) => Some("Private"),
        Some(3) => Some("Company-Confidential"),
        _ => None,
    }
}

/// `Sender`, which the writer does not know. It writes the same as `From`.
fn sender_field(
    nobody: &NoAddress,
    sender: &Person,
    made: &Outgoing,
) -> Result<Option<Field>, Fault> {
    let Some(sender) = nobody.recipient(sender) else {
        return Ok(None);
    };
    let other = Outgoing::new(sender, made.date, made.seed.clone());
    let field = written(&other)?.into_iter().find(|field| field.is("From"));
    Ok(field.map(|field| Field {
        name: "Sender".to_owned(),
        text: format!("Sender{}", &field.text["From".len()..]),
    }))
}

impl<R: Read + Seek> Composer<'_, R> {
    /// The header of a message, and what its body is written with.
    pub(super) fn fields(
        &mut self,
        props: &Props,
        details: Details<'_>,
    ) -> Result<(Fields, Box<Outgoing>), Fault> {
        let page = details.pages.text;
        let nobody = NoAddress::new(&details.seed);
        // The header it came with has them all.
        if details.kept.is_none() {
            self.lose_addresses(details.people);
        }
        let unknown = Person::unknown();
        let from = details.people.from.as_ref().unwrap_or(&unknown);
        let from = nobody
            .recipient(from)
            .or_else(|| nobody.recipient(&unknown));
        let Some(from) = from else {
            // The address above is a valid one.
            return Err(crate::Damage::Limit.into());
        };
        let mut seed = details.seed;
        seed[16..].copy_from_slice(&details.boundary[..16]);
        let sent = details.sent.unwrap_or(Timestamp::from_unix_millis(0));
        let mut made = Outgoing::new(from, SentTime::new(sent, 0), Seed::from_bytes(seed));
        // Nobody can answer to somebody without an address.
        let answers = details.people.reply_to.iter();
        made.reply_to = answers
            .filter(|person| person.address.is_some())
            .filter_map(|person| nobody.recipient(person))
            .collect();
        made.to = nobody.recipients(&details.people.to);
        made.cc = nobody.recipients(&details.people.cc);
        made.bcc = nobody.recipients(&details.people.bcc);
        made.subject = Subject::new(details.subject.unwrap_or_default());
        let ids = |text: Option<String>| MessageIdHeader::parse_all(&text.unwrap_or_default());
        made.thread = ThreadHeaders {
            in_reply_to: ids(self.text(props, id::IN_REPLY_TO, page)?)
                .into_iter()
                .next(),
            references: ids(self.text(props, id::REFERENCES, page)?),
        };
        made.importance = importance(self.number(props, id::IMPORTANCE)?);
        let sensitivity = sensitivity(self.number(props, id::SENSITIVITY)?);
        let mut fields = written(&made)?;
        if let Some(sender) = details.people.sender.as_ref()
            && let Some(field) = sender_field(&nobody, sender, &made)?
        {
            let at = fields.iter().position(|field| field.is("From"));
            fields.insert(at.map_or(0, |at| at + 1), field);
        }
        for field in &mut fields {
            nobody.take_out(field);
            if let (true, Some(number)) = (field.is("Message-ID"), &details.number) {
                field.text = format!("Message-ID: {}\r\n", number.as_str());
            }
        }
        fields.retain(|field| details.sent.is_some() || !field.is("Date"));
        if let Some(sensitivity) = sensitivity {
            fields.push(Field {
                name: "Sensitivity".to_owned(),
                text: format!("Sensitivity: {sensitivity}\r\n"),
            });
        }

        let mut result = Fields {
            text: String::new(),
            header: Header::Made,
            has_made_number: details.number.is_none(),
            date: None,
            room: None,
        };
        if let Some(Kept(kept)) = details.kept {
            result.header = Header::Kept;
            result.has_made_number &= !kept.iter().any(|field| field.is("Message-ID"));
            // What the header does not say and Outlook knows.
            let added = ["Date", "Subject", "Message-ID", "Bcc"];
            let missing = fields.into_iter().filter(|field| {
                added.iter().any(|name| field.is(name))
                    && !kept.iter().any(|own| own.is(&field.name))
            });
            let missing = missing.collect::<Vec<_>>();
            fields = kept;
            fields.extend(missing);
        }
        // A subject can be cut, but not one that came with its header.
        let whole = details.subject.unwrap_or_default().chars().count();
        let is_cut = whole > MAX_LINE && made.subject.as_str().chars().count() < whole;
        if is_cut && result.header == Header::Made {
            self.lose(LossKind::Details, Some("Subject".to_owned()));
        }
        for field in &fields {
            match field.in_lines() {
                Some(lines) => result.text.push_str(&lines),
                None => self.lose(LossKind::Details, Some(field.name.clone())),
            }
        }
        if let (Header::Kept, Ok(read)) = (result.header, Mime::read(result.text.clone().into())) {
            let read = read.message();
            result.date = read
                .date()
                .map(|date| Timestamp::from_unix_millis(date.unix_millis()));
            self.lose_unnamed(details.people, &read);
        }
        if details.is_open && result.has_made_number {
            result.leave_room(&details.seed)?;
        }
        result.text.push_str("MIME-Version: 1.0\r\n");
        Ok((result, Box::new(made)))
    }

    /// Names the people whose address is not known.
    fn lose_addresses(&mut self, people: &People) {
        for person in people.everybody().chain(&people.reply_to) {
            if person.address.is_none() {
                self.lose(LossKind::Address, Some(person.name.clone()));
            }
        }
    }

    /// Names the people Outlook knows of and the header the message came with does not: it is not changed for them.
    fn lose_unnamed(&mut self, people: &People, header: &MessageView<'_>) {
        let there = [header.to(), header.cc(), header.bcc()];
        let there = there.iter().flat_map(|field| &field.mailboxes);
        let addresses = there
            .clone()
            .map(|own| own.address.key())
            .collect::<HashSet<_>>();
        let names = there
            .map(|own| own.name.as_str().to_lowercase())
            .collect::<HashSet<_>>();
        let known = people.to.iter().chain(&people.cc).chain(&people.bcc);
        let is_smaller = addresses.len() < known.clone().count();
        for person in known {
            let is_there = match &person.address {
                Some(address) => addresses.contains(&address_key(address.as_str())),
                // By the name alone, unless the header has as many people anyway.
                None => names.contains(&person.name.to_lowercase()) || !is_smaller,
            };
            if !is_there {
                let address = person.address.as_ref().map(EmailAddress::as_str);
                let name = Some(person.name.as_str()).filter(|name| !name.is_empty());
                self.lose_one(LossKind::People, name.or(address).map(str::to_owned));
            }
        }
        if !people.reply_to.is_empty() && header.reply_to().mailboxes.is_empty() {
            self.lose(LossKind::Details, Some("Reply-To".to_owned()));
        }
    }

    /// The fields the message came with.
    pub(super) fn kept(&mut self, props: &Props, page: Option<u32>) -> Result<Option<Kept>, Fault> {
        let Some(text) = self.text(props, id::TRANSPORT_HEADER, page)? else {
            return Ok(None);
        };
        let mut fields = fields_of(&text);
        // A number without anything in it is none.
        fields.retain(|field| {
            let is_empty = field.is("Message-ID") && field.value().is_empty();
            !is_empty && !field.is_structure()
        });
        // A message inside another has to be ASCII.
        let is_possible = is_whole(&fields)
            && text.len() < MAX_HEADER_BYTES
            && fields.len() < MAX_HEADER_FIELDS
            && (self.messages == 1 || text.is_ascii());
        Ok(is_possible.then_some(Kept(fields)))
    }
}

/// The fields the writer makes of a message.
fn written(message: &Outgoing) -> Result<Vec<Field>, Fault> {
    let options = WriteOptions {
        with_bcc: true,
        is_international: message.needs_international_server(),
        draft_mark: None,
    };
    let mut bytes = Vec::new();
    message
        .write(&options, &mut bytes)
        .map_err(|error| Fault::Output(std::io::Error::other(error)))?;
    let mut fields = fields_of(&String::from_utf8_lossy(&bytes));
    fields.retain(|field| !field.is_structure());
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_is_taken_apart() {
        let fields = fields_of(
            "Microsoft Mail Internet Headers Version 2.0\n more of it\r\nReceived: a\r\n\tb \r\nX : c\0\n\
             From: Mara\u{7} <m@example.com>\r\n\r\nContent-Type: text/plain\r\n",
        );
        let texts = fields
            .iter()
            .map(|field| field.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            [
                "Received: a\r\n\tb\r\n",
                "X : c\r\n",
                "From: Mara  <m@example.com>\r\n"
            ]
        );
        assert!(is_whole(&fields));
        assert!(!is_whole(&fields[..2]));
        assert!(!is_whole(&fields[2..]));
        assert_eq!(fields_of("\r\n\r\nA: b")[0].name, "A");
        assert_eq!(fields_of(""), []);
    }

    #[test]
    fn fields_about_the_parts() {
        let is_structure = |text: &str| fields_of(text)[0].is_structure();
        assert!(is_structure("content-type: a"));
        assert!(is_structure("Content-Language: a"));
        assert!(is_structure("Mime-version: 1.0"));
        assert!(!is_structure("X-Content-Type: a"));
        assert!(!is_structure("To: a"));
    }

    #[test]
    fn whoever_has_no_address_is_an_empty_group() {
        let nobody = NoAddress::new(&[7; 32]);
        let mut field = Field {
            name: "To".to_owned(),
            text: format!(
                "To: Mara  <{0}>, <{0}> <{0}>, Sam <s@example.com>\r\n",
                nobody.0
            ),
        };
        nobody.take_out(&mut field);
        assert_eq!(field.text, "To: Mara:;,:;:;, Sam <s@example.com>\r\n");
    }

    #[test]
    fn long_lines_are_broken_at_a_space() {
        let field = |text: String| Field {
            name: "X".to_owned(),
            text,
        };
        let long = field(format!("X: {}\r\n", "word ".repeat(500).trim_end()));
        let lines = long.in_lines().unwrap();
        assert!(lines.split("\r\n").all(|line| line.len() <= MAX_LINE));
        assert_eq!(lines.replace("\r\n", ""), long.text.replace("\r\n", ""));
        assert_eq!(field(format!("X:{}\r\n", "é".repeat(600))).in_lines(), None);
        assert_eq!(
            field(format!("X: a\r\n {}\r\n", "é".repeat(600))).in_lines(),
            None
        );
        let short = field("X: a\r\n b\r\n".to_owned());
        assert_eq!(short.in_lines().as_deref(), Some("X: a\r\n b\r\n"));
    }
}
