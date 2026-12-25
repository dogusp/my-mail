//! What a server answers, as types.
//!
//! [`parse`] reads one whole answer. An answer that is well-formed but unknown becomes
//! [`Untagged::Unknown`] and is passed over; one that cannot be read ends the connection. The
//! parts of an answer that a stranger's mail decides (dates, structures, keywords) never do that:
//! what cannot be read there is missing, and the mail is still shown.

use std::fmt;

use my_mail_model::{Day, Timestamp};
use my_mail_net::ServerText;

use crate::capability::Capabilities;
use crate::lexer::{Cursor, Malformed, Piece};
use crate::mutf7::{self, MailboxName};
use crate::structure::{self, Structure, UnreadableStructure};
use crate::uids::{Uid, UidList, UidSet, UidValidity};

/// The most keywords kept of one message, and their longest length.
const MAX_KEYWORDS: usize = 100;
const MAX_KEYWORD_LEN: usize = 255;
/// The most attributes kept of one folder.
const MAX_ATTRIBUTES: usize = 50;
/// The longest id of a folder, message or conversation (RFC 8474).
const MAX_OBJECT_ID_LEN: usize = 255;

/// A number that grows with every change in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModSeq(u64);

impl ModSeq {
    /// A number of changes; 0 is none, and more than 63 bits is not allowed.
    #[must_use]
    pub const fn new(value: u64) -> Option<Self> {
        if value == 0 || value > i64::MAX as u64 {
            None
        } else {
            Some(Self(value))
        }
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A keyword on a message: a category, `$Forwarded`, or another client's mark. `Debug` does not
/// show it, because the user chose the word.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Keyword(String);

impl Keyword {
    /// A keyword as the protocol allows it: visible ASCII without `(`, `)`, `{`, `%`, `*`, `"`, `\`
    /// and `]`, up to 255 characters.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let good = !text.is_empty()
            && text.len() <= MAX_KEYWORD_LEN
            && text.bytes().all(|b| {
                b.is_ascii_graphic()
                    && !matches!(b, b'(' | b')' | b'{' | b'%' | b'*' | b'"' | b'\\' | b']')
            });
        good.then(|| Self(text.to_owned()))
    }

    /// `$Forwarded`: the message was forwarded.
    #[must_use]
    pub fn forwarded() -> Self {
        Self("$Forwarded".to_owned())
    }

    /// `$Junk`: the user or a filter took it for junk.
    #[must_use]
    pub fn junk() -> Self {
        Self("$Junk".to_owned())
    }

    /// `$NotJunk`: the user said that it is none.
    #[must_use]
    pub fn not_junk() -> Self {
        Self("$NotJunk".to_owned())
    }

    /// The word.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether both are the same keyword: case makes no difference.
    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl fmt::Debug for Keyword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[keyword]")
    }
}

/// The flags of a message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the five flags are independent of each other"
)]
pub struct Flags {
    /// `\Seen`: read.
    pub seen: bool,
    /// `\Answered`.
    pub answered: bool,
    /// `\Flagged`.
    pub flagged: bool,
    /// `\Deleted`: marked to be removed; my-mail treats it as gone from the folder.
    pub deleted: bool,
    /// `\Draft`.
    pub draft: bool,
    /// The keywords, up to 100.
    pub keywords: Vec<Keyword>,
}

impl Flags {
    /// Whether the message has this keyword.
    #[must_use]
    pub fn has(&self, keyword: &Keyword) -> bool {
        self.keywords.iter().any(|known| known.is(keyword))
    }

    fn add(&mut self, word: &[u8]) {
        let is = |flag: &str| word.eq_ignore_ascii_case(flag.as_bytes());
        if is("\\Seen") {
            self.seen = true;
        } else if is("\\Answered") {
            self.answered = true;
        } else if is("\\Flagged") {
            self.flagged = true;
        } else if is("\\Deleted") {
            self.deleted = true;
        } else if is("\\Draft") {
            self.draft = true;
        } else if self.keywords.len() < MAX_KEYWORDS
            && let Some(keyword) = std::str::from_utf8(word).ok().and_then(Keyword::new)
            && !self.has(&keyword)
        {
            self.keywords.push(keyword);
        }
    }

    /// About how much memory it takes.
    pub(crate) fn weight(&self) -> usize {
        self.keywords
            .iter()
            .map(|keyword| keyword.0.len() + 24)
            .sum::<usize>()
            + 32
    }
}

/// Which flags a folder keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PermanentFlags {
    /// The flags and keywords that can be changed for good.
    pub flags: Flags,
    /// Whether new keywords can be made (`\*`).
    pub any_keyword: bool,
}

/// How a command or a connection fared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// `OK`.
    Ok,
    /// `NO`: refused.
    No,
    /// `BAD`: not understood.
    Bad,
    /// `BYE`: the server closes the connection.
    Bye,
    /// `PREAUTH`: signed in without a password.
    PreAuth,
}

/// What a server says for programs, in brackets before its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Code {
    /// The capabilities.
    Capability(Capabilities),
    /// The flags that can be changed.
    PermanentFlags(PermanentFlags),
    /// The folder is open for reading only.
    ReadOnly,
    /// The folder is open for changes.
    ReadWrite,
    /// The target folder does not exist and could be made.
    TryCreate,
    /// The UID the next message will get at least.
    UidNext(Option<Uid>),
    /// The generation of the UIDs.
    UidValidity(Option<UidValidity>),
    /// The number of the last change.
    HighestModSeq(Option<ModSeq>),
    /// The folder does not count changes.
    NoModSeq,
    /// These messages had been changed meanwhile and were left alone.
    Modified(UidSet),
    /// Messages were copied or moved: the new generation, the old and the new UIDs.
    CopyUid {
        /// The generation of the target folder.
        validity: UidValidity,
        /// The UIDs in the source folder.
        from: UidList,
        /// The UIDs in the target folder, in the same order.
        to: UidList,
    },
    /// Messages were added.
    AppendUid {
        /// The generation of the folder.
        validity: UidValidity,
        /// The new UIDs.
        uids: UidList,
    },
    /// What follows belongs to the newly opened folder.
    Closed,
    /// The lasting id of the folder.
    MailboxId(ObjectId),
    /// Only so many messages were worked on.
    MessageLimit {
        /// The most messages of one command.
        limit: u64,
        /// The lowest UID the server looked at; the rest has to be asked for again.
        lowest: Option<Uid>,
    },
    /// Too much changed to say what; the server stopped telling.
    NotificationOverflow,
    /// Any other code, in capitals, without what follows it.
    Word(String),
}

