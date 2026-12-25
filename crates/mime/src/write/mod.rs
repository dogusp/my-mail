//! Writing a message as it is sent.
//!
//! The same [`Outgoing`] always gives the same bytes: what is random and what is the time are parts of
//! it. The bytes are ASCII in lines ending in CRLF, so no server on the way has a reason to change
//! them, and they say nothing about the computer or the program.

mod covered;
mod encode;
mod field;
mod private;
mod protected;
mod sealed;

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use my_mail_compose::{
    Attachment, Body, Draft, MessageIdHeader, PictureSource, Recipient, ThreadHeaders,
};
use my_mail_model::{Importance, SafeFileName, Subject, Timestamp};
use sha2::{Digest as _, Sha256};

use self::encode::{TextEncoding, write_base64};
use self::field::{Value, Word, write_field};
use self::private::WithoutPrivate;
use crate::header::date::civil_from_days;
use crate::line_ends::with_crlf;
use crate::media_type::MediaType;
use crate::read::Counter;

pub use self::covered::{Autocrypt, Cover, CoverOptions, Covered, Readers, SubjectOutside};
pub use self::protected::{Hash, Protected};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
/// The largest distance of a time zone from UTC, in minutes.
const MAX_OFFSET: i32 = 24 * 60 - 1;
/// The last second of the year 9999: a year has four digits in a header.
const LAST_SECOND: i64 = 253_402_300_799;

/// Why a message is not written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WriteError {
    /// It could not be written where it goes.
    #[error("the message could not be written")]
    Output(#[source] io::Error),
    /// A file that goes with it could not be read.
    #[error("a file of the message could not be read")]
    File(#[source] io::Error),
    /// A file has another size than when it was added, or other bytes.
    #[error("a file of the message has changed")]
    FileChanged,
    /// The text shows pictures nobody has: parts of the original that were not fetched.
    #[error("{0} pictures of the text are missing")]
    MissingPictures(usize),
    /// An address has letters before the `@` that are not ASCII, and the server does not take them
    /// (SMTPUTF8, RFC 6531).
    #[error("an address needs a server that takes international addresses")]
    NeedsInternationalServer,
    /// The domain of an address cannot exist.
    #[error("the domain of an address is not possible")]
    ImpossibleDomain,
    /// What should be the text of `OpenPGP` is something else.
    #[error("the OpenPGP data is not ASCII text")]
    NotArmoured,
    /// What should be encrypted has not the form of it: everybody might read it. Nothing was written.
    #[error("the body is not encrypted")]
    NotEncrypted,
    /// The body is protected in another way than the message was to be. Nothing was written.
    #[error("the body is not protected as it should be")]
    OtherProtection,
    /// A message for one person in Bcc is for somebody who is not there.
    #[error("the recipient is not in Bcc")]
    NotInBcc,
    /// The key that goes with a message is not for the address it is from.
    #[error("the key is for another address than the message is from")]
    KeyOfAnother,
    /// The computer has no random numbers.
    #[error("no random numbers are available")]
    Random(#[source] getrandom::Error),
}

/// When a message is sent, on the user's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentTime {
    seconds: i64,
    offset_minutes: i32,
}

impl SentTime {
    /// The point `time` where clocks are `offset_minutes` ahead of UTC at that time (behind it when
    /// negative). What no clock shows is cut: an offset of a day, a time before 1970 or after 9999.
    #[must_use]
    pub fn new(time: Timestamp, offset_minutes: i32) -> Self {
        let offset_minutes = offset_minutes.clamp(-MAX_OFFSET, MAX_OFFSET);
        let offset = i64::from(offset_minutes) * 60;
        let seconds = time.unix_millis().div_euclid(1000);
        Self {
            seconds: seconds.clamp(-offset.min(0), LAST_SECOND - offset.max(0)),
            offset_minutes,
        }
    }

    /// `Mon, 14 Dec 2026 09:58:00 +0300`
    fn words(self) -> [Word; 6] {
        let local = self.seconds + i64::from(self.offset_minutes) * 60;
        let (days, second) = (local.div_euclid(86_400), local.rem_euclid(86_400));
        let (year, month, day) = civil_from_days(days);
        let name = |names: &[&'static str], index: i64| {
            let index = usize::try_from(index).ok();
            index
                .and_then(|index| names.get(index))
                .copied()
                .unwrap_or_default()
        };
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let minutes = self.offset_minutes.abs();
        [
            format!("{},", name(&WEEKDAYS, days.rem_euclid(7))),
            day.to_string(),
            name(&MONTHS, month - 1).to_owned(),
            format!("{year:04}"),
            format!(
                "{:02}:{:02}:{:02}",
                second / 3600,
                second / 60 % 60,
                second % 60
            ),
            format!("{sign}{:02}{:02}", minutes / 60, minutes % 60),
        ]
        .map(|word| Word::plain(&word))
    }
}

/// What is random in a message: its `Message-ID` and the lines between its parts. A message that was
/// changed gets a new one.
#[derive(Clone, PartialEq, Eq)]
pub struct Seed([u8; 32]);

impl Seed {
    /// A new one, from the kernel.
    ///
    /// # Errors
    /// When it has none to give.
    pub fn random() -> Result<Self, WriteError> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(WriteError::Random)?;
        Ok(Self(bytes))
    }

    /// The one that was kept.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// For keeping it.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn id(&self) -> String {
        hex_of(&self.0[..16])
    }

    /// The boundary of a multipart. `=_` is in no base64 and no quoted-printable text, and the rest
    /// cannot be guessed by somebody who writes a text or a file that goes with the message.
    fn boundary(&self, number: usize) -> String {
        format!("=_{}_{number}", hex_of(&self.0[16..]))
    }
}

