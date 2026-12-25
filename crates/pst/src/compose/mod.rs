//! One message as it travels: its header, its text and its files, out of the properties Outlook keeps
//! ([MS-OXCMAIL] says which is which).
//!
//! Everything about a message but its files is read first, then it is written. Files, and the messages attached to it,
//! are read while they are written: [`splice`] puts them where a line stands for them. A number that is made from the
//! message needs them too, so its place stays empty until they were all there, and is filled at the end.

mod body;
mod files;
mod header;
pub(crate) mod items;
pub(crate) mod people;
mod signed;
mod splice;

use std::fmt;
use std::io::{self, Read, Seek, Write};

use my_mail_compose::MessageIdHeader;
use my_mail_mime::WriteError;
use my_mail_model::Timestamp;
use sha2::{Digest as _, Sha256};

use self::files::{Part, Source};
use self::header::Fields;
use self::splice::Splice;
use crate::entry_id::person_of;
use crate::error::{Fault, whole};
use crate::kinds::ItemKind;
use crate::ltp::{Props, Value};
use crate::ndb::{Ndb, Node};
use crate::time::timestamp;
use crate::{MessageError, Options, text};

/// Messages attached to messages.
const MAX_DEPTH: usize = 16;
/// Files and messages in one message, with everything in those.
const MAX_PARTS: usize = 10_000;

/// The characters of a name in the list of losses.
const MAX_NAME: usize = 250;

/// Where the header of a message is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Header {
    /// It is the one the message came with. Fields that were missing were added; those about the parts are new.
    Kept,
    /// It was made from what Outlook knows of the message: mail that was sent or never left has no other.
    Made,
}

/// Where the text of a message is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Body {
    /// There is none.
    #[default]
    None,
    /// It is the HTML of the message.
    Html,
    /// It is the HTML of the message, taken out of the rich text it was kept in.
    HtmlInRichText,
    /// It is the plain text of the message.
    Plain,
    /// It was written as rich text. The message has its plain text, and the rich text as a file.
    RichText,
    /// It is the text of a report, made from what Outlook knows of it.
    Report,
    /// The whole body is as it came, byte for byte, because it is signed or encrypted.
    Original,
}

/// What of a message is not in what was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LossKind {
    /// The text, or its end.
    Text,
    /// The look of the text: only the plain text is left.
    Look,
    /// Something of who sent it, when, to whom or what about.
    Details,
    /// Whom it went to: somebody by name, or all or some of them. A header that came with the message is not changed,
    /// so who is in Outlook's list and not in that header is named here.
    People,
    /// An address: only the name is known.
    Address,
    /// A file, or the picture of a contact.
    File,
    /// The end of a file. Its beginning is there.
    FileEnd,
    /// A file that never was in the message, only the place where it was.
    Link,
    /// An attached message.
    Message,
    /// How an appointment repeats: that it does, or some of its times.
    Repetition,
    /// Something of an appointment or a contact that calendar and address files have no place for, by its name and what
    /// it says.
    Field,
    /// What makes an invitation more than its text: Outlook's own details of the meeting.
    Meeting,
    /// Nothing for certain: a checksum was wrong, so something may read differently than it was.
    Doubtful,
}

/// Something that was lost.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Loss {
    /// What.
    pub what: LossKind,
    /// The name of the file, the message or the person, or the place of a link: at most the first 250 characters.
    pub name: Option<String>,
}

impl Loss {
    fn new(what: LossKind, name: Option<String>) -> Self {
        Self {
            what,
            name: name.map(|name| name.chars().take(MAX_NAME).collect()),
        }
    }
}

impl fmt::Debug for Loss {
    /// Without the name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Loss({:?})", self.what)
    }
}

