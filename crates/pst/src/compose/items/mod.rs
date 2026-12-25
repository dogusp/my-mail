//! What is no mail: an appointment as iCalendar (RFC 5545), a contact or a list of them as vCard (RFC 2426).
//!
//! The text is one that programs exchange, and my-mail reads it as a stranger's, with `crates/ical`. It is written with that
//! crate too, but for the few lines it has no way to say: what single times of a series are different in, and the rules of a zone
//! that has no name.
//!
//! **What has no place in such a file is named** ([`LossKind::Field`]), with what it said, so that nothing goes without a word.
//!
//! Most of these properties have no number of their own but a name, which each file numbers as it likes ([`Names`]).

mod bytes;
mod card;
mod event;
mod repeat;
mod zone;

use std::collections::HashSet;
use std::io::{self, Read, Seek, Write};

use jiff::civil::DateTime;
use jiff::tz::Offset;
use my_mail_ical::Component;
use sha2::{Digest as _, Sha256};

use super::files::{Part, Source};
use super::{Body, Composer, Loss, id};
use crate::error::{Damage, Fault, whole};
use crate::ids::STORE;
use crate::kinds::ItemKind;
use crate::ltp::{Props, Value};
use crate::names::{Names, PUBLIC};
use crate::ndb::{Ndb, Node};
use crate::time::clock;
use crate::{LossKind, MessageError, Options, text};

/// All files of one item together. Servers take less, and all of it is one text in memory.
const MOST_FILES: usize = 20 * 1024 * 1024;
/// The longest HTML of an appointment.
const MOST_HTML: usize = 1024 * 1024;

/// `PidTagRecordKey`: what tells one store from another.
const RECORD_KEY: u16 = 0x0ff9;
const CREATED: u16 = 0x3007;
const MODIFIED: u16 = 0x3008;
/// Whether an attachment is shown, and what it is to a series ([MS-OXOCAL] 2.2.10.1).
const HIDDEN: u16 = 0x7ffe;
const OF_SERIES: u16 = 0x7ffd;
const PICTURE: u16 = 0x7fff;
/// The name of a file ([MS-OXCMSG] 2.2.2.10).
const LONG_NAME: u16 = 0x3707;

/// What is the same for all items of a file.
#[derive(Debug, Default)]
pub(crate) struct Known {
    names: Names,
    /// What the store is known by.
    store: Vec<u8>,
    /// The names could not be read, so most of what an item says is missing.
    is_damaged: bool,
}

impl Known {
    pub(crate) fn read<R: Read + Seek>(ndb: &mut Ndb<R>) -> Result<Self, Fault> {
        let names = whole(Names::read(ndb))?;
        let store = whole(ndb.node(STORE))?.ok().flatten();
        let store = match store {
            Some(store) => {
                let key = Props::open(ndb, store.node).and_then(|props| props.get(ndb, RECORD_KEY));
                whole(key)?.ok().flatten().and_then(Value::bytes)
            }
            None => None,
        };
        Ok(Self {
            is_damaged: names.is_err(),
            names: names.unwrap_or_default(),
            store: store.unwrap_or_default(),
        })
    }

    /// The checksum of an item's place: the same each time, and another for each item of each file.
    fn place(&self, nid: u32) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"item");
        hash.update((self.store.len() as u64).to_le_bytes());
        hash.update(&self.store);
        hash.update(nid.to_le_bytes());
        hash.finalize().into()
    }

    /// A name for an item that has none: a UUID made of its place (RFC 9562 5.8).
    fn uid(&self, nid: u32) -> String {
        use std::fmt::Write as _;
        let mut place = self.place(nid);
        place[6] = place[6] & 0x0f | 0x80;
        place[8] = place[8] & 0x3f | 0x80;
        let mut uid = String::with_capacity(36);
        for (index, byte) in place.iter().take(16).enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                uid.push('-');
            }
            let _ = write!(uid, "{byte:02x}");
        }
        uid
    }
}

/// An item as it was written.
pub(crate) struct Item {
    pub(crate) kind: ItemKind,
    pub(crate) text: String,
    pub(crate) losses: Vec<Loss>,
}