impl fmt::Debug for Seed {
    /// Redacted: with it a message can be made that is taken for this one.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Seed(<redacted>)")
    }
}

fn hex_of(bytes: &[u8]) -> String {
    let digits = bytes.iter().flat_map(|byte| [byte >> 4, byte & 0xf]);
    digits
        .map(encode::hex)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Where the bytes of a file are.
#[derive(Clone, PartialEq, Eq)]
pub enum FileContent {
    /// Here.
    Bytes(Vec<u8>),
    /// In a file, which is read while the message is written.
    File {
        /// Where.
        path: PathBuf,
        /// Its size when it was added. A file that has another one by now is not sent.
        size: u64,
        /// The sum of its bytes when it was added, if that was noted. A file that has another one by now is not sent.
        sha256: Option<[u8; 32]>,
    },
}

impl fmt::Debug for FileContent {
    /// The size only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes(bytes) => write!(formatter, "Bytes({} bytes)", bytes.len()),
            Self::File { size, .. } => write!(formatter, "File({size} bytes)"),
        }
    }
}

impl FileContent {
    const fn size(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::File { size, .. } => *size,
        }
    }

    /// Whether it is a message that names Bcc recipients in its header. For an `.eml` file the user picks:
    /// it is sent as it is, and whoever gets it can read them.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn has_bcc(&self) -> Result<bool, WriteError> {
        let has_bcc = match self {
            Self::Bytes(bytes) => private::has_bcc(bytes.as_slice()),
            Self::File { path, .. } => File::open(path).and_then(private::has_bcc),
        };
        has_bcc.map_err(WriteError::File)
    }

    /// Gives what it holds to `read`, which reads all of it.
    fn read<R>(
        &self,
        read: impl FnOnce(&mut dyn Read) -> Result<R, WriteError>,
    ) -> Result<R, WriteError> {
        let (length, result) = match self {
            Self::Bytes(bytes) => counted(bytes.as_slice(), read)?,
            Self::File { path, sha256, .. } => {
                let mut source = Summed {
                    source: Source(File::open(path).map_err(WriteError::File)?),
                    sum: sha256.map(|_| Sha256::new()),
                };
                let (length, result) = counted(&mut source, read)?;
                let sum = source.sum.map(|sum| <[u8; 32]>::from(sum.finalize()));
                if sum != *sha256 {
                    return Err(WriteError::FileChanged);
                }
                (length, result)
            }
        };
        if length != self.size() {
            return Err(WriteError::FileChanged);
        }
        Ok(result)
    }
}