/// What became of a message.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Written {
    /// Its subject.
    pub subject: Option<String>,
    /// When it came; when that is not known, when it was sent. The date to file it under.
    pub date: Option<Timestamp>,
    /// Whether it was read.
    pub is_read: bool,
    /// Whether it never was sent.
    pub is_draft: bool,
    /// Where its header is from.
    pub header: Header,
    /// Where its text is from.
    pub body: Body,
    /// Whether it had no number (`Message-ID`) and got one. It is made from what is in the message, so it is
    /// the same every time.
    pub has_made_number: bool,
    /// How many bytes were written.
    pub size: u64,
    /// What is missing.
    pub losses: Vec<Loss>,
}

impl fmt::Debug for Written {
    /// Without the subject.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Written")
            .field("is_read", &self.is_read)
            .field("header", &self.header)
            .field("body", &self.body)
            .field("size", &self.size)
            .field("losses", &self.losses)
            .finish_non_exhaustive()
    }
}

/// The numbers of the properties a message is made from ([MS-OXPROPS]).
mod id {
    pub(super) const CLASS: u16 = 0x001a;
    pub(super) const IMPORTANCE: u16 = 0x0017;
    pub(super) const SENSITIVITY: u16 = 0x0036;
    pub(super) const SUBJECT: u16 = 0x0037;
    pub(super) const SENT_AT: u16 = 0x0039;
    pub(super) const TRANSPORT_HEADER: u16 = 0x007d;
    pub(super) const CAME_AT: u16 = 0x0e06;
    pub(super) const FLAGS: u16 = 0x0e07;
    pub(super) const NUMBER: u16 = 0x1035;
    pub(super) const REFERENCES: u16 = 0x1039;
    pub(super) const IN_REPLY_TO: u16 = 0x1042;
    pub(super) const HTML_PAGE: u16 = 0x3fde;
    pub(super) const TEXT_PAGE: u16 = 0x3ffd;
    /// What tells one message from another beside its people, its texts and its files: how it is marked, and what it
    /// answers. The time it came is not among them: two copies of one message differ in it.
    pub(super) const OF_MARKS: [u16; 2] = [IMPORTANCE, SENSITIVITY];
    pub(super) const OF_THREAD: [u16; 4] = [CLASS, TRANSPORT_HEADER, REFERENCES, IN_REPLY_TO];
    /// What tells one attached message from another, beside those and its people.
    pub(super) const OF_CONTENT: [u16; 9] = [
        0x0042, 0x0065, SENT_AT, CAME_AT, SUBJECT, NUMBER, 0x1000, 0x1009, 0x1013,
    ];
}

/// Writes the message in `node`.
pub(crate) fn write<R: Read + Seek>(
    ndb: &mut Ndb<R>,
    options: Options,
    node: Node,
    out: &mut dyn Write,
) -> Result<(Written, Option<Number>), MessageError> {
    let props = Props::open(ndb, node)?;
    let class = whole(props.get(ndb, id::CLASS))?.unwrap_or_default();
    let class = class.and_then(|class| class.text(None)).unwrap_or_default();
    let item = ItemKind::of(&class);
    if item != ItemKind::Mail {
        return Err(MessageError::NotMail(item));
    }
    let mut composer = Composer::new(ndb, options);
    let message = composer.read(&props, &class, 0)?;
    composer.content = message.fields.room.as_ref().map(|_| Files::default());
    composer.write(&message, 0, out)?;
    let content = composer.content.take();
    let room = message.fields.room.as_ref().zip(content);
    let number = room.map(|((at, rest), content)| Number {
        at: *at as u64,
        text: format!("<{}{rest}", number_of_all(&message.seed, content)),
    });
    if composer.ndb.is_doubtful {
        composer.lose(LossKind::Doubtful, None);
    }
    let written = Written {
        is_read: message.flags & 1 != 0,
        is_draft: message.flags & 8 != 0,
        subject: message.subject,
        date: message.date,
        header: message.fields.header,
        body: message.body,
        has_made_number: message.fields.has_made_number,
        // The caller counts.
        size: 0,
        losses: composer.losses,
    };
    Ok((written, number))
}

/// The number of a message whose files were read while it was written: where its place is, and what belongs there.
pub(crate) struct Number {
    pub(crate) at: u64,
    pub(crate) text: String,
}