/// Reads the item in `node`.
pub(crate) fn read<R: Read + Seek>(
    ndb: &mut Ndb<R>,
    options: Options,
    known: &Known,
    nid: u32,
    node: Node,
) -> Result<Item, MessageError> {
    let props = Props::open(ndb, node)?;
    let class = whole(props.get(ndb, id::CLASS))?.unwrap_or_default();
    let class = class.and_then(|class| class.text(None)).unwrap_or_default();
    let kind = ItemKind::of(&class);
    if !matches!(kind, ItemKind::Calendar | ItemKind::Contact) {
        return Err(MessageError::NoItem(kind));
    }
    let mut composer = Composer::new(ndb, options);
    // A message inside the item is none that others would look for by its number: that of the first one would be left open.
    composer.messages = 1;
    composer.salt = known.place(nid);
    if props.damage.is_some() || known.is_damaged {
        composer.lose(LossKind::Field, None);
    }
    let page = composer.pages(&props)?;
    let mut reader = Reader {
        composer,
        known,
        nid,
        class,
        pages: page,
        room: MOST_FILES,
    };
    let text = if kind == ItemKind::Calendar {
        event::write(&mut reader, &props)?
    } else {
        card::write(&mut reader, &props)?
    };
    if reader.composer.ndb.is_doubtful {
        reader.composer.lose(LossKind::Doubtful, None);
    }
    Ok(Item {
        kind,
        text,
        losses: reader.composer.losses,
    })
}

/// What a property is called.
#[derive(Debug, Clone, Copy)]
enum Id {
    /// By the number that it has everywhere.
    Tag(u16),
    /// By its group, and its long id in that.
    Named(&'static [u8; 16], u32),
    /// By its group and its name there.
    Text(&'static [u8; 16], &'static str),
}

/// A file that goes with an item.
struct Attached {
    name: String,
    media_type: String,
    is_picture: bool,
    bytes: Vec<u8>,
}

/// A message that says what is different about one time of a series.
struct Exception {
    props: Props,
    /// When that begins on the clock of whoever changed it.
    start: Option<DateTime>,
}

/// Reads the properties of one item.
struct Reader<'a, 'b, R> {
    composer: Composer<'a, R>,
    known: &'b Known,
    nid: u32,
    class: String,
    pages: super::Pages,
    /// How many bytes its files may still have.
    room: usize,
}

impl<R: Read + Seek> Reader<'_, '_, R> {
    /// A property, whatever it is called; one that is damaged is lost.
    fn value(&mut self, props: &Props, id: Id) -> Result<Option<Value>, Fault> {
        let names = &self.known.names;
        let number = match id {
            Id::Tag(number) => Some(number),
            Id::Named(group, name) => names.number(group, name),
            Id::Text(group, name) => names.text(group, name),
        };
        number.map_or(Ok(None), |number| {
            self.composer.get(props, number, LossKind::Field)
        })
    }

    /// A text without space around it; `None` for an empty one.
    fn words(&mut self, props: &Props, id: Id) -> Result<Option<String>, Fault> {
        let value = self.value(props, id)?;
        Ok(value
            .and_then(|value| value.text(self.pages.text))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty()))
    }

    fn number(&mut self, props: &Props, id: Id) -> Result<Option<i64>, Fault> {
        Ok(self.value(props, id)?.as_ref().and_then(Value::number))
    }

    fn is(&mut self, props: &Props, id: Id) -> Result<Option<bool>, Fault> {
        Ok(match self.value(props, id)? {
            Some(Value::Yes(is_so)) => Some(is_so),
            Some(Value::Number(number)) => Some(number != 0),
            _ => None,
        })
    }

    /// What a clock in UTC showed.
    fn time(&mut self, props: &Props, id: Id) -> Result<Option<DateTime>, Fault> {
        Ok(match self.value(props, id)? {
            Some(Value::Time(ticks)) => clock(ticks),
            _ => None,
        })
    }

    fn bytes(&mut self, props: &Props, id: Id) -> Result<Option<Vec<u8>>, Fault> {
        let value = self.value(props, id)?.and_then(Value::bytes);
        Ok(value.filter(|bytes| !bytes.is_empty()))
    }

    fn subject(&mut self, props: &Props) -> Result<Option<String>, Fault> {
        let subject = self.words(props, Id::Tag(id::SUBJECT))?;
        Ok(subject
            .map(|all| text::subject(&all).trim().to_owned())
            .filter(|subject| !subject.is_empty()))
    }

    fn categories(&mut self, props: &Props) -> Result<Vec<String>, Fault> {
        let value = self.value(props, Id::Text(&PUBLIC, "Keywords"))?;
        let all = value.map(|value| value.texts(self.pages.text));
        let all = all.unwrap_or_default().into_iter();
        Ok(all.map(|name| name.trim().to_owned()).collect())
    }