/// Gives `source` to `read`, and counts the bytes that are read of it.
fn counted<R>(
    source: impl Read,
    read: impl FnOnce(&mut dyn Read) -> Result<R, WriteError>,
) -> Result<(u64, R), WriteError> {
    let mut counted = Counted { source, count: 0 };
    let result = read(&mut counted)?;
    Ok((counted.count, result))
}

struct Counted<R> {
    source: R,
    count: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.source.read(buffer)?;
        self.count += count as u64;
        Ok(count)
    }
}

/// Takes the sum of what is read, when somebody wants it.
struct Summed<R> {
    source: R,
    sum: Option<Sha256>,
}

impl<R: Read> Read for Summed<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.source.read(buffer)?;
        if let Some(sum) = &mut self.sum {
            sum.update(&buffer[..count]);
        }
        Ok(count)
    }
}

/// A file whose errors are told apart from those of the output.
struct Source(File);

#[derive(Debug, thiserror::Error)]
#[error("reading failed")]
struct SourceFailed(#[source] io::Error);

impl Read for Source {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer).map_err(|error| match error.kind() {
            io::ErrorKind::Interrupted => error,
            _ => io::Error::other(SourceFailed(error)),
        })
    }
}

/// An error of writing, or that of the file that was read for it.
fn output(error: io::Error) -> WriteError {
    match error.downcast::<SourceFailed>() {
        Ok(SourceFailed(error)) => WriteError::File(error),
        Err(error) => WriteError::Output(error),
    }
}

/// What is attached, by where it is from. There is no default: whoever attaches something says which it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attached {
    /// A file the user picked, or a part of another message. It arrives byte for byte, an `.eml` file too:
    /// a signature over it stays good. Whether such a file names Bcc recipients says
    /// [`FileContent::has_bcc`].
    File(FileContent),
    /// A message from the user's mailbox, forwarded as an attachment (`message/rfc822`). It goes without
    /// its `Bcc` and without the mark of a draft: the copy in Sent names people the others do not know
    /// of, and nobody sees them there. Everything else stays byte for byte.
    Message(FileContent),
}

impl Attached {
    const fn content(&self) -> &FileContent {
        match self {
            Self::File(content) | Self::Message(content) => content,
        }
    }

    /// Gives what is sent of it to `read`.
    fn read<R>(
        &self,
        read: impl FnOnce(&mut dyn Read) -> Result<R, WriteError>,
    ) -> Result<R, WriteError> {
        self.content().read(|source| match self {
            Self::File(_) => read(source),
            Self::Message(_) => read(&mut WithoutPrivate::new(source)),
        })
    }
}

/// A file or a picture that goes with a message.
#[derive(Clone, PartialEq, Eq)]
pub struct OutgoingFile {
    /// Its name.
    pub name: SafeFileName,
    /// Its type.
    pub media_type: MediaType,
    /// Its `Content-ID`, for a picture in the text.
    pub content_id: Option<String>,
    /// Its bytes, and where they are from.
    pub content: Attached,
}

impl fmt::Debug for OutgoingFile {
    /// Without the name and the Content-ID.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OutgoingFile")
            .field("media_type", &self.media_type.as_str())
            .field("is_inline", &self.content_id.is_some())
            .field("content", &self.content)
            .finish_non_exhaustive()
    }
}

/// An invitation, or an answer to one (RFC 6047), as another version of the text.
#[derive(Clone, PartialEq, Eq)]
pub struct CalendarPart {
    /// The method in it: `REQUEST`, `REPLY`, `CANCEL`. Letters only; others are left out.
    pub method: String,
    /// The `iCalendar` text.
    pub text: String,
}