/// What stands in a message's number before the `@`: made from what was known before the files, and the files.
fn number_of_all(seed: &[u8; 32], content: Files) -> String {
    let mut hash = Sha256::new();
    hash.update(b"number");
    hash.update(seed);
    hash.update(content.hash.finalize());
    let all: [u8; 32] = hash.finalize().into();
    header::digits(&all)
}

/// The checksum of the files of a message, in the order they are written.
#[derive(Default)]
struct Files {
    hash: Sha256,
    /// How much there was of the one that is written now.
    length: u64,
}

/// Adds a text with its length, so that nothing moves from one to the next.
fn add(hash: &mut Sha256, part: &str) {
    hash.update((part.len() as u64).to_le_bytes());
    hash.update(part.as_bytes());
}

/// Adds some bytes of a file, when the number is made from them.
fn add_content(content: &mut Option<Files>, bytes: &[u8]) {
    if let Some(content) = content {
        content.hash.update(bytes);
        content.length += bytes.len() as u64;
    }
}

/// Ends a file, so that nothing moves from one to the next.
fn end_content(content: &mut Option<Files>) {
    if let Some(content) = content {
        content.hash.update(content.length.to_le_bytes());
        content.length = 0;
    }
}

/// Adds everybody a message names.
fn add_people(hash: &mut Sha256, people: &people::People) {
    let lists = [&people.reply_to, &people.to, &people.cc, &people.bcc];
    let from = people.from.iter().chain(&people.sender).collect::<Vec<_>>();
    for list in std::iter::once(from).chain(lists.map(|list| list.iter().collect())) {
        add(hash, &list.len().to_string());
        for person in list {
            add(hash, &person.name);
            let address = person.address.as_ref();
            add(hash, address.map_or("", |address| address.as_str()));
        }
    }
}

/// A message that was read, but for its files.
struct Message {
    fields: Fields,
    subject: Option<String>,
    date: Option<Timestamp>,
    flags: i64,
    body: Body,
    content: Content,
    /// What its number is made from, but for its files.
    seed: [u8; 32],
}

/// The body of a message.
enum Content {
    /// What it is made of. The files in it are lines that stand for `parts`.
    Made {
        entity: Box<my_mail_mime::Outgoing>,
        parts: Vec<Part>,
        /// What those lines begin with.
        mark: splice::Mark,
    },
    /// One file that holds all of it.
    Original(signed::Original),
}

/// Makes messages out of properties.
struct Composer<'a, R> {
    ndb: &'a mut Ndb<R>,
    options: Options,
    losses: Vec<Loss>,
    /// How many files and messages were met.
    parts: usize,
    /// How many messages were read, this one and those in it.
    messages: u32,
    /// The checksum of the outermost message: so that two equal messages in it are not told apart by the lines
    /// between their parts.
    salt: [u8; 32],
    /// The number of the named property `Content-Type`.
    content_type: Named,
    /// How many bytes of HTML were made plain text.
    read_html: usize,
    /// The files and links that [`Composer::files`] met and that are not in the message.
    absent: Sha256,
    /// The files as they are written, when the number of the message is made from them.
    content: Option<Files>,
}

/// The number a named property has in this file.
#[derive(Debug, Clone, Copy)]
enum Named {
    NotLookedUp,
    Missing,
    Is(u16),
}

/// The code pages of a message.
#[derive(Debug, Clone, Copy)]
struct Pages {
    text: Option<u32>,
    html: Option<u32>,
}

impl<'a, R: Read + Seek> Composer<'a, R> {
    fn new(ndb: &'a mut Ndb<R>, options: Options) -> Self {
        Self {
            ndb,
            options,
            losses: Vec::new(),
            parts: 0,
            messages: 0,
            salt: [0; 32],
            content_type: Named::NotLookedUp,
            read_html: 0,
            absent: Sha256::new(),
            content: None,
        }
    }