/// An id the server gives to a folder, message or conversation (RFC 8474).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(String);

impl ObjectId {
    fn read(raw: &[u8]) -> Option<Self> {
        let good = !raw.is_empty()
            && raw.len() <= MAX_OBJECT_ID_LEN
            && raw
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        good.then(|| Self(String::from_utf8_lossy(raw).into_owned()))
    }

    /// The id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A status with its code and words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusLine {
    /// How it went.
    pub status: Status,
    /// What programs read.
    pub code: Option<Code>,
    /// What people read.
    pub text: ServerText,
}

/// The counts of a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderStatus {
    /// How many messages.
    pub messages: Option<u32>,
    /// How many unread.
    pub unseen: Option<u32>,
    /// The UID the next message will get at least.
    pub uid_next: Option<Uid>,
    /// The generation of the UIDs.
    pub uid_validity: Option<UidValidity>,
    /// The number of the last change.
    pub highest_modseq: Option<ModSeq>,
    /// The size of all messages in bytes.
    pub size: Option<u64>,
    /// The lasting id of the folder.
    pub mailbox_id: Option<ObjectId>,
}

/// A folder as `LIST` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// Its name.
    pub name: MailboxName,
    /// What separates the levels of a name; `None` when there are none.
    pub delimiter: Option<char>,
    /// The attributes in small letters, such as `\noselect` or `\sent`.
    pub attributes: Vec<String>,
}

/// The prefixes under which folders lie (`NAMESPACE`), as the server writes them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Namespaces {
    /// The user's own folders.
    pub personal: Vec<(Vec<u8>, Option<char>)>,
    /// Other people's.
    pub others: Vec<(Vec<u8>, Option<char>)>,
    /// Shared ones.
    pub shared: Vec<(Vec<u8>, Option<char>)>,
}

/// Content fetched from a message.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Fetched {
    /// Which section, in capitals, such as `2.1` or `HEADER.FIELDS (DATE)`.
    pub section: String,
    /// From which byte on, when a portion was asked for.
    pub origin: Option<u64>,
    /// The bytes; `None` when the server has none.
    pub bytes: Option<Vec<u8>>,
}

impl fmt::Debug for Fetched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Fetched({}, {:?} bytes)",
            self.section,
            self.bytes.as_ref().map(Vec::len)
        )
    }
}

/// Gmail's own data of a message.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GmailData {
    /// The id of the message, the same number as in the Gmail API.
    pub message_id: Option<u64>,
    /// The id of the conversation.
    pub thread_id: Option<u64>,
    /// The labels, as Gmail writes them (modified UTF-7).
    pub labels: Option<Vec<Vec<u8>>>,
}

impl GmailData {
    /// Whether the message is in the inbox or has a label of the user's that is none of `known`, which are whole names; `None` when the
    /// server didn't say its labels. Gmail's own labels begin with `\` and are no doing of the user's, but for the inbox.
    #[must_use]
    pub fn is_elsewhere(&self, known: &[&str]) -> Option<bool> {
        let is_known = |name: &str| known.iter().any(|one| one.eq_ignore_ascii_case(name));
        let is_new = |label: &Vec<u8>| {
            if label.starts_with(b"\\") {
                return label.eq_ignore_ascii_case(b"\\Inbox") && !is_known("INBOX");
            }
            let written = std::str::from_utf8(label).is_ok_and(is_known);
            !written && !mutf7::decode(label).is_some_and(|name| is_known(&name))
        };
        Some(self.labels.as_ref()?.iter().any(is_new))
    }
}

impl fmt::Debug for GmailData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GmailData")
    }
}

/// What a `FETCH` said about one message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FetchedMessage {
    /// Its place in the folder at this moment.
    pub sequence: u32,
    /// Its UID.
    pub uid: Option<Uid>,
    /// Its flags.
    pub flags: Option<Flags>,
    /// The number of its last change.
    pub modseq: Option<ModSeq>,
    /// When it arrived.
    pub received: Option<Timestamp>,
    /// Its size in bytes, as the server says.
    pub size: Option<u64>,
    /// Its parts.
    pub structure: Option<Result<Structure, UnreadableStructure>>,
    /// Fetched content.
    pub contents: Vec<Fetched>,
    /// The preview the server made, when it has one.
    pub preview: Option<String>,
    /// The lasting id of the message.
    pub email_id: Option<ObjectId>,
    /// The id of its conversation.
    pub thread_id: Option<ObjectId>,
    /// Gmail's own data.
    pub gmail: Option<GmailData>,
}

/// Search results.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// The UIDs (or places, when those were asked for).
    pub uids: UidSet,
    /// How many match in all, when the server says so.
    pub count: Option<u64>,
}

/// An answer that is not the end of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Untagged {
    /// `* OK`, `* NO`, `* BAD`: a remark.
    Status(StatusLine),
    /// The capabilities.
    Capability(Capabilities),
    /// The extensions that were switched on, in capitals.
    Enabled(Vec<String>),
    /// A folder.
    List(Listed),
    /// The counts of a folder.
    FolderStatus(MailboxName, FolderStatus),
    /// Search results.
    Search(Found),
    /// The flags in use.
    Flags(Flags),
    /// How many messages the open folder has.
    Exists(u32),
    /// The message at this place was removed, and all behind it moved up.
    Expunge(u32),
    /// These messages are gone.
    Vanished {
        /// Whether that happened before the folder was opened.
        earlier: bool,
        /// Which.
        uids: UidSet,
    },
    /// Something about a message.
    Fetch(Box<FetchedMessage>),
    /// Where folders lie.
    Namespace(Namespaces),
    /// Something else, passed over.
    Unknown,
}