impl fmt::Debug for CalendarPart {
    /// The size only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "CalendarPart({} bytes)", self.text.len())
    }
}

/// Who the bytes are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriteOptions {
    /// Writes the Bcc recipients too. Only for what stays with the sender: a draft, the copy in Sent,
    /// and a provider that takes the recipients from the header and removes this one itself. What goes
    /// to a mail server by SMTP names them in the envelope and nowhere else.
    pub with_bcc: bool,
    /// Writes addresses with letters that are not ASCII as they are, for a server that takes them
    /// (SMTPUTF8). Only where [`Outgoing::needs_international_server`].
    pub is_international: bool,
    /// The header by which a draft of ours is found again on the server. Never in what is sent.
    pub draft_mark: Option<[u8; 16]>,
}

/// A message to write.
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    /// Who it is from.
    pub from: Recipient,
    /// Where answers go, when not to `from`.
    pub reply_to: Vec<Recipient>,
    /// To.
    pub to: Vec<Recipient>,
    /// Cc.
    pub cc: Vec<Recipient>,
    /// Bcc; see [`WriteOptions::with_bcc`].
    pub bcc: Vec<Recipient>,
    /// The subject.
    pub subject: Subject,
    /// What it answers.
    pub thread: ThreadHeaders,
    /// The importance.
    pub importance: Importance,
    /// When it is sent.
    pub date: SentTime,
    /// The text as HTML; `None` for a message of plain text.
    pub html: Option<Html>,
    /// The text as plain text.
    pub text: PlainText,
    /// An invitation or an answer to one.
    pub calendar: Option<CalendarPart>,
    /// Files, and the pictures the HTML shows, in order.
    pub files: Vec<OutgoingFile>,
    /// What is random in it.
    pub seed: Seed,
}

macro_rules! text {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, Eq, Default)]
        pub struct $name(pub String);

        impl fmt::Debug for $name {
            /// The size only.
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}({} bytes)", stringify!($name), self.0.len())
            }
        }
    };
}

text! {
    /// HTML of ours.
    Html
}
text! {
    /// Plain text, its lines ending in any way.
    PlainText
}

/// A field of the header, and what stands in it.
#[derive(Debug, Clone)]
struct Field {
    name: &'static str,
    words: Vec<Word>,
}

/// Writes the fields of a message, and `MIME-Version`. The fields of its body follow.
fn write_fields(fields: &[Field]) -> String {
    let mut out = String::new();
    for Field { name, words } in fields {
        write_field(&mut out, name, words);
    }
    write_field(&mut out, "MIME-Version", &[Word::plain("1.0")]);
    out
}

/// Whom a header names.
#[derive(Debug, Clone, Copy)]
struct Named<'a> {
    to: &'a [Recipient],
    cc: &'a [Recipient],
    /// `None` where nobody is to learn anything of Bcc.
    bcc: Option<&'a [Recipient]>,
}

/// A part to write.
enum Entity<'a> {
    /// A text of ours.
    Text { kind: Value, text: String },
    /// A file.
    File(&'a OutgoingFile),
    /// Parts in each other.
    Multipart {
        kind: Value,
        boundary: String,
        children: Vec<Entity<'a>>,
    },
}

impl Outgoing {
    /// A message with nothing in it but who it is from.
    #[must_use]
    pub fn new(from: Recipient, date: SentTime, seed: Seed) -> Self {
        Self {
            from,
            reply_to: Vec::new(),
            to: Vec::new(),
            cc: Vec::new(),
            bcc: Vec::new(),
            subject: Subject::default(),
            thread: ThreadHeaders::default(),
            importance: Importance::Normal,
            date,
            html: None,
            text: PlainText::default(),
            calendar: None,
            files: Vec::new(),
            seed,
        }
    }