    fn lose(&mut self, what: LossKind, name: Option<String>) {
        let loss = Loss::new(what, name);
        // Whatever hides in a message, its losses are a list somebody can read.
        if self.losses.len() < MAX_PARTS && !self.losses.contains(&loss) {
            self.losses.push(loss);
        }
    }

    /// One of several of a kind is lost: two files with the same name are two losses.
    fn lose_one(&mut self, what: LossKind, name: Option<String>) {
        if self.losses.len() < MAX_PARTS {
            self.losses.push(Loss::new(what, name));
        }
    }

    /// A property; one that is damaged is lost, as `what`.
    fn get(&mut self, props: &Props, id: u16, what: LossKind) -> Result<Option<Value>, Fault> {
        if let Ok(value) = whole(props.get(self.ndb, id))? {
            Ok(value)
        } else {
            self.lose(what, None);
            Ok(None)
        }
    }

    /// A text of the message's header.
    fn text(&mut self, props: &Props, id: u16, page: Option<u32>) -> Result<Option<String>, Fault> {
        let value = self.get(props, id, LossKind::Details)?;
        Ok(value
            .and_then(|value| value.text(page))
            .filter(|text| !text.trim().is_empty()))
    }

    /// A number.
    fn number(&mut self, props: &Props, id: u16) -> Result<Option<i64>, Fault> {
        let value = self.get(props, id, LossKind::Details)?;
        Ok(value.as_ref().and_then(Value::number))
    }

    fn time(&mut self, props: &Props, id: u16) -> Result<Option<Timestamp>, Fault> {
        let value = self.get(props, id, LossKind::Details)?;
        Ok(match value {
            Some(Value::Time(ticks)) => timestamp(ticks),
            _ => None,
        })
    }

    /// The address a person's id holds.
    fn id_address(
        &mut self,
        props: &Props,
        id: u16,
        page: Option<u32>,
    ) -> Result<Option<String>, Fault> {
        let value = self.get(props, id, LossKind::Details)?;
        let id = value.and_then(Value::bytes);
        Ok(id.and_then(|id| person_of(&id, page)?.1))
    }

    /// The code pages a message says it has.
    fn pages(&mut self, props: &Props) -> Result<Pages, Fault> {
        let page = |number: Option<i64>| {
            number
                .and_then(|page| u32::try_from(page).ok())
                .filter(|page| *page != 0)
        };
        let html = page(self.number(props, id::HTML_PAGE)?);
        let text = page(self.number(props, id::TEXT_PAGE)?);
        Ok(Pages {
            text: text.or(html).or(self.options.code_page),
            html: html.or(text).or(self.options.code_page),
        })
    }