    /// Something there is no place for is lost, with what it said.
    fn lose_field(&mut self, field: &str, said: &str) {
        let what = format!("{field}: {said}");
        self.composer.lose_one(LossKind::Field, Some(what));
    }

    /// Names what the item says and cannot be written.
    fn lose_fields(&mut self, props: &Props, fields: &[(Id, &str)]) -> Result<(), Fault> {
        for (id, field) in fields {
            let said = self.value(props, *id)?;
            let said = said.map(|value| value.texts(self.pages.text));
            let said = said.unwrap_or_default().join(", ");
            let said = said.trim();
            if !said.is_empty() {
                self.lose_field(field, said);
            }
        }
        Ok(())
    }

    /// What is written about the item: as plain text, and as HTML where it was that.
    fn description(&mut self, props: &Props) -> Result<(String, Option<String>), Fault> {
        let nobody = super::people::People::default();
        let class = std::mem::take(&mut self.class);
        let body = self.composer.body(props, &class, self.pages, &nobody);
        self.class = class;
        let body = body?;
        let plain = body.plain.trim();
        let html = body.html.filter(|_| !plain.is_empty());
        let is_long = html.as_ref().is_some_and(|html| html.len() > MOST_HTML);
        // HTML that is too long for a message has become a file of it.
        let is_apart = body.body != Body::RichText && !body.files.is_empty();
        if is_apart && plain.is_empty() {
            self.composer.lose(LossKind::Text, None);
        } else if !plain.is_empty() && (is_long || is_apart || body.has_look) {
            self.composer.lose(LossKind::Look, None);
        }
        Ok((plain.to_owned(), html.filter(|_| !is_long)))
    }

    /// The files of an item, as far as there is room for them, and the messages that say what is different about single
    /// times of it. Those are no files, and nobody sees them in Outlook.
    fn attached(&mut self, props: &Props) -> Result<(Vec<Attached>, Vec<Exception>), Fault> {
        let flags = self.number(props, Id::Tag(id::FLAGS))?.unwrap_or_default();
        let (mut files, mut exceptions) = (Vec::new(), Vec::new());
        for (row_name, node) in self.composer.attached(props, flags)? {
            self.composer.parts += 1;
            if self.composer.parts > super::MAX_PARTS {
                self.composer.lose(LossKind::File, None);
                break;
            }
            let name = row_name.and_then(|name| name.text(self.pages.text));
            let own = match node {
                Some(node) => whole(Props::open(self.composer.ndb, node))?.ok(),
                None => None,
            };
            let Some(own) = own else {
                self.composer.lose_one(LossKind::File, name);
                continue;
            };
            let of_series = self.number(&own, Id::Tag(OF_SERIES))?.unwrap_or_default();
            if of_series & 2 != 0 {
                if let Some((_, inside)) = self.composer.message_in(&own)? {
                    exceptions.push(Exception {
                        start: self.time(&own, Id::Tag(event::EXCEPTION_START))?,
                        props: inside,
                    });
                } else {
                    self.composer.lose(LossKind::Repetition, None);
                }
                continue;
            }
            let is_picture = self.is(&own, Id::Tag(PICTURE))? == Some(true);
            if self.is(&own, Id::Tag(HIDDEN))? == Some(true) && !is_picture {
                // Outlook's own as a rule, but nobody can say so.
                let name = self.words(&own, Id::Tag(LONG_NAME))?.or(name);
                self.composer.lose_one(LossKind::File, name);
                continue;
            }
            let part = self.composer.file(own, self.pages.text, name, 0)?;
            if let Some(part) = part
                && let Some(bytes) = self.content(&part)?
            {
                files.push(Attached {
                    name: part.name.as_str().to_owned(),
                    media_type: part.media_type.as_str().to_owned(),
                    is_picture,
                    bytes,
                });
            }
        }
        Ok((files, exceptions))
    }