    /// The message a draft is. `body` is [`Draft::body`], and `content` says where the bytes of an
    /// attachment are, and whether it is a message of the user's.
    ///
    /// # Errors
    /// When the text shows pictures that are not among the attachments.
    pub fn from_draft(
        draft: &Draft,
        body: Body,
        date: SentTime,
        seed: Seed,
        mut content: impl FnMut(&Attachment) -> Attached,
    ) -> Result<Self, WriteError> {
        let parts = draft.parts(&body);
        if !parts.missing.is_empty() {
            return Err(WriteError::MissingPictures(parts.missing.len()));
        }
        let files = parts
            .attachments
            .into_iter()
            .map(|attachment| OutgoingFile {
                name: attachment.name.clone(),
                media_type: MediaType::of_file_name(attachment.name.as_str()),
                content_id: attachment.content_id.clone(),
                content: content(attachment),
            })
            .collect();
        let envelope = draft.envelope();
        Ok(Self {
            to: envelope.to,
            cc: envelope.cc,
            bcc: envelope.bcc,
            subject: draft.subject.clone(),
            thread: draft
                .answering
                .as_ref()
                .map(|answering| answering.headers.clone())
                .unwrap_or_default(),
            importance: draft.importance,
            html: Some(Html(body.html)),
            text: PlainText(body.text),
            files,
            ..Self::new(draft.from.address.clone(), date, seed)
        })
    }

    /// Its `Message-ID`: random, at the domain of the address it is from. It says nothing about the
    /// computer.
    ///
    /// # Errors
    /// When the domain cannot exist.
    pub fn message_id(&self) -> Result<MessageIdHeader, WriteError> {
        format!("<{}@{}>", self.seed.id(), field::domain(&self.from)?)
            .parse()
            .map_err(|_| WriteError::ImpossibleDomain)
    }

    /// Whether it goes only through a server that takes addresses that are not ASCII (SMTPUTF8). A
    /// domain alone needs none: it has a form in ASCII.
    #[must_use]
    pub fn needs_international_server(&self) -> bool {
        std::iter::once(&self.from)
            .chain(&self.reply_to)
            .chain(&self.to)
            .chain(&self.cc)
            .chain(&self.bcc)
            .any(|recipient| !recipient.address().local_part().is_ascii())
    }

    /// Writes the message.
    ///
    /// # Errors
    /// When a file cannot be read or has changed, an address cannot be written, or writing fails.
    /// Some of the message can have been written by then.
    pub fn write(&self, options: &WriteOptions, out: &mut dyn Write) -> Result<(), WriteError> {
        let header = self.header(options)?;
        out.write_all(header.as_bytes()).map_err(output)?;
        self.write_entity(out)
    }

    /// How long it is, in bytes: for the server's limit. The files are read for it.
    ///
    /// # Errors
    /// As for [`write`](Self::write).
    pub fn written_len(&self, options: &WriteOptions) -> Result<u64, WriteError> {
        let mut counter = Counter(0);
        self.write(options, &mut counter)?;
        Ok(counter.0)
    }

    /// Writes the body alone, with the header fields that belong to it. What is signed or encrypted is
    /// written by [`Covered::write_payload`]: that says more about itself.
    ///
    /// # Errors
    /// When a file cannot be read or has changed, or writing fails.
    pub fn write_entity(&self, out: &mut dyn Write) -> Result<(), WriteError> {
        self.entity().write(out, true)
    }

    /// The line of the header that names everybody in Bcc, to stand before a message of [`Covered`](covered::Covered) that names none: for the
    /// copy in the sender's own Sent, or for a provider that reads the recipients there and takes the line out. Empty without any.
    ///
    /// # Errors
    /// When an address cannot be written.
    pub fn bcc_line(&self) -> Result<String, WriteError> {
        if self.bcc.is_empty() {
            return Ok(String::new());
        }
        let words = field::addresses(&self.bcc, self.needs_international_server())?;
        Ok(write_fields(&[Field { name: "Bcc", words }]))
    }