    /// Reads everything of a message but its files.
    fn read(&mut self, props: &Props, class: &str, depth: usize) -> Result<Message, Fault> {
        self.messages += 1;
        if props.damage.is_some() {
            self.lose(LossKind::Details, None);
        }
        let pages = self.pages(props)?;
        let subject = self.text(props, id::SUBJECT, pages.text)?;
        let subject = subject.map(|subject| text::subject(&subject).to_owned());
        let sent = self.time(props, id::SENT_AT)?;
        let came = self.time(props, id::CAME_AT)?;
        let flags = self.number(props, id::FLAGS)?.unwrap_or_default();
        let people = self.people(props, pages.text)?;
        if crate::kinds::is_in(class, "IPM.Schedule.Meeting") {
            self.lose(LossKind::Meeting, None);
        }

        let number = self.text(props, id::NUMBER, pages.text)?;
        let number = number.and_then(|text| text.parse::<MessageIdHeader>().ok());
        let kept = self.kept(props, pages.text)?;

        let mut parts = self.files(props, pages.text, flags, depth)?;
        let is_numbered =
            number.is_some() || kept.as_ref().is_some_and(|own| own.number().is_some());
        let mut hash = Sha256::new();
        if self.messages == 1 {
            // Nothing in the message knows this checksum, so nothing in it can look like the lines between its parts.
            self.digest(&parts, depth, &mut hash)?;
            if !is_numbered {
                self.add_marks(props, &mut hash)?;
            }
        }
        let digest = hash.finalize().into();
        let original = self.original(class, props, &mut parts)?;
        let mut read = if original.is_some() {
            body::Text::default()
        } else {
            self.body(props, class, pages, &people)?
        };
        let own = [
            number.as_ref().map(MessageIdHeader::as_str),
            kept.as_ref().and_then(header::Kept::number),
            subject.as_deref(),
            read.html.as_deref(),
            Some(read.plain.as_str()),
        ];
        let seed = self.seed(&people, sent.or(came), &own, &parts, &digest);
        if self.messages == 1 {
            self.salt = seed;
        }
        let has_files = original.is_some() || !parts.is_empty() || !read.files.is_empty();
        let details = header::Details {
            people: &people,
            subject: subject.as_deref(),
            sent: sent.or(came),
            pages,
            seed,
            boundary: self.boundary(&seed),
            number,
            kept,
            is_open: self.messages == 1 && has_files,
        };
        let (fields, made) = self.fields(props, details)?;
        let date = came.or(sent).or(fields.date);
        let (body, content) = if let Some(original) = original {
            (Body::Original, Content::Original(original))
        } else {
            parts.splice(0..0, read.files.drain(..));
            let kind = read.body;
            let (entity, mark) = Self::entity(*made, read, &parts, &seed);
            let content = Content::Made {
                entity: Box::new(entity),
                parts,
                mark,
            };
            (kind, content)
        };
        Ok(Message {
            fields,
            subject,
            date,
            flags,
            body,
            content,
            seed,
        })
    }

    /// What the number of the message is made from, but for the content of its files: who, when, what about, its text and
    /// what goes with it. The same message has the same number each time, and two that differ in anything somebody can
    /// see never share one. That of a message inside another differs from message to message, as nobody looks for it
    /// there.
    fn seed(
        &self,
        people: &people::People,
        sent: Option<Timestamp>,
        own: &[Option<&str>],
        parts: &[Part],
        digest: &[u8; 32],
    ) -> [u8; 32] {
        let mut hash = Sha256::new();
        add(
            &mut hash,
            &sent.map_or(0, Timestamp::unix_millis).to_string(),
        );
        for text in own {
            add(&mut hash, text.unwrap_or_default());
        }
        add_people(&mut hash, people);
        for part in parts {
            add(&mut hash, part.name.as_str());
        }
        hash.update(digest);
        hash.update(self.salt);
        hash.update(self.messages.to_le_bytes());
        hash.finalize().into()
    }

    /// Adds what goes with a message to a checksum: the names of its files, what is missing of them, and all of the
    /// messages attached to it but their files. Those are read once, when they are written. Only a file that goes out as
    /// it is, and not as base64, is read here too: it could hold a line that ends a part. What cannot be read is
    /// named when it is written, not here.
    fn digest(&mut self, parts: &[Part], depth: usize, hash: &mut Sha256) -> Result<(), Fault> {
        hash.update(std::mem::take(&mut self.absent).finalize());
        for part in parts {
            add(hash, part.name.as_str());
            let Source::Message { node, .. } = &part.source else {
                continue;
            };
            let Ok(props) = whole(Props::open(self.ndb, *node))? else {
                continue;
            };
            let (losses, count) = (self.losses.len(), self.parts);
            for id in id::OF_CONTENT {
                self.add_property(&props, id, hash)?;
            }
            self.add_marks(&props, hash)?;
            let people = self.people(&props, None)?;
            add_people(hash, &people);
            let inside = self.files(&props, None, 0, depth + 1)?;
            let class = self.text(&props, id::CLASS, None)?.unwrap_or_default();
            if let ([only], true) = (inside.as_slice(), signed::has_original(&class))
                && let Source::Property { props, id } = &only.source
            {
                self.add_property(props, *id, hash)?;
            }
            self.digest(&inside, depth + 1, hash)?;
            self.losses.truncate(losses);
            self.parts = count;
        }
        Ok(())
    }