    /// What is in a file; `None`, and a loss, when it is not there or there is no room for it.
    fn content(&mut self, part: &Part) -> Result<Option<Vec<u8>>, Fault> {
        let mut out = Limited {
            bytes: Vec::new(),
            room: self.room,
            is_over: false,
        };
        let name = || Some(part.name.as_str().to_owned());
        let lost = match &part.source {
            Source::Property { props, id } => {
                let read = props.stream(self.composer.ndb, *id, self.room as u64, &mut |bytes| {
                    out.write_all(bytes).map_err(Fault::Output)
                });
                match read {
                    Ok(Some((_, None))) => None,
                    Ok(Some((_, Some(damage)))) if damage != Damage::Limit => {
                        let is_there = !out.bytes.is_empty();
                        Some(if is_there {
                            LossKind::FileEnd
                        } else {
                            LossKind::File
                        })
                    }
                    Err(Fault::Output(_)) => Some(LossKind::File),
                    read => {
                        let _ = whole(read)?;
                        Some(LossKind::File)
                    }
                }
            }
            Source::Message { node, .. } => {
                let part = Part {
                    name: part.name.clone(),
                    media_type: part.media_type.clone(),
                    full_type: None,
                    content_id: None,
                    is_in_text: false,
                    // Its bytes, and not those bytes as lines of a message.
                    source: Source::Message {
                        node: *node,
                        is_encoded: false,
                    },
                };
                match self.composer.write_part(&part, 0, &mut out) {
                    Err(Fault::Output(_)) if out.is_over => Some(LossKind::Message),
                    written => {
                        written?;
                        None
                    }
                }
            }
            // Only texts of messages are that.
            Source::Bytes(bytes) => out.write_all(bytes).err().map(|_| LossKind::File),
        };
        if let Some(what) = lost {
            self.composer.lose_one(what, name());
            if what != LossKind::FileEnd {
                return Ok(None);
            }
        }
        self.room -= out.bytes.len();
        Ok(Some(out.bytes))
    }
}

/// Bytes in memory, up to a number of them.
struct Limited {
    bytes: Vec<u8>,
    room: usize,
    is_over: bool,
}

impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.room - self.bytes.len() {
            self.is_over = true;
            return Err(io::Error::other("there is no more room"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The moment a clock in UTC shows.
fn moment(at: DateTime) -> Option<jiff::Timestamp> {
    Offset::UTC.to_timestamp(at).ok()
}

/// A component as text, with more `lines` in it, each a property as it is written. A property of the component's own that
/// `lines` have too is left out.
fn with_lines(component: &Component, lines: &[String]) -> String {
    let text = component.to_text();
    let Some((first, rest)) = text.split_once("\r\n") else {
        return text;
    };
    let last = format!("END:{}\r\n", component.name());
    let rest = rest.strip_suffix(&last).unwrap_or(rest);
    let name = |line: &str| line.find([':', ';']).unwrap_or(line.len());
    let own = lines.iter().map(|line| &line[..name(line)]);
    let own = own.collect::<HashSet<_>>();
    let mut out = String::with_capacity(text.len() + lines.iter().map(String::len).sum::<usize>());
    out.push_str(first);
    out.push_str("\r\n");
    // Those of the components in it stay behind: a property after one of them is read by nobody.
    let (properties, inside) = match rest.find("\r\nBEGIN:") {
        Some(at) => rest.split_at(at + 2),
        None => (rest, ""),
    };
    let mut is_left_out = false;
    for line in properties.split_inclusive("\r\n") {
        if !line.starts_with([' ', '\t']) {
            is_left_out = own.contains(&line[..name(line)]);
        }
        if !is_left_out {
            out.push_str(line);
        }
    }
    for line in lines {
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(inside);
    out.push_str(&last);
    out
}

#[cfg(test)]
mod tests {
    use my_mail_ical::{Attendee, CalendarTime, Event};

    use super::*;

    /// Hundreds of thousands of lines beside hundreds of thousands of properties: each looked for among all others, that would take hours.
    #[test]
    fn many_lines_take_no_longer_each_than_few() {
        let nothing = CalendarTime::from_moment(jiff::Timestamp::UNIX_EPOCH);
        let mut event = Event::new("a", &nothing, &nothing, jiff::Timestamp::UNIX_EPOCH);
        let guest = |index| {
            let address = my_mail_ical::Address::mailbox(&format!("{index}@example.com"));
            Attendee::new(address, "")
        };
        event.set_attendees(&(0..100_000).map(guest).collect::<Vec<_>>());
        let mut lines: Vec<_> = (0..200_000).map(|index| format!("X-A{index}:1")).collect();
        lines.push("SUMMARY:Another".to_owned());
        let began = std::time::Instant::now();
        let text = with_lines(event.component(), &lines);
        assert!(began.elapsed().as_secs() < 60);
        assert_eq!(text.matches("ATTENDEE").count(), 100_000);
        assert_eq!(text.matches("X-A").count(), 200_000);
        assert_eq!(text.matches("SUMMARY").count(), 1);
        assert!(text.ends_with("SUMMARY:Another\r\nEND:VEVENT\r\n"));
    }
}