/// One answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Response {
    /// The end of a command.
    Tagged(String, StatusLine),
    /// The server waits for more.
    GoOn(Vec<u8>),
    Untagged(Untagged),
}

/// Reads one answer. `utf8` says how folder names are written.
pub(crate) fn parse(pieces: &[Piece], utf8: bool) -> Result<Response, Malformed> {
    let mut cursor = Cursor::new(pieces);
    if cursor.eat(b'+') {
        cursor.eat(b' ');
        return Ok(Response::GoOn(cursor.line().to_vec()));
    }
    let tag = cursor.atom()?;
    cursor.spaces();
    if tag != b"*" {
        let word = cursor.atom()?;
        let Some(status @ (Status::Ok | Status::No | Status::Bad)) = status_word(word) else {
            return Err(Malformed("a command ended without a result"));
        };
        let tag = std::str::from_utf8(tag).map_err(|_| Malformed("a tag is not text"))?;
        return Ok(Response::Tagged(
            tag.to_owned(),
            status_line(status, cursor),
        ));
    }
    untagged(cursor, utf8).map(Response::Untagged)
}

fn untagged(mut cursor: Cursor<'_>, utf8: bool) -> Result<Untagged, Malformed> {
    let word = cursor.atom()?;
    if let Some(status) = status_word(word) {
        return Ok(Untagged::Status(status_line(status, cursor)));
    }
    cursor.spaces();
    if word.first().is_some_and(u8::is_ascii_digit) {
        let number = crate::lexer::number(word)
            .and_then(|number| u32::try_from(number).ok())
            .ok_or(Malformed("a message number is out of range"))?;
        let what = cursor.atom()?.to_ascii_uppercase();
        return match what.as_slice() {
            b"EXISTS" => Ok(Untagged::Exists(number)),
            b"EXPUNGE" if number > 0 => Ok(Untagged::Expunge(number)),
            b"FETCH" if number > 0 => {
                cursor.spaces();
                fetch(cursor, number).map(|message| Untagged::Fetch(Box::new(message)))
            }
            b"EXPUNGE" | b"FETCH" => Err(Malformed("a message number is out of range")),
            _ => Ok(Untagged::Unknown),
        };
    }
    match word.to_ascii_uppercase().as_slice() {
        b"CAPABILITY" => Ok(Untagged::Capability(Capabilities::new(
            cursor.line().split(|b| *b == b' '),
        ))),
        b"ENABLED" => Ok(Untagged::Enabled(
            cursor
                .line()
                .split(|b| *b == b' ')
                .filter(|word| !word.is_empty())
                .take(MAX_ATTRIBUTES)
                .map(|word| String::from_utf8_lossy(word).to_ascii_uppercase())
                .collect(),
        )),
        b"LIST" => list(cursor, utf8),
        b"STATUS" => folder_status(cursor, utf8),
        b"SEARCH" => search(cursor),
        b"ESEARCH" => esearch(cursor),
        b"FLAGS" => flags(&mut cursor).map(|(flags, _)| Untagged::Flags(flags)),
        b"VANISHED" => {
            let earlier = cursor.eat(b'(');
            if earlier {
                if !cursor.atom()?.eq_ignore_ascii_case(b"EARLIER") {
                    return Err(Malformed("a removal that is not understood"));
                }
                cursor.expect(b')', "a removal that is not understood")?;
                cursor.spaces();
            }
            let uids = UidList::parse(cursor.atom()?)?.to_set();
            Ok(Untagged::Vanished { earlier, uids })
        }
        b"NAMESPACE" => namespaces(cursor).map(Untagged::Namespace),
        _ => Ok(Untagged::Unknown),
    }
}

fn status_word(word: &[u8]) -> Option<Status> {
    [
        ("OK", Status::Ok),
        ("NO", Status::No),
        ("BAD", Status::Bad),
        ("BYE", Status::Bye),
        ("PREAUTH", Status::PreAuth),
    ]
    .into_iter()
    .find_map(|(name, status)| word.eq_ignore_ascii_case(name.as_bytes()).then_some(status))
}

/// `[CODE …] words`. Whatever is wrong with a code, the status itself stays readable.
fn status_line(status: Status, mut cursor: Cursor<'_>) -> StatusLine {
    cursor.spaces();
    let line = cursor.line();
    let (code, text) = match line.strip_prefix(b"[") {
        Some(inside) => match code_end(inside) {
            Some(end) => (code(&inside[..end]), &inside[end + 1..]),
            None => (None, line),
        },
        None => (None, line),
    };
    StatusLine {
        status,
        code,
        text: ServerText::new(text),
    }
}

/// Where the code ends: the first `]` outside quotation marks.
fn code_end(inside: &[u8]) -> Option<usize> {
    let mut quoted = false;
    let mut escaped = false;
    for (at, byte) in inside.iter().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b']' if !quoted => return Some(at),
            _ => {}
        }
    }
    None
}