    /// Another number for the same message, which is one of its own then.
    #[must_use]
    pub fn with_seed(mut self, seed: Seed) -> Self {
        self.seed = seed;
        self
    }

    /// The fields that say who, when and what about, and `MIME-Version`.
    fn header(&self, options: &WriteOptions) -> Result<String, WriteError> {
        let named = Named {
            to: &self.to,
            cc: &self.cc,
            bcc: options.with_bcc.then_some(&self.bcc),
        };
        let subject = self.subject.as_str();
        let mark = options.draft_mark.as_ref();
        let fields = self.fields(named, subject, options.is_international, mark)?;
        Ok(write_fields(&fields))
    }

    /// The fields that say who, when and what about.
    fn fields(
        &self,
        named: Named<'_>,
        subject: &str,
        is_international: bool,
        draft_mark: Option<&[u8; 16]>,
    ) -> Result<Vec<Field>, WriteError> {
        let people = |people: &[Recipient]| field::addresses(people, is_international);
        let mut all = Vec::new();
        let mut add = |name, words| all.push(Field { name, words });
        add("Date", self.date.words().to_vec());
        add("From", people(std::slice::from_ref(&self.from))?);
        for (name, those) in [
            ("Reply-To", &self.reply_to[..]),
            ("To", named.to),
            ("Cc", named.cc),
            ("Bcc", named.bcc.unwrap_or_default()),
        ] {
            if !those.is_empty() {
                add(name, people(those)?);
            }
        }
        if named.bcc.is_none() && named.to.is_empty() && named.cc.is_empty() {
            // Without any recipient a message looks broken, and some servers add who it came to.
            add("To", vec![Word::plain("undisclosed-recipients:;")]);
        }
        add("Subject", field::text(subject, "Subject"));
        add("Message-ID", field::ids([&self.message_id()?]));
        if let Some(id) = &self.thread.in_reply_to {
            add("In-Reply-To", field::ids([id]));
        }
        if !self.thread.references.is_empty() {
            add("References", field::ids(&self.thread.references));
        }
        let importance = match self.importance {
            Importance::Normal => None,
            // The second is what Thunderbird and Apple Mail read.
            Importance::High => Some(("high", "1")),
            Importance::Low => Some(("low", "5")),
        };
        if let Some((importance, priority)) = importance {
            add("Importance", vec![Word::plain(importance)]);
            add("X-Priority", vec![Word::plain(priority)]);
        }
        if let Some(mark) = draft_mark {
            add("X-My-Mail-Draft", vec![Word::plain(&hex_of(mark))]);
        }
        Ok(all)
    }