    /// Adds what is said about a message.
    fn add_marks(&mut self, props: &Props, hash: &mut Sha256) -> Result<(), Fault> {
        for id in id::OF_MARKS {
            let number = self.number(props, id)?.unwrap_or(-1);
            hash.update(number.to_le_bytes());
        }
        for id in id::OF_THREAD {
            self.add_property(props, id, hash)?;
        }
        Ok(())
    }

    fn add_property(&mut self, props: &Props, id: u16, hash: &mut Sha256) -> Result<(), Fault> {
        let mut length = 0_u64;
        let read = props.stream(self.ndb, id, files::MAX_FILE, &mut |bytes| {
            hash.update(bytes);
            length += bytes.len() as u64;
            Ok(())
        });
        let _ = whole(read)?;
        hash.update(length.to_le_bytes());
        Ok(())
    }

    /// What the lines between the parts of this message are made from. Those of a message inside another differ.
    fn boundary(&self, seed: &[u8; 32]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"boundary");
        hash.update(self.salt);
        hash.update(seed);
        hash.update(self.messages.to_le_bytes());
        hash.finalize().into()
    }

    /// Writes a message that was read.
    fn write(&mut self, message: &Message, depth: usize, out: &mut dyn Write) -> Result<(), Fault> {
        out.write_all(message.fields.text.as_bytes())
            .map_err(Fault::Output)?;
        match &message.content {
            Content::Original(original) => self.write_original(original, out),
            Content::Made {
                entity,
                parts,
                mark,
            } => {
                let mut splice = Splice::new(out, self, parts, mark, depth);
                let written = entity.write_entity(&mut splice);
                let fault = splice.finish();
                match (fault, written) {
                    (Some(fault), _) => Err(fault),
                    (None, Ok(())) => Ok(()),
                    (None, Err(WriteError::Output(error))) => Err(Fault::Output(error)),
                    (None, Err(error)) => Err(Fault::Output(io::Error::other(error))),
                }
            }
        }
    }

    /// Writes a file or an attached message.
    fn write_part(&mut self, part: &Part, depth: usize, out: &mut dyn Write) -> Result<(), Fault> {
        match &part.source {
            Source::Property { props, id } => {
                let mut lines = splice::Base64::new(out);
                let content = &mut self.content;
                let streamed = props.stream(self.ndb, *id, files::MAX_FILE, &mut |bytes| {
                    add_content(content, bytes);
                    lines.write_all(bytes).map_err(Fault::Output)
                });
                end_content(content);
                let damage = match whole(streamed)? {
                    Ok(Some((_, damage))) => damage,
                    Ok(None) => None,
                    Err(damage) => Some(damage),
                };
                lines.finish().map_err(Fault::Output)?;
                if damage.is_some() {
                    self.lose_one(LossKind::FileEnd, Some(part.name.as_str().to_owned()));
                }
                Ok(())
            }
            Source::Bytes(bytes) => {
                add_content(&mut self.content, bytes);
                end_content(&mut self.content);
                let mut lines = splice::Base64::new(out);
                lines.write_all(bytes).map_err(Fault::Output)?;
                lines.finish().map_err(Fault::Output)
            }
            Source::Message { node, is_encoded } => {
                let props = whole(Props::open(self.ndb, *node))?;
                let Ok(props) = props else {
                    // It could be read a moment ago.
                    self.lose_one(LossKind::Message, Some(part.name.as_str().to_owned()));
                    return Ok(());
                };
                let class = self.text(&props, id::CLASS, None)?.unwrap_or_default();
                let message = self.read(&props, &class, depth + 1)?;
                if *is_encoded {
                    let mut lines = splice::Base64::new(out);
                    self.write(&message, depth + 1, &mut lines)?;
                    lines.finish().map_err(Fault::Output)
                } else {
                    self.write(&message, depth + 1, out)
                }
            }
        }
    }
}