fn code(inside: &[u8]) -> Option<Code> {
    let pieces = [Piece::Line(inside.to_vec())];
    let mut cursor = Cursor::new(&pieces);
    cursor.spaces();
    let word = cursor.atom().ok()?.to_ascii_uppercase();
    cursor.spaces();
    let code = match word.as_slice() {
        b"CAPABILITY" => Code::Capability(Capabilities::new(cursor.line().split(|b| *b == b' '))),
        b"PERMANENTFLAGS" => {
            let (flags, any_keyword) = flags(&mut cursor).ok()?;
            Code::PermanentFlags(PermanentFlags { flags, any_keyword })
        }
        b"READ-ONLY" => Code::ReadOnly,
        b"READ-WRITE" => Code::ReadWrite,
        b"TRYCREATE" => Code::TryCreate,
        b"UIDNEXT" => Code::UidNext(cursor.number32().ok().and_then(Uid::new)),
        b"UIDVALIDITY" => Code::UidValidity(cursor.number32().ok().and_then(UidValidity::new)),
        b"HIGHESTMODSEQ" => Code::HighestModSeq(cursor.number().ok().and_then(ModSeq::new)),
        b"NOMODSEQ" => Code::NoModSeq,
        b"MODIFIED" => Code::Modified(UidList::parse(cursor.atom().ok()?).ok()?.to_set()),
        b"COPYUID" => {
            let validity = UidValidity::new(cursor.number32().ok()?)?;
            cursor.spaces();
            let from = UidList::parse(cursor.atom().ok()?).ok()?;
            cursor.spaces();
            let to = UidList::parse(cursor.atom().ok()?).ok()?;
            Code::CopyUid { validity, from, to }
        }
        b"APPENDUID" => {
            let validity = UidValidity::new(cursor.number32().ok()?)?;
            cursor.spaces();
            let uids = UidList::parse(cursor.atom().ok()?).ok()?;
            Code::AppendUid { validity, uids }
        }
        b"CLOSED" => Code::Closed,
        b"MAILBOXID" => Code::MailboxId(object_id(&mut cursor).ok()??),
        b"MESSAGELIMIT" => {
            let limit = cursor.number().ok()?;
            cursor.spaces();
            let lowest = cursor.number32().ok().and_then(Uid::new);
            Code::MessageLimit { limit, lowest }
        }
        b"NOTIFICATIONOVERFLOW" => Code::NotificationOverflow,
        _ => {
            let word = &word[..word.len().min(64)];
            if !word.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') {
                return None;
            }
            Code::Word(String::from_utf8_lossy(word).into_owned())
        }
    };
    Some(code)
}

/// A list of flags in brackets, and whether `\*` is among them.
fn flags(cursor: &mut Cursor<'_>) -> Result<(Flags, bool), Malformed> {
    cursor.expect(b'(', "a list of flags is missing")?;
    let mut flags = Flags::default();
    let mut any = false;
    loop {
        cursor.spaces();
        if cursor.eat(b')') {
            return Ok((flags, any));
        }
        let word = cursor.astring()?;
        if word.as_ref() == b"\\*" {
            any = true;
        } else {
            flags.add(&word);
        }
    }
}

fn delimiter(cursor: &mut Cursor<'_>) -> Result<Option<char>, Malformed> {
    Ok(cursor
        .nstring()?
        .as_deref()
        .and_then(|text| std::str::from_utf8(text).ok())
        .and_then(|text| {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        }))
}

fn list(mut cursor: Cursor<'_>, utf8: bool) -> Result<Untagged, Malformed> {
    cursor.expect(b'(', "a folder without attributes")?;
    let mut attributes = Vec::new();
    loop {
        cursor.spaces();
        if cursor.eat(b')') {
            break;
        }
        let word = cursor.astring()?;
        if attributes.len() < MAX_ATTRIBUTES && word.len() <= 64 {
            attributes.push(String::from_utf8_lossy(&word).to_ascii_lowercase());
        }
    }
    cursor.spaces();
    let delimiter = delimiter(&mut cursor)?;
    cursor.spaces();
    let raw = cursor.astring()?;
    // More about the folder may follow (`CHILDINFO`); nothing there is needed.
    Ok(match MailboxName::from_wire(&raw, utf8) {
        Some(name) => Untagged::List(Listed {
            name,
            delimiter,
            attributes,
        }),
        None => Untagged::Unknown,
    })
}

fn object_id(cursor: &mut Cursor<'_>) -> Result<Option<ObjectId>, Malformed> {
    cursor.spaces();
    if !cursor.eat(b'(') {
        // `THREADID NIL`: the server does not say.
        cursor.nstring()?;
        return Ok(None);
    }
    cursor.spaces();
    let id = ObjectId::read(&cursor.astring()?);
    cursor.spaces();
    cursor.expect(b')', "an id does not end")?;
    Ok(id)
}

fn folder_status(mut cursor: Cursor<'_>, utf8: bool) -> Result<Untagged, Malformed> {
    let raw = cursor.astring()?;
    let name = MailboxName::from_wire(&raw, utf8);
    cursor.spaces();
    cursor.expect(b'(', "the counts of a folder are missing")?;
    let mut status = FolderStatus::default();
    loop {
        cursor.spaces();
        if cursor.eat(b')') {
            break;
        }
        let item = cursor.atom()?.to_ascii_uppercase();
        cursor.spaces();
        match item.as_slice() {
            b"MESSAGES" => status.messages = Some(cursor.number32()?),
            b"UNSEEN" => status.unseen = Some(cursor.number32()?),
            b"UIDNEXT" => status.uid_next = Uid::new(cursor.number32()?),
            b"UIDVALIDITY" => status.uid_validity = UidValidity::new(cursor.number32()?),
            b"HIGHESTMODSEQ" => status.highest_modseq = ModSeq::new(cursor.number()?),
            b"SIZE" => status.size = Some(cursor.number()?),
            b"MAILBOXID" => status.mailbox_id = object_id(&mut cursor)?,
            _ => cursor.skip_value()?,
        }
    }
    Ok(name.map_or(Untagged::Unknown, |name| {
        Untagged::FolderStatus(name, status)
    }))
}

fn search(mut cursor: Cursor<'_>) -> Result<Untagged, Malformed> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    loop {
        cursor.spaces();
        if cursor.is_at_end() {
            break;
        }
        if cursor.peek() == Some(b'(') {
            // `(MODSEQ n)` at the end.
            cursor.skip_value()?;
            continue;
        }
        let number = cursor.number32()?;
        if number == 0 {
            return Err(Malformed("a message number is out of range"));
        }
        match ranges.last_mut() {
            Some(last) if last.1.checked_add(1) == Some(number) => last.1 = number,
            _ => ranges.push((number, number)),
        }
    }
    Ok(Untagged::Search(Found {
        uids: UidSet::from_ranges(ranges),
        count: None,
    }))
}