    /// The parts in each other, as Outlook, Gmail and Apple Mail expect them:
    /// `mixed(alternative(text, related(html, pictures), calendar), files)`, without the levels that
    /// would hold one part only.
    fn entity(&self) -> Entity<'_> {
        let utf8 = |kind: &str| Value::new(kind).with("charset", "utf-8");
        let text = Entity::Text {
            kind: utf8("text/plain"),
            text: with_crlf(&self.text.0),
        };
        let (pictures, files): (Vec<_>, Vec<_>) = self
            .files
            .iter()
            .partition(|file| self.html.is_some() && file.content_id.is_some());
        let mut versions = vec![text];
        if let Some(html) = &self.html {
            let html = Entity::Text {
                kind: utf8("text/html"),
                text: with_crlf(&self.with_possible_ids(&html.0)),
            };
            versions.push(if pictures.is_empty() {
                html
            } else {
                let mut children = vec![html];
                children.extend(pictures.into_iter().map(Entity::File));
                Entity::Multipart {
                    kind: Value::new("multipart/related").with_quoted("type", "text/html"),
                    boundary: self.seed.boundary(2),
                    children,
                }
            });
        }
        if let Some(calendar) = &self.calendar {
            let method = calendar.method.chars().filter(char::is_ascii_alphabetic);
            let method = method.collect::<String>().to_ascii_uppercase();
            versions.push(Entity::Text {
                kind: utf8("text/calendar").with("method", &method),
                text: with_crlf(&calendar.text),
            });
        }
        let body = Entity::of("multipart/alternative", self.seed.boundary(1), versions);
        let mut children = vec![body];
        children.extend(files.into_iter().map(Entity::File));
        Entity::of("multipart/mixed", self.seed.boundary(0), children)
    }

    /// The HTML with the Content-IDs a header can hold. Those of the original of an answer can be
    /// anything; what is no id is [another one](possible_id) here and in the picture's own header.
    fn with_possible_ids(&self, html: &str) -> String {
        let mut html = html.to_owned();
        let ids = self
            .files
            .iter()
            .filter_map(|file| file.content_id.as_deref());
        for id in ids.filter(|id| !is_possible_id(id)) {
            let url = PictureSource::Inline(id.to_owned()).url();
            let new = PictureSource::Inline(possible_id(id)).url();
            let mut out = String::with_capacity(html.len());
            let mut rest = html.as_str();
            while let Some(at) = rest.find(&url) {
                let after = &rest[at + url.len()..];
                // The start of a longer one is another id.
                let is_whole = !after.starts_with(|c: char| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, '-' | '.' | '_' | '~' | '@' | '+' | '=' | '$' | '%')
                });
                out.push_str(&rest[..at]);
                out.push_str(if is_whole { &new } else { &url });
                rest = after;
            }
            out.push_str(rest);
            html = out;
        }
        html
    }
}

/// Whether a Content-ID can stand in its header (`msg-id` of RFC 5322, generously).
fn is_possible_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 900
        && id
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>'))
}

/// The id a picture gets in place of an impossible one: its bytes in hexadecimal, so two stay two.
fn possible_id(id: &str) -> String {
    if is_possible_id(id) {
        return id.to_owned();
    }
    let bytes = id.as_bytes();
    // Of a very long one the start and the end.
    let end = bytes.len().saturating_sub(200).max(bytes.len().min(200));
    format!(
        "{}.{}@picture",
        hex_of(&bytes[..bytes.len().min(200)]),
        hex_of(&bytes[end..])
    )
}

impl Entity<'_> {
    /// A multipart, or the only part when there is one.
    fn of(kind: &str, boundary: String, mut children: Vec<Self>) -> Self {
        match children.pop() {
            Some(only) if children.is_empty() => only,
            last => {
                children.extend(last);
                Self::Multipart {
                    kind: Value::new(kind),
                    boundary,
                    children,
                }
            }
        }
    }

    /// The same as what is signed (`hp="clear"`) or encrypted (`hp="cipher"`) as a whole (RFC 9788, 2.1.1). That is said of
    /// a text or a multipart, which the root of a message always is; a file alone gets a multipart around it.
    fn meant_as(self, meant: &str, seed: &Seed) -> Self {
        match self {
            Self::Text { kind, text } => Self::Text {
                kind: kind.with_quoted("hp", meant),
                text,
            },
            Self::Multipart {
                kind,
                boundary,
                children,
            } => Self::Multipart {
                kind: kind.with_quoted("hp", meant),
                boundary,
                children,
            },
            file @ Self::File(_) => Self::Multipart {
                kind: Value::new("multipart/mixed").with_quoted("hp", meant),
                boundary: seed.boundary(0),
                children: vec![file],
            },
        }
    }

    /// Writes its header and body. The last line of the outermost part has a line end; that of the
    /// others is the one before the boundary.
    fn write(&self, out: &mut dyn Write, is_outermost: bool) -> Result<(), WriteError> {
        let mut header = String::new();
        match self {
            Self::Text { kind, text } => {
                let encoding = TextEncoding::of(text);
                write_field(&mut header, "Content-Type", kind.words());
                write_encoding(&mut header, encoding.name());
                header.push_str("\r\n");
                out.write_all(header.as_bytes()).map_err(output)?;
                encoding.write(text, out).map_err(output)?;
                if is_outermost && !(text.ends_with("\r\n") && encoding != TextEncoding::Base64) {
                    out.write_all(b"\r\n").map_err(output)?;
                }
                Ok(())
            }
            Self::File(file) => file.write(out),
            Self::Multipart {
                kind,
                boundary,
                children,
            } => {
                write_multipart_header(&mut header, kind, boundary);
                out.write_all(header.as_bytes()).map_err(output)?;
                for child in children {
                    write!(out, "--{boundary}\r\n").map_err(output)?;
                    child.write(out, false)?;
                    out.write_all(b"\r\n").map_err(output)?;
                }
                write!(out, "--{boundary}--").map_err(output)?;
                if is_outermost {
                    out.write_all(b"\r\n").map_err(output)?;
                }
                Ok(())
            }
        }
    }
}