fn esearch(mut cursor: Cursor<'_>) -> Result<Untagged, Malformed> {
    let mut found = Found::default();
    if cursor.peek() == Some(b'(') {
        // `(TAG "A1")`: only one command runs at a time.
        cursor.skip_value()?;
    }
    loop {
        cursor.spaces();
        if cursor.is_at_end() {
            return Ok(Untagged::Search(found));
        }
        let item = cursor.atom()?.to_ascii_uppercase();
        cursor.spaces();
        match item.as_slice() {
            b"UID" => {}
            b"ALL" => {
                let uids = UidList::parse(cursor.atom()?)?.to_set();
                found.uids = found.uids.union(&uids);
            }
            b"PARTIAL" => {
                // `(-1:-100 5,7:9)`, or `NIL` for nothing in that portion.
                cursor.expect(b'(', "a portion of results is missing")?;
                cursor.atom()?;
                cursor.spaces();
                let results = cursor.atom()?;
                if !results.eq_ignore_ascii_case(b"NIL") {
                    found.uids = found.uids.union(&UidList::parse(results)?.to_set());
                }
                cursor.expect(b')', "a portion of results does not end")?;
            }
            b"COUNT" => found.count = Some(cursor.number()?),
            _ => cursor.skip_value()?,
        }
    }
}

type Prefixes = Vec<(Vec<u8>, Option<char>)>;

fn namespaces(mut cursor: Cursor<'_>) -> Result<Namespaces, Malformed> {
    let mut one = || -> Result<Prefixes, Malformed> {
        cursor.spaces();
        if !cursor.eat(b'(') {
            cursor.nstring()?;
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        loop {
            cursor.spaces();
            if cursor.eat(b')') {
                return Ok(found);
            }
            cursor.expect(b'(', "a prefix is missing")?;
            let prefix = cursor.astring()?.into_owned();
            cursor.spaces();
            let delimiter = delimiter(&mut cursor)?;
            if found.len() < MAX_ATTRIBUTES {
                found.push((prefix, delimiter));
            }
            loop {
                cursor.spaces();
                if cursor.eat(b')') {
                    break;
                }
                cursor.skip_value()?;
            }
        }
    };
    Ok(Namespaces {
        personal: one()?,
        others: one()?,
        shared: one()?,
    })
}

fn fetch(mut cursor: Cursor<'_>, sequence: u32) -> Result<FetchedMessage, Malformed> {
    cursor.expect(b'(', "a message without content")?;
    let mut message = FetchedMessage {
        sequence,
        ..FetchedMessage::default()
    };
    loop {
        cursor.spaces();
        if cursor.eat(b')') {
            return Ok(message);
        }
        let (name, section) = cursor.item_name()?;
        let name = name.to_ascii_uppercase();
        if let Some(section) = section {
            // `BODY[2]<0> …`; `BINARY` and `RFC822` are never asked for.
            let origin = if cursor.peek() == Some(b'<') {
                let atom = cursor.atom()?;
                let inner = atom.strip_prefix(b"<").and_then(|a| a.strip_suffix(b">"));
                Some(
                    inner
                        .and_then(crate::lexer::number)
                        .ok_or(Malformed("a portion without a beginning"))?,
                )
            } else {
                None
            };
            cursor.spaces();
            let bytes = cursor.nstring()?.map(std::borrow::Cow::into_owned);
            message.contents.push(Fetched {
                section: String::from_utf8_lossy(&section).to_ascii_uppercase(),
                origin,
                bytes,
            });
            continue;
        }
        cursor.spaces();
        match name.as_slice() {
            b"UID" => {
                message.uid = Some(
                    Uid::new(cursor.number32()?)
                        .ok_or(Malformed("a message number is out of range"))?,
                );
            }
            b"FLAGS" => message.flags = Some(flags(&mut cursor)?.0),
            b"MODSEQ" => {
                cursor.expect(b'(', "a number of changes is missing")?;
                message.modseq = ModSeq::new(cursor.number()?);
                cursor.expect(b')', "a number of changes does not end")?;
            }
            b"INTERNALDATE" => {
                message.received = cursor.nstring()?.as_deref().and_then(read_date);
            }
            b"RFC822.SIZE" => message.size = crate::lexer::number(cursor.atom()?),
            b"BODYSTRUCTURE" => {
                let before = cursor;
                message.structure = Some(if let Ok(structure) = structure::parse(&mut cursor) {
                    Ok(structure)
                } else {
                    cursor = before;
                    cursor.skip_value()?;
                    Err(UnreadableStructure)
                });
            }
            b"PREVIEW" => {
                message.preview = cursor
                    .nstring()?
                    .map(|text| String::from_utf8_lossy(&text).chars().take(256).collect());
            }
            b"EMAILID" => message.email_id = object_id(&mut cursor)?,
            b"THREADID" => message.thread_id = object_id(&mut cursor)?,
            b"X-GM-MSGID" => {
                let id = cursor.number()?;
                message.gmail.get_or_insert_default().message_id = Some(id);
            }
            b"X-GM-THRID" => {
                let id = cursor.number()?;
                message.gmail.get_or_insert_default().thread_id = Some(id);
            }
            b"X-GM-LABELS" => {
                cursor.expect(b'(', "a list of labels is missing")?;
                let mut labels = Vec::new();
                loop {
                    cursor.spaces();
                    if cursor.eat(b')') {
                        break;
                    }
                    labels.push(cursor.astring()?.into_owned());
                }
                message.gmail.get_or_insert_default().labels = Some(labels);
            }
            _ => cursor.skip_value()?,
        }
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `"17-Jul-1996 02:44:25 -0700"`, with a space or a zero before a single digit.
fn read_date(text: &[u8]) -> Option<Timestamp> {
    let text = std::str::from_utf8(text).ok()?;
    let mut words = text.split_ascii_whitespace();
    let mut date = words.next()?.splitn(3, '-');
    let day: u8 = date.next()?.parse().ok()?;
    let name = date.next()?;
    let month = MONTHS
        .iter()
        .position(|month| month.eq_ignore_ascii_case(name))?;
    let year: u16 = date.next()?.parse().ok()?;
    let mut time = words.next()?.splitn(3, ':').map(str::parse::<u8>);
    let mut next = |limit: u8| time.next()?.ok().filter(|value| *value <= limit);
    let (hour, minute, second) = (next(23)?, next(59)?, next(60)?);
    let zone = words.next().unwrap_or("+0000");
    let sign = match zone.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let zone = crate::lexer::number(zone.as_bytes().get(1..5)?)?;
    let zone = sign * i64::try_from(zone / 100 * 60 + zone % 100).ok()?;
    let day = Day::new(year, u8::try_from(month + 1).ok()?, day)?;
    let minutes =
        i64::from(day.epoch_days()) * 24 * 60 + i64::from(hour) * 60 + i64::from(minute) - zone;
    Some(Timestamp::from_unix_millis(
        (minutes * 60 + i64::from(second)) * 1000,
    ))
}

/// The same written, in UTC.
pub(crate) fn write_date(time: Timestamp) -> Option<String> {
    let seconds = time.unix_millis().div_euclid(1000);
    let (day, second) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = Day::from_epoch_days(day)?.date();
    let month = MONTHS.get(usize::from(month).checked_sub(1)?)?;
    Some(format!(
        "{day:02}-{month}-{year:04} {:02}:{:02}:{:02} +0000",
        second / 3600,
        second / 60 % 60,
        second % 60
    ))
}

/// A day as `SEARCH` writes it: `1-Feb-1994`.
pub(crate) fn write_day(day: Day) -> Option<String> {
    let (year, month, day) = day.date();
    let month = MONTHS.get(usize::from(month).checked_sub(1)?)?;
    Some(format!("{day}-{month}-{year:04}"))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::lexer::pieces;

    fn read(text: &str) -> Response {
        parse(&pieces(format!("{text}\r\n").as_bytes()), false).unwrap()
    }

    fn data(text: &str) -> Untagged {
        match read(text) {
            Response::Untagged(data) => data,
            other => panic!("{other:?}"),
        }
    }

    fn fails(text: &str) {
        let read = parse(&pieces(format!("{text}\r\n").as_bytes()), false);
        assert!(read.is_err(), "{text}: {read:?}");
    }

    fn message(text: &str) -> FetchedMessage {
        match data(text) {
            Untagged::Fetch(message) => *message,
            other => panic!("{other:?}"),
        }
    }

    fn the_code(text: &str) -> Option<Code> {
        match data(&format!("* OK [{text}] words")) {
            Untagged::Status(line) => {
                assert_eq!(line.text.for_user(), "words");
                line.code
            }
            other => panic!("{other:?}"),
        }
    }

    fn uids(text: &str) -> UidSet {
        UidList::parse(text.as_bytes()).unwrap().to_set()
    }

    #[test]
    fn results_of_commands() {
        let Response::Tagged(tag, line) = read("A7 NO [ALREADYEXISTS] Mailbox exists") else {
            panic!();
        };
        assert_eq!((tag.as_str(), line.status), ("A7", Status::No));
        assert_eq!(line.code, Some(Code::Word("ALREADYEXISTS".to_owned())));
        assert_eq!(read("+ "), Response::GoOn(Vec::new()));
        assert_eq!(read("+"), Response::GoOn(Vec::new()));
        assert_eq!(read("+ dXNlcg=="), Response::GoOn(b"dXNlcg==".to_vec()));
        // Without any words, which Exchange and others do.
        assert!(matches!(read("A7 OK"), Response::Tagged(_, line) if line.text.is_empty()));
        assert!(matches!(data("* OK"), Untagged::Status(_)));
        fails("A7 BYE x");
        fails("A7 MAYBE");
        fails("A7");
        fails("");
    }

    #[test]
    fn codes() {
        assert_eq!(
            the_code("UIDVALIDITY 3857529045"),
            Some(Code::UidValidity(UidValidity::new(3_857_529_045)))
        );
        assert_eq!(the_code("UIDVALIDITY 0"), Some(Code::UidValidity(None)));
        assert_eq!(
            the_code("UIDNEXT 4392"),
            Some(Code::UidNext(Uid::new(4392)))
        );
        assert_eq!(
            the_code("HIGHESTMODSEQ 715194045007"),
            Some(Code::HighestModSeq(ModSeq::new(715_194_045_007)))
        );
        assert_eq!(the_code("NOMODSEQ"), Some(Code::NoModSeq));
        assert_eq!(the_code("MODIFIED 7,9"), Some(Code::Modified(uids("7,9"))));
        assert_eq!(
            the_code("MESSAGELIMIT 1000 23221"),
            Some(Code::MessageLimit {
                limit: 1000,
                lowest: Uid::new(23_221),
            })
        );
        assert_eq!(
            the_code("MESSAGELIMIT 7"),
            Some(Code::MessageLimit {
                limit: 7,
                lowest: None,
            })
        );
        assert_eq!(
            the_code("MAILBOXID (F2212ea87-6097)"),
            Some(Code::MailboxId(ObjectId("F2212ea87-6097".to_owned())))
        );
        let Some(Code::CopyUid { validity, from, to }) =
            the_code("COPYUID 38505 304,319:320 3956:3958")
        else {
            panic!();
        };
        assert_eq!(validity.get(), 38505);
        assert_eq!((from.len(), to.len()), (3, 3));
        let Some(Code::PermanentFlags(flags)) =
            the_code(r"PERMANENTFLAGS (\Deleted \Seen Work \*)")
        else {
            panic!();
        };
        assert!(flags.any_keyword && flags.flags.seen && !flags.flags.draft);
        assert_eq!(flags.flags.keywords.len(), 1);
        // A code that cannot be read is no code, and the words stay.
        for wrong in [
            "COPYUID x",
            "COPYUID 1 2",
            "COPYUID 0 1 1",
            "APPENDUID 1 0",
            "MAILBOXID (a b)",
            "()",
            "",
        ] {
            assert_eq!(the_code(wrong), None, "{wrong}");
        }
        // A bracket in quotation marks does not end it.
        assert_eq!(
            the_code(r#"BADCHARSET ("a]\"]")"#),
            Some(Code::Word("BADCHARSET".to_owned()))
        );
        assert!(matches!(data("* OK [UNFINISHED"), Untagged::Status(line) if line.code.is_none()));
    }

    #[test]
    fn folders() {
        let Untagged::List(folder) = data(
            r#"* LIST (\HasNoChildren \Sent) "/" "Gesendete &- Objekte" ("CHILDINFO" ("SUBSCRIBED"))"#,
        ) else {
            panic!();
        };
        assert_eq!(folder.name.to_text(), "Gesendete & Objekte");
        assert_eq!(folder.delimiter, Some('/'));
        assert_eq!(folder.attributes, ["\\hasnochildren", "\\sent"]);
        assert!(
            matches!(data("* LIST () NIL INBOX"), Untagged::List(folder) if folder.delimiter.is_none() && folder.name.is_inbox())
        );
        assert!(
            matches!(data("* LIST () \".\" {3}\r\na\"b"), Untagged::List(folder) if folder.name.to_text() == "a\"b")
        );
        // A name that could not be sent back.
        assert_eq!(data("* LIST () \".\" {3}\r\na\r\n"), Untagged::Unknown);
        fails("* LIST");
        fails("* LIST ()");
        fails(r#"* LIST (\a "/" x"#);
    }

    #[test]
    fn counts_of_folders() {
        let Untagged::FolderStatus(name, status) = data(
            "* STATUS blurdybloop (MESSAGES 231 UIDNEXT 44292 UIDVALIDITY 7 UNSEEN 3 HIGHESTMODSEQ 9 SIZE 8589934592 MAILBOXID (Fa-1) X-NEW (a (b)) RECENT 0)",
        ) else {
            panic!();
        };
        assert_eq!(name.to_text(), "blurdybloop");
        assert_eq!(status.messages, Some(231));
        assert_eq!(status.unseen, Some(3));
        assert_eq!(status.size, Some(8_589_934_592));
        assert_eq!(status.mailbox_id.unwrap().as_str(), "Fa-1");
        fails("* STATUS a (MESSAGES)");
        fails("* STATUS a (MESSAGES 4294967296)");
        fails("* STATUS a (MESSAGES 1");
    }

    #[test]
    fn search_results() {
        let found = |text: &str| match data(text) {
            Untagged::Search(found) => found,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            found("* SEARCH 5 2 3 4 (MODSEQ 917162500)").uids,
            uids("2:5")
        );
        assert_eq!(found("* SEARCH").uids, UidSet::new());
        let extended = found(r#"* ESEARCH (TAG "A282") UID COUNT 5 ALL 4:19,21,28 MODSEQ 12"#);
        assert_eq!(
            (extended.uids, extended.count),
            (uids("4:19,21,28"), Some(5))
        );
        assert_eq!(found("* ESEARCH").uids, UidSet::new());
        assert_eq!(
            found("* ESEARCH (TAG \"a\") UID PARTIAL (-1:-3 5,7:8)").uids,
            uids("5,7:8")
        );
        assert_eq!(
            found("* ESEARCH (TAG \"a\") UID PARTIAL (-1:-3 NIL)").uids,
            UidSet::new()
        );
        for wrong in [
            "* SEARCH 0",
            "* SEARCH a",
            "* SEARCH 4294967296",
            "* ESEARCH UID ALL *",
            "* ESEARCH UID ALL",
        ] {
            fails(wrong);
        }
    }

    #[test]
    fn changes_in_the_open_folder() {
        assert_eq!(data("* 23 EXISTS"), Untagged::Exists(23));
        assert_eq!(data("* 3 expunge"), Untagged::Expunge(3));
        assert_eq!(data("* 3 RECENT"), Untagged::Unknown);
        assert_eq!(
            data("* VANISHED (EARLIER) 1:5,9"),
            Untagged::Vanished {
                earlier: true,
                uids: uids("1:5,9")
            }
        );
        assert_eq!(
            data("* VANISHED 7"),
            Untagged::Vanished {
                earlier: false,
                uids: uids("7")
            }
        );
        assert_eq!(data(r#"* ID ("name" "x")"#), Untagged::Unknown);
        assert_eq!(data("* X-NEW"), Untagged::Unknown);
        for wrong in [
            "* 0 EXPUNGE",
            "* 0 FETCH ()",
            "* 5000000000 EXISTS",
            "* VANISHED",
            "* VANISHED (LATER) 1",
            "* VANISHED 0",
            "* 1",
        ] {
            fails(wrong);
        }
    }

    #[test]
    fn a_message_with_everything() {
        let message = message(concat!(
            r#"* 12 FETCH (UID 99 FLAGS (\Seen $Forwarded work WORK \Recent) MODSEQ (624140003) "#,
            r#"INTERNALDATE "17-Jul-1996 02:44:25 -0700" RFC822.SIZE 4286 EMAILID (M6d99ac3275bb4e) THREADID NIL "#,
            r#"X-GM-MSGID 1278455344230334865 X-GM-THRID 1266894439832287888 X-GM-LABELS (\Inbox "a b") "#,
            r#"PREVIEW "Hello" X-FUTURE (1 (2 "3")) BODYSTRUCTURE ("TEXT" "PLAIN" NIL NIL NIL "7BIT" 5 1) "#,
            "BODY[HEADER.FIELDS (date \"FROM\")] {4}\r\na: b BODY[2]<100> \"x\" BODY[3] NIL)",
        ));
        assert_eq!(message.uid, Uid::new(99));
        let flags = message.flags.unwrap();
        assert!(flags.seen && flags.has(&Keyword::forwarded()));
        assert_eq!(flags.keywords.len(), 2);
        assert_eq!(message.modseq, ModSeq::new(624_140_003));
        assert_eq!(message.received.unwrap().unix_millis(), 837_596_665_000);
        assert_eq!(message.size, Some(4286));
        assert_eq!(message.email_id.unwrap().as_str(), "M6d99ac3275bb4e");
        assert_eq!(message.thread_id, None);
        let gmail = message.gmail.unwrap();
        assert_eq!(gmail.message_id, Some(1_278_455_344_230_334_865));
        assert_eq!(
            gmail.labels.unwrap(),
            [b"\\Inbox".to_vec(), b"a b".to_vec()]
        );
        assert_eq!(message.preview, Some("Hello".to_owned()));
        assert_eq!(message.structure.unwrap().unwrap().parts().len(), 1);
        assert_eq!(message.contents[0].section, "HEADER.FIELDS (DATE FROM)");
        assert_eq!(message.contents[0].bytes.as_deref(), Some(&b"a: b"[..]));
        assert_eq!(message.contents[1].origin, Some(100));
        assert_eq!(message.contents[2].bytes, None);
    }

    #[test]
    fn a_strangers_mail_cannot_end_the_connection() {
        let deep = format!(
            "* 1 FETCH (UID 5 BODYSTRUCTURE {}{} FLAGS ())",
            "(".repeat(9000),
            ")".repeat(9000)
        );
        let message = message(&deep);
        assert_eq!(message.structure, Some(Err(UnreadableStructure)));
        assert_eq!(
            (message.uid, message.flags),
            (Uid::new(5), Some(Flags::default()))
        );
        let odd = self::message(
            "* 1 FETCH (INTERNALDATE \"31-Feb-2020 99:00:00 +0000\" RFC822.SIZE -1 FLAGS (a\u{fc} \"b c\" ok))",
        );
        assert_eq!((odd.received, odd.size), (None, None));
        assert_eq!(odd.flags.unwrap().keywords, [Keyword::new("ok").unwrap()]);
        for wrong in [
            "* 1 FETCH",
            "* 1 FETCH (UID 0)",
            "* 1 FETCH (UID",
            "* 1 FETCH (FLAGS x)",
            "* 1 FETCH (BODY[1)",
            "* 1 FETCH (BODY[1]<a> \"\")",
            "* 1 FETCH (BODYSTRUCTURE ((()))",
        ] {
            fails(wrong);
        }
    }

    #[test]
    fn a_flood_of_keywords_is_bounded() {
        let many: Vec<String> = (0..5_000).map(|n| format!("k{n}")).collect();
        let message = message(&format!("* 1 FETCH (FLAGS ({}))", many.join(" ")));
        let flags = message.flags.unwrap();
        assert_eq!(flags.keywords.len(), MAX_KEYWORDS);
        assert!(flags.weight() > MAX_KEYWORDS * 26);
    }

    #[test]
    fn where_folders_lie() {
        let Untagged::Namespace(found) = data(
            r##"* NAMESPACE (("INBOX." "." "X-PARAM" ("a" "b"))) NIL (("#shared/" "/")("#news." NIL))"##,
        ) else {
            panic!();
        };
        assert_eq!(found.personal, [(b"INBOX.".to_vec(), Some('.'))]);
        assert_eq!(found.others, []);
        assert_eq!(found.shared[1], (b"#news.".to_vec(), None));
        fails("* NAMESPACE NIL NIL");
        fails("* NAMESPACE ((");
    }

    #[test]
    fn dates() {
        let read = |text: &str| read_date(text.as_bytes()).map(Timestamp::unix_millis);
        assert_eq!(read(" 1-Jan-1970 00:00:00 +0000"), Some(0));
        assert_eq!(read("01-jan-1970 01:30:00 +0130"), Some(0));
        assert_eq!(read("1-Jan-1970 00:00:01"), Some(1000));
        for wrong in [
            "",
            "x",
            "1-Foo-1970 00:00:00 +0000",
            "1-Jan-1970 24:00:00 +0000",
            "1-Jan-1970 00:00:00 UTC",
            "0-Jan-1970 00:00:00 +0000",
            "1-Jan-1970 00:00 +0000",
            "1-Jan-1970 00:00:00 +1é00",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
        assert_eq!(
            write_day(Day::new(2026, 2, 3).unwrap()).unwrap(),
            "3-Feb-2026"
        );
    }

    #[test]
    fn keywords_are_checked() {
        assert!(Keyword::new("$Label1").is_some());
        for wrong in [
            "",
            "a b",
            "a(",
            "\\Seen",
            "a]",
            "ä",
            "a*",
            "a\r\n",
            &"a".repeat(256),
        ] {
            assert!(Keyword::new(wrong).is_none(), "{wrong:?}");
        }
        assert_eq!(format!("{:?}", Keyword::junk()), "[keyword]");
        assert!(Keyword::not_junk().is(&Keyword::new("$NOTJUNK").unwrap()));
        assert_eq!(ModSeq::new(0), None);
        assert_eq!(ModSeq::new(u64::MAX), None);
    }

    proptest! {
        #[test]
        fn dates_written_then_read_are_the_same(seconds in 0_i64..4_102_444_800) {
            let time = Timestamp::from_unix_millis(seconds * 1000);
            prop_assert_eq!(read_date(write_date(time).unwrap().as_bytes()), Some(time));
        }

        #[test]
        fn nothing_makes_it_panic(text in "(\\* (OK|LIST|SEARCH|ESEARCH|STATUS|1 FETCH|NAMESPACE|VANISHED|FLAGS) )?[ -~]{0,60}") {
            let _ = parse(&[Piece::Line(text.into_bytes())], false);
        }
    }
}