fn write_encoding(header: &mut String, name: &str) {
    write_field(header, "Content-Transfer-Encoding", &[Word::plain(name)]);
}

fn write_multipart_header(header: &mut String, kind: &Value, boundary: &str) {
    let kind = kind.clone().with_quoted("boundary", boundary);
    write_field(header, "Content-Type", kind.words());
    header.push_str("\r\n");
}

impl OutgoingFile {
    fn write(&self, out: &mut dyn Write) -> Result<(), WriteError> {
        let known_type = match self.content {
            Attached::File(_) => self.media_type.clone(),
            Attached::Message(_) => MediaType::known("message/rfc822"),
        };
        let is_message = known_type.as_str() == "message/rfc822";
        // A message inside a message may not be encoded (RFC 2046, 5.2.1). One that could not go as
        // it is becomes a file with the same bytes, which every program opens by its name.
        let is_as_it_is = is_message && self.content.read(is_seven_bit)?;
        let media_type = if is_message && !is_as_it_is || known_type.main_type() == "multipart" {
            MediaType::octet_stream()
        } else {
            known_type
        };
        let name = self.name.as_str();
        let mut header = String::new();
        let kind = Value::new(media_type.as_str()).with_old_name(name);
        write_field(&mut header, "Content-Type", kind.words());
        write_encoding(&mut header, if is_as_it_is { "7bit" } else { "base64" });
        let disposition = if self.content_id.is_some() {
            "inline"
        } else {
            "attachment"
        };
        let disposition = Value::new(disposition).with_name(name);
        write_field(&mut header, "Content-Disposition", disposition.words());
        if let Some(id) = &self.content_id {
            let id = Word::plain(&format!("<{}>", possible_id(id)));
            write_field(&mut header, "Content-ID", &[id]);
        }
        header.push_str("\r\n");
        out.write_all(header.as_bytes()).map_err(output)?;
        self.content.read(|source| {
            let written = if is_as_it_is {
                io::copy(source, out).map(|_| ())
            } else {
                write_base64(source, out)
            };
            written.map_err(output)
        })
    }
}

/// Whether a message can go as it is: ASCII in lines that are not too long and end in CRLF.
fn is_seven_bit(source: &mut dyn Read) -> Result<bool, WriteError> {
    let mut buffer = vec![0; 64 * 1024];
    let mut width = 0;
    let mut is_safe = true;
    let mut after_cr = false;
    loop {
        let length = encode::read_full(source, &mut buffer).map_err(output)?;
        for byte in &buffer[..length] {
            // A CR and a LF only together.
            is_safe &= after_cr == (*byte == b'\n') && byte.is_ascii() && *byte != 0;
            after_cr = *byte == b'\r';
            width = if *byte == b'\n' { 0 } else { width + 1 };
            // With its CR.
            is_safe &= width <= encode::MAX_LINE + 1;
        }
        if length < buffer.len() {
            return Ok(is_safe && !after_cr);
        }
    }
}

#[cfg(test)]
mod tests;
