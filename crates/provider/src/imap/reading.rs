//! Opening messages: the text, what goes with it, and the files.
//!
//! - **Only what is shown is fetched.** The server's description of a message says which parts are its text; the rest waits until
//!   somebody wants it. A message whose description makes no sense is fetched whole.
//! - **What a server will not give of a message is looked for in all of it.** Some fail at a part whose charset or encoding they
//!   do not know, and send the message without a word.
//! - **Nothing is called whole that is not** (`Length`): a file that ends too early is an error, and a text says it.
//! - **Files are written as they arrive**, decoded, so no size of theirs is ever held in memory.
//! - **The id of a file is the number of its part**, which never changes.
//! - **A signed text is shown like any other**, and nothing here says that it was signed: who checks signatures and opens what is
//!   encrypted reads the whole message. Until then an encrypted part is a file.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use my_mail_imap::{
    Content, FolderRef, ImapError, MessageRecord, Part, PartKind, PartPath, Structure, UidSet,
};
use my_mail_mime::{
    Block, FileRole, MessageView, Mime, Protection, TransferDecoder, TransferEncoding,
};
use my_mail_model::{InternetId, SafeFileName, ServerId};
use my_mail_store::{AttachmentKind, AttachmentRecord, BodyKind};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::ids::MessageAt;
use super::skeleton::{self, Contents};
use super::{AnyCredentials, ImapMailbox, Lease, Place, map};
use crate::error::ProviderError;
use crate::reading::{
    Body, CalendarText, DownloadError, DownloadProgress, MAX_CALENDARS, MOST_CALENDARS,
    MailInvitation, Names,
};
use crate::sender_check::{SenderCheck, SenderSignature, sender_check};

/// The largest message that is taken whole into memory, when its server cannot describe it.
const MAX_WHOLE: u64 = 64 * 1024 * 1024;
/// The most that is fetched of all texts of a message: what the reader shows, in the longest way to write it.
const MAX_TEXT: u64 = 4 * my_mail_mime::MAX_BODY_BYTES as u64;
/// The most header of a message.
const MAX_HEADER: u64 = my_mail_mime::MAX_HEADER_BYTES as u64;
/// The most header of an attached mail, of which only the subject is wanted.
const MAIL_HEADER: u64 = 64 * 1024;
/// How many attached mails are asked for their subject, and how many pictures for what they are, a request each.
const MOST_ASKED: usize = 20;
/// How many texts of one message are fetched each on its own; with more the whole message is, if it is not too large.
const MOST_TEXTS: usize = 30;
/// The start of a picture by which the reader knows it.
const PICTURE_START: u64 = 512;

/// The part before what is encrypted with `OpenPGP`: `Version: 1`. By it the reader knows that the message is encrypted.
const VERSION: (&str, &str) = ("application", "pgp-encrypted");
/// More than such a part ever has.
const VERSION_START: u64 = 4096;
/// How much of a file is on its way at once.
const ON_THE_WAY: usize = 256 * 1024;

/// How much of a message's end is looked at for the line that closes it.
const MOST_TAIL: u64 = 4 * 1024;

/// How long a content is, as the server says, and so what counts as its end.
///
/// A short answer proves nothing: some servers send less at once than they were asked for, and one that is failing sends less
/// than there is. So the next bytes are always asked for, unless what came is exactly as long as was said, and then:
///
/// - **a part is whole when it is at least as long as the server said.** One that is shorter is compared with the whole message
///   (`rest_from_whole`), since a server may describe it wrongly;
/// - **a message is whole when it is at least as long as was said**, or when nothing comes after it and it can be
///   seen to be all (`Opened::ends`). Its size alone counts for little: servers are known
///   that only guess it.
#[derive(Debug, Clone, Copy)]
enum Length {
    /// Nobody said. Only for headers, which no file is made of.
    Unknown,
    Part(u64),
    /// `None` when the server does not say.
    Message(Option<u64>),
}

/// How much of a content was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Extent {
    All,
    /// There is more than was wanted.
    OverLimit,
    /// There is more, and the server does not give it.
    EndsEarly,
}

/// A message that was found, on a connection that has its folder open.
struct Opened {
    connection: Lease<AnyCredentials>,
    at: MessageAt,
    place: Place,
    record: MessageRecord,
    /// The server the mail came in at.
    incoming: String,
}

impl Opened {
    /// Copies a content up to `limit` bytes into `to`, and returns its size. What counts as its end is in [`Length`].
    ///
    /// # Errors
    ///
    /// [`ImapError::NoContent`] when the message is gone, [`ImapError::Incomplete`] when it is there and the server does not
    /// give all of this content (what it gave is written), and as
    /// [`Connection::download`](my_mail_imap::Connection::download).
    async fn fetch(
        &mut self,
        content: Content<'_>,
        limit: u64,
        length: Length,
        to: &mut (dyn AsyncWrite + Send + Unpin),
    ) -> Result<u64, ImapError> {
        let folder = FolderRef {
            name: &self.place.name,
            validity: self.at.validity,
        };
        let uid = self.at.uid;
        let mut at = 0;
        loop {
            let done = self
                .connection
                .download(folder, uid, content, at, limit, to)
                .await;
            let now = match done {
                Err(ImapError::NoContent) => {
                    let one = UidSet::from(uid);
                    let is_there = self.connection.messages(folder, &one).await?;
                    if is_there.gone.contains(uid) {
                        return Err(ImapError::NoContent);
                    }
                    if at == 0 {
                        return Err(ImapError::Incomplete);
                    }
                    // "Nothing" where an empty text is meant, or where the server gave up: the length tells.
                    at
                }
                done => done?,
            };
            let said = match length {
                Length::Unknown => return Ok(now),
                Length::Part(size) => Some(size),
                Length::Message(size) => size,
            };
            // The words of the server and what came agree.
            if said == Some(now) {
                return Ok(now);
            }
            if now > at {
                at = now;
                continue;
            }
            let is_all = said.is_some_and(|said| now > said)
                || matches!(length, Length::Message(_)) && self.ends(now).await?;
            return if is_all {
                Ok(now)
            } else {
                Err(ImapError::Incomplete)
            };
        }
    }

    /// Whether a message of `length` bytes has everything, though the server says that it is longer: one with parts ends with
    /// the line that closes them, and any other is its header and its one text.
    async fn ends(&mut self, length: u64) -> Result<bool, ImapError> {
        let Ok(structure) = &self.record.structure else {
            return Ok(false);
        };
        let Some(root) = structure.parts().first() else {
            return Ok(false);
        };
        if root.kind != PartKind::Multipart {
            let size = root.size;
            let mut header = Vec::new();
            let fetched =
                Box::pin(self.fetch(Content::Headers, MAX_HEADER, Length::Unknown, &mut header))
                    .await?;
            return Ok(fetched.saturating_add(size) <= length);
        }
        let Some(boundary) = map::parameter(&root.parameters, "boundary") else {
            return Ok(false);
        };
        let end = [b"\n--", boundary, b"--"].concat();
        let folder = FolderRef {
            name: &self.place.name,
            validity: self.at.validity,
        };
        let mut tail = Vec::new();
        let from = length.saturating_sub(MOST_TAIL);
        self.connection
            .download(folder, self.at.uid, Content::Whole, from, length, &mut tail)
            .await?;
        Ok(tail.windows(end.len()).any(|bytes| bytes == end))
    }

    /// A content up to `limit` bytes, and whether there is more of it.
    async fn start_of(
        &mut self,
        content: Content<'_>,
        limit: u64,
        length: Length,
    ) -> Result<(Vec<u8>, Extent), ImapError> {
        let mut bytes = Vec::new();
        match self.fetch(content, limit, length, &mut bytes).await {
            Ok(_) => Ok((bytes, Extent::All)),
            Err(ImapError::ContentTooLarge { .. }) => Ok((bytes, Extent::OverLimit)),
            Err(ImapError::Incomplete) if !bytes.is_empty() => Ok((bytes, Extent::EndsEarly)),
            Err(error) => Err(error),
        }
    }

    async fn all(
        &mut self,
        content: Content<'_>,
        limit: u64,
        length: Length,
    ) -> Result<Vec<u8>, ImapError> {
        match self.start_of(content, limit, length).await? {
            (bytes, Extent::All) => Ok(bytes),
            (_, Extent::OverLimit) => Err(ImapError::ContentTooLarge { limit }),
            (_, Extent::EndsEarly) => Err(ImapError::Incomplete),
        }
    }

    async fn beginning(&mut self, path: &PartPath, count: u64) -> Result<Vec<u8>, ImapError> {
        let folder = FolderRef {
            name: &self.place.name,
            validity: self.at.validity,
        };
        let content = Content::Part(path);
        self.connection
            .beginning(folder, self.at.uid, content, count)
            .await
    }

    /// Whether a part that was not given can be looked for in the whole message.
    fn may_have_it_whole(&self, error: &ImapError) -> bool {
        matches!(error, ImapError::Refused(_) | ImapError::Incomplete)
            && self.record.size.is_none_or(|size| size <= MAX_WHOLE)
    }

    async fn whole(&mut self) -> Result<Mime, ImapError> {
        let bytes = self
            .all(Content::Whole, MAX_WHOLE, Length::Message(self.record.size))
            .await?;
        blocking(move || Mime::read(bytes))
            .await?
            .map_err(|_| ImapError::Incomplete)
    }
}

/// Reading a message takes time in proportion to its size.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ImapError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ImapError::Interrupted)
}

/// A file of a message, under its number in all of it.
#[derive(Debug, Clone)]
pub(crate) struct File {
    pub(crate) path: String,
    pub(crate) name: SafeFileName,
    pub(crate) media_type: String,
    pub(crate) size: u64,
    pub(crate) content_id: Option<String>,
    pub(crate) role: FileRole,
    pub(crate) is_inline: bool,
}

impl File {
    /// As the store has it.
    pub(crate) fn record(self) -> Option<AttachmentRecord> {
        Some(AttachmentRecord {
            server_id: self.path.parse().ok()?,
            kind: match self.role {
                FileRole::Message => AttachmentKind::Item,
                _ => AttachmentKind::File,
            },
            name: self.name.as_str().to_owned(),
            file_name: self.name,
            media_type: self.media_type,
            size: self.size,
            is_inline: self.is_inline,
            content_id: self.content_id,
        })
    }
}

/// What a reader is shown of a message.
#[derive(Default)]
pub(crate) struct Shown {
    /// The pieces of the text, each as HTML and as plain text.
    texts: Vec<(Option<String>, Option<String>)>,
    pub(crate) files: Vec<File>,
    /// Whether something in it is signed or encrypted.
    pub(crate) is_protected: bool,
    /// The numbers of what is encrypted.
    pub(crate) encrypted: Vec<String>,
}

impl Shown {
    pub(crate) fn of(mime: &Mime) -> Self {
        let mut shown = Self::default();
        shown.add(mime.message(), None);
        shown
    }

    /// Adds a message, or what was signed in one as part `inside`.
    pub(crate) fn add(&mut self, message: MessageView<'_>, inside: Option<&str>) {
        let root = message.root();
        let number = |path: &my_mail_mime::PartPath| match inside {
            None => path.to_string(),
            // A part that is one leaf has the number it has outside.
            Some(outer) if !root.is_multipart() => outer.to_owned(),
            Some(outer) => format!("{outer}.{path}"),
        };
        let content = message.content();
        for block in &content.blocks {
            let protected = match block {
                Block::Text(text) => {
                    self.texts.push((text.html.clone(), text.text.clone()));
                    continue;
                }
                Block::Protected(protected) => protected,
                _ => continue,
            };
            self.is_protected = true;
            let part = match protected.protection() {
                Protection::Signed { signed, .. } => {
                    // Too much in each other to be read: nothing of it is shown, and it can be saved as a message.
                    if let (Ok(own), Some(path)) = (signed.read(), signed.path()) {
                        self.add(own.message(), Some(&number(path)));
                    }
                    continue;
                }
                Protection::PgpEncrypted { data } | Protection::Smime { data, .. } => data,
            };
            if let Some(text) = part.text() {
                // Written into the text itself: it stands there as it came.
                self.texts.push((None, Some(text.text)));
            } else if let Some(path) = part.path() {
                self.encrypted.push(number(path));
                self.files.push(File {
                    path: number(path),
                    name: part.file_name(),
                    media_type: part.media_type().as_str().to_owned(),
                    size: part.decoded_len(),
                    content_id: part.content_id(),
                    role: FileRole::Attachment,
                    is_inline: false,
                });
            }
        }
        for file in &content.files {
            let content_id = file.content_id.clone();
            let is_inline = file.role == FileRole::Inline
                || content_id.is_some()
                    && file.part.disposition() == Some(my_mail_mime::Disposition::Inline);
            self.files.push(File {
                path: number(&file.path),
                name: file.name.clone(),
                media_type: file.media_type.as_str().to_owned(),
                size: file.size,
                content_id,
                role: file.role,
                is_inline,
            });
        }
    }

    /// The whole text, as HTML when any of it is.
    pub(crate) fn body(self) -> (BodyKind, String) {
        if self.texts.iter().any(|(html, _)| html.is_some()) {
            let pieces = self.texts.into_iter().map(|(html, text)| {
                html.unwrap_or_else(|| as_html(text.as_deref().unwrap_or_default()))
            });
            return (BodyKind::Html, pieces.collect());
        }
        let mut all = String::new();
        for text in self.texts.into_iter().filter_map(|(_, text)| text) {
            if !all.is_empty() && !all.ends_with('\n') {
                all.push_str("\r\n");
            }
            all.push_str(&text);
        }
        (BodyKind::Text, all)
    }
}

/// Plain text that stands beside HTML.
fn as_html(text: &str) -> String {
    let safe = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let lines: Vec<&str> = safe.lines().collect();
    format!("<div>{}</div>", lines.join("<br>"))
}

/// The parts of a message with what each is in.
pub(crate) struct Tree<'a> {
    parts: &'a [Part],
    /// By the place of a part, that of the part it is in.
    around: Vec<Option<usize>>,
    by_number: HashMap<&'a str, usize>,
}

impl<'a> Tree<'a> {
    fn of(structure: &'a Structure) -> Self {
        let parts = structure.parts();
        let mut open: Vec<usize> = Vec::new();
        let mut around = Vec::with_capacity(parts.len());
        let mut by_number = HashMap::with_capacity(parts.len());
        for (index, part) in parts.iter().enumerate() {
            while open
                .pop_if(|outer| parts[*outer].depth >= part.depth)
                .is_some()
            {}
            around.push(open.last().copied());
            open.push(index);
            if let Some(path) = &part.path {
                by_number.entry(path.as_str()).or_insert(index);
            }
        }
        Self {
            parts,
            around,
            by_number,
        }
    }

    fn part(&self, number: &str) -> Option<&'a Part> {
        self.by_number.get(number).map(|index| &self.parts[*index])
    }

    /// Whether the part lies directly in a multipart of this kind.
    fn is_in(&self, index: usize, subtype: &str) -> bool {
        self.around[index].is_some_and(|outer| {
            let outer = &self.parts[outer];
            outer.kind == PartKind::Multipart && outer.subtype == subtype
        })
    }

    /// The parts with text that has to be fetched. `shown` was read without any content, so what is in it as a file is no text.
    fn texts(&self, structure: &'a Structure, shown: &Shown) -> Vec<&'a PartPath> {
        let files: HashSet<&str> = shown.files.iter().map(|file| file.path.as_str()).collect();
        let texts: Vec<(usize, &PartPath, bool)> = map::own_parts(structure)
            .filter(|part| part.kind == PartKind::Leaf && part.media == "text")
            .filter_map(|part| Some((part, part.path.as_ref()?)))
            .filter(|(_, path)| !files.contains(path.as_str()))
            .filter_map(|(part, path)| {
                let index = *self.by_number.get(path.as_str())?;
                match part.subtype.as_str() {
                    "html" => Some((index, path, true)),
                    "plain" => Some((index, path, false)),
                    _ => None,
                }
            })
            .collect();
        let mut with_html = HashSet::new();
        for (index, ..) in texts.iter().filter(|(.., is_html)| *is_html) {
            let mut at = self.around[*index];
            while let Some(outer) = at.filter(|outer| with_html.insert(*outer)) {
                at = self.around[outer];
            }
        }
        texts
            .into_iter()
            .filter(|(index, _, is_html)| {
                // Plain text beside HTML that says the same is not shown.
                let has_twin = self.is_in(*index, "alternative")
                    && self.around[*index].is_some_and(|outer| with_html.contains(&outer));
                self.parts[*index].size > 0 && (*is_html || !has_twin)
            })
            .map(|(_, path, _)| path)
            .collect()
    }

    /// The pictures that stand between pieces of the text and not in its HTML, as Apple Mail sends them: what they are is known
    /// by their beginning.
    fn pictures(&self, structure: &'a Structure) -> Vec<&'a PartPath> {
        map::own_parts(structure)
            .filter(|part| {
                part.media == "image"
                    && part.size > 0
                    && part.id.is_some()
                    && part.disposition.as_deref() == Some("inline")
            })
            .filter_map(|part| part.path.as_ref())
            .filter(|path| {
                let index = self.by_number.get(path.as_str());
                index.is_some_and(|index| {
                    // In a letter with its pictures only the first part is the letter.
                    let is_first = self.around[*index].is_some_and(|outer| outer + 1 == *index);
                    is_first || !self.is_in(*index, "related")
                })
            })
            .take(MOST_ASKED)
            .collect()
    }

    /// Whether a file is no more than another form of the text.
    fn is_only_a_version(&self, number: &str) -> bool {
        self.by_number.get(number).is_some_and(|index| {
            !map::has_name(&self.parts[*index]) && self.is_in(*index, "alternative")
        })
    }
}

/// Whether what the reader has not taken for text is a file for the user, and not a part for programs.
pub(crate) fn is_for_the_user(file: &File, tree: Option<&Tree<'_>>) -> bool {
    match file.role {
        FileRole::Alternative => false,
        // The invitation is shown as one; a file of it, which many send beside it, is a file.
        FileRole::Calendar => !tree.is_some_and(|tree| tree.is_only_a_version(&file.path)),
        _ => !matches!(
            file.media_type.as_str(),
            "application/pgp-encrypted"
                | "application/pgp-signature"
                | "application/pkcs7-signature"
                | "application/x-pkcs7-signature"
        ),
    }
}

/// About how long a part is without its encoding. In base64, 57 bytes become a line of 76 letters and its end.
const fn decoded_size(part: &Part, encoding: TransferEncoding) -> u64 {
    match encoding {
        TransferEncoding::Base64 => part.size / 78 * 57 + part.size % 78 * 3 / 4,
        _ => part.size,
    }
}

fn encoding_of(part: &Part) -> TransferEncoding {
    match part.kind {
        PartKind::Leaf => TransferEncoding::of_label(&part.encoding),
        // A message and a multipart cannot be encoded (RFC 2045, 6.4).
        PartKind::Multipart | PartKind::Message => TransferEncoding::Identity,
    }
}

impl ImapMailbox {
    /// Opens a message; `None` when it is gone.
    async fn opened(&self, message: &ServerId) -> Result<Option<Opened>, ProviderError> {
        let Some(at) = MessageAt::read(message) else {
            return Ok(None);
        };
        let place = self.place(&at.folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let mut batch = connection.messages(folder, &UidSet::from(at.uid)).await?;
        if batch.gone.contains(at.uid) {
            return Ok(None);
        }
        let Some(record) = batch.found.pop() else {
            return Err(ImapError::Incomplete.into());
        };
        Ok((!record.flags.deleted).then_some(Opened {
            connection,
            at,
            place,
            record,
            incoming: self.client.host().as_str().to_owned(),
        }))
    }

    /// The text of a message; `None` when it is gone.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::CursorExpired`](crate::ErrorKind::CursorExpired) when the folder was numbered
    /// anew, and the id says nothing any more.
    pub async fn body(&self, message: &ServerId) -> Result<Option<Body>, ProviderError> {
        let Some(mut opened) = self.opened(message).await? else {
            return Ok(None);
        };
        let mut read = read_body(&mut opened).await;
        let asks_whole = match &read {
            Ok(body) => {
                let has_calendars = body.invitation.as_ref().is_none_or(|found| found.is_whole);
                !(body.is_whole && has_calendars)
                    && opened.may_have_it_whole(&ImapError::Incomplete)
            }
            Err(error) => opened.may_have_it_whole(error),
        };
        if asks_whole {
            tracing::debug!("a part was not given, so the whole message is read");
            let whole = whole_body(&mut opened).await;
            // What came of the text is better than nothing.
            if whole.is_ok() || read.is_err() || matches!(whole, Err(ImapError::NoContent)) {
                read = whole;
            }
        }
        match read {
            Ok(body) => Ok(Some(body)),
            // It went meanwhile.
            Err(ImapError::NoContent) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Everything that goes with a message, without the content.
    ///
    /// # Errors
    ///
    /// As [`ImapMailbox::body`]; "not found" when the message is gone.
    pub async fn attachments(
        &self,
        message: &ServerId,
    ) -> Result<Vec<AttachmentRecord>, ProviderError> {
        let Some(mut opened) = self.opened(message).await? else {
            return Err(ImapError::NoContent.into());
        };
        let structure = opened.record.structure.clone();
        let shown = if let Ok(structure) = &structure {
            let mut contents = Contents::new();
            let mails = map::own_parts(structure)
                .filter(|part| part.kind == PartKind::Message && !map::has_name(part))
                .filter_map(|part| part.path.as_ref());
            for path in mails.take(MOST_ASKED) {
                // Only its name depends on it.
                match opened
                    .all(Content::MailHeaders(path), MAIL_HEADER, Length::Unknown)
                    .await
                {
                    Ok(header) => {
                        contents.insert(path.as_str().to_owned(), header);
                    }
                    Err(
                        error @ (ImapError::Incomplete
                        | ImapError::ContentTooLarge { .. }
                        | ImapError::Refused(_)),
                    ) => tracing::debug!(%error, "the subject of an attached mail is unknown"),
                    Err(error) => return Err(error.into()),
                }
            }
            read_versions(&mut opened, structure, &mut contents).await?;
            let header = opened.record.header.0.clone();
            let mime = Mime::read(skeleton::write(&header, structure, &contents));
            let mut shown = Shown::of(&mime.map_err(|_| ImapError::Incomplete)?);
            let tree = Tree::of(structure);
            for file in &mut shown.files {
                if let Some(part) = tree.part(&file.path) {
                    file.size = decoded_size(part, encoding_of(part));
                }
            }
            shown
        } else {
            let mime = opened.whole().await?;
            blocking(move || Shown::of(&mime)).await?
        };
        let tree = structure.as_ref().ok().map(Tree::of);
        let files = shown
            .files
            .into_iter()
            .filter(|file| is_for_the_user(file, tree.as_ref()));
        Ok(files.filter_map(File::record).collect())
    }

    /// Writes a file of a message, or the whole message as it came, to `to` as it arrives, and returns its length. More than
    /// `limit` bytes end it. Dropping the future stops it.
    ///
    /// # Errors
    ///
    /// [`DownloadError`]; "not found" when the message or the file is gone.
    pub async fn download<W: AsyncWrite + Unpin + Send>(
        &self,
        message: &ServerId,
        attachment: Option<&ServerId>,
        to: &mut W,
        limit: u64,
        mut progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError> {
        let gone = || DownloadError::Provider(ImapError::NoContent.into());
        let mut opened = self.opened(message).await?.ok_or_else(gone)?;
        let Some(attachment) = attachment else {
            let size = opened.record.size;
            let file = Wanted {
                content: Content::Whole,
                encoding: TransferEncoding::Identity,
                length: Length::Message(size),
                size,
                limit,
            };
            return copy(&mut opened, file, to, &mut progress).await.end();
        };
        let path = PartPath::new(attachment.as_str()).ok_or_else(gone)?;
        let Ok(structure) = opened.record.structure.clone() else {
            return from_whole(&mut opened, path, to, limit, &mut progress).await;
        };
        let tree = Tree::of(&structure);
        let part = tree.part(path.as_str()).ok_or_else(gone)?;
        let encoding = encoding_of(part);
        if part.size == 0 {
            to.flush().await.map_err(DownloadError::Write)?;
            return Ok(0);
        }
        let file = Wanted {
            content: Content::Part(&path),
            encoding,
            length: Length::Part(part.size),
            size: Some(decoded_size(part, encoding)),
            limit,
        };
        match copy(&mut opened, file, to, &mut progress).await {
            Copied {
                done: Err(DownloadError::Provider(ProviderError::Imap(error))),
                written,
            } if opened.may_have_it_whole(&error) => {
                tracing::debug!(%error, "a file was not given, so the whole message is read");
                rest_from_whole(&mut opened, path, to, written, limit, &mut progress).await
            }
            copied => copied.end(),
        }
    }
}

/// What was written of a file by now.
#[derive(Clone, Default)]
struct Written {
    length: u64,
    /// To know later whether something else begins with the same bytes.
    digest: Sha256,
}

impl Written {
    fn add(&mut self, bytes: &[u8]) {
        self.length += bytes.len() as u64;
        self.digest.update(bytes);
    }

    /// What follows, if `all` begins with it.
    fn rest_in(self, all: &[u8]) -> Option<&[u8]> {
        let (start, rest) = all.split_at_checked(usize::try_from(self.length).ok()?)?;
        (Sha256::digest(start) == self.digest.finalize()).then_some(rest)
    }
}

/// How writing a file went.
struct Copied {
    done: Result<(), DownloadError>,
    /// What was written, also after an error.
    written: Written,
}

impl Copied {
    fn end(self) -> Result<u64, DownloadError> {
        self.done.map(|()| self.written.length)
    }
}

/// Writes a file out of the whole message, which is read into memory.
async fn from_whole<W: AsyncWrite + Unpin + Send>(
    opened: &mut Opened,
    path: PartPath,
    to: &mut W,
    limit: u64,
    progress: &mut (impl FnMut(DownloadProgress) + Send),
) -> Result<u64, DownloadError> {
    rest_from_whole(opened, path, to, Written::default(), limit, progress).await
}

/// Writes what is missing of a file out of the whole message, if it begins there as it was `written`.
async fn rest_from_whole<W: AsyncWrite + Unpin + Send>(
    opened: &mut Opened,
    path: PartPath,
    to: &mut W,
    written: Written,
    limit: u64,
    progress: &mut (impl FnMut(DownloadProgress) + Send),
) -> Result<u64, DownloadError> {
    let mime = opened.whole().await.map_err(from_imap)?;
    let bytes = blocking(move || {
        let path = path.as_str().parse().ok()?;
        mime.part(&path).map(|part| part.decode())
    })
    .await
    .map_err(from_imap)?
    .ok_or_else(|| from_imap(ImapError::NoContent))?;
    let size = bytes.len() as u64;
    if size > limit {
        return Err(DownloadError::TooLarge { limit });
    }
    let rest = written
        .rest_in(&bytes)
        .ok_or_else(|| from_imap(ImapError::Incomplete))?;
    to.write_all(rest).await.map_err(DownloadError::Write)?;
    to.flush().await.map_err(DownloadError::Write)?;
    progress(DownloadProgress {
        received: size,
        total: Some(size),
    });
    Ok(size)
}

async fn whole_body(opened: &mut Opened) -> Result<Body, ImapError> {
    let mime = opened.whole().await?;
    let incoming = opened.incoming.clone();
    let mut body = blocking(move || body_of(&mime, &incoming)).await?;
    if let Some(names) = &mut body.names {
        names.size = opened.record.size;
    }
    Ok(body)
}

/// The text by its parts. Of one that ends too early what came is taken, and the answer says that it is not all.
async fn read_body(opened: &mut Opened) -> Result<Body, ImapError> {
    let Ok(structure) = opened.record.structure.clone() else {
        return whole_body(opened).await;
    };
    // The list has only a few fields of it; who gets a blind copy is not among them.
    let header = match opened
        .all(Content::Headers, MAX_HEADER, Length::Unknown)
        .await
    {
        Ok(header) => Some(header),
        Err(ImapError::ContentTooLarge { .. }) => None,
        Err(error) => return Err(error),
    };
    let is_header_whole = header.is_some();
    let header = header.unwrap_or_else(|| opened.record.header.0.clone());
    let bare = skeleton::write(&header, &structure, &Contents::new());
    let bare = Mime::read(bare).map_err(|_| ImapError::Incomplete)?;
    let shown = Shown::of(&bare);
    let tree = Tree::of(&structure);
    let mut texts = tree.texts(&structure, &shown);
    if texts.len() > MOST_TEXTS {
        if opened.record.size.is_none_or(|size| size <= MAX_WHOLE) {
            return whole_body(opened).await;
        }
        texts.truncate(MOST_TEXTS);
    }
    let mut contents = Contents::new();
    let mut is_whole = true;
    let mut has_text = false;
    let mut room = MAX_TEXT;
    for path in texts {
        if room == 0 {
            break;
        }
        // What is longer than a text can be is shown up to there.
        let size = tree.part(path.as_str()).map_or(0, |part| part.size);
        let bytes = match opened
            .start_of(Content::Part(path), room, Length::Part(size))
            .await
        {
            Ok((bytes, extent)) => {
                is_whole &= extent != Extent::EndsEarly;
                bytes
            }
            Err(ImapError::Incomplete) => {
                is_whole = false;
                continue;
            }
            Err(error) => return Err(error),
        };
        has_text = true;
        room = room.saturating_sub(bytes.len() as u64);
        contents.insert(path.as_str().to_owned(), bytes);
    }
    if !is_whole && !has_text {
        return Err(ImapError::Incomplete);
    }
    for path in tree.pictures(&structure) {
        match opened.beginning(path, PICTURE_START).await {
            Ok(start) => {
                contents.insert(path.as_str().to_owned(), start);
            }
            // It is a file then, as whatever nobody knows.
            Err(error @ (ImapError::NoContent | ImapError::Refused(_))) => {
                tracing::debug!(%error, "a picture in a text could not be looked at");
            }
            Err(error) => return Err(error),
        }
    }
    read_versions(opened, &structure, &mut contents).await?;
    let has_calendars = read_calendars(opened, &bare, &tree, &mut contents).await?;
    let size = opened.record.size;
    let incoming = opened.incoming.clone();
    blocking(move || {
        let mime = Mime::read(skeleton::write(&header, &structure, &contents));
        mime.map(|mime| {
            let body = body_of(&mime, &incoming);
            let names = body.names.filter(|_| is_header_whole);
            Body {
                invitation: known_of(body.invitation, has_calendars, is_header_whole),
                is_whole,
                names: names.map(|names| Names { size, ..names }),
                ..body
            }
        })
    })
    .await?
    .map_err(|_| ImapError::Incomplete)
}

/// The invitation as far as it is known, when a calendar text or the end of the header is missing.
pub(crate) fn known_of(
    found: Option<MailInvitation>,
    has_calendars: bool,
    is_header_whole: bool,
) -> Option<MailInvitation> {
    let nothing = || MailInvitation {
        parts: Vec::new(),
        sender: SenderCheck::Unknown,
        is_whole: false,
    };
    let mut found = found.or_else(|| (!has_calendars).then(nothing))?;
    found.is_whole = has_calendars;
    if found.sender == SenderCheck::Checked && !is_header_whole {
        // What speaks against it can be in the rest.
        found.sender = SenderCheck::Unknown;
    }
    Some(found)
}

/// Fetches what says that a message is encrypted. Without it the message would be shown as an empty one with a file.
async fn read_versions(
    opened: &mut Opened,
    structure: &Structure,
    contents: &mut Contents,
) -> Result<(), ImapError> {
    let versions = map::own_parts(structure)
        .filter(|part| (part.media.as_str(), part.subtype.as_str()) == VERSION && part.size > 0)
        .filter_map(|part| part.path.as_ref());
    for path in versions.take(MOST_ASKED) {
        match opened.beginning(path, VERSION_START).await {
            Ok(start) => {
                contents.insert(path.as_str().to_owned(), start);
            }
            Err(error @ (ImapError::NoContent | ImapError::Refused(_))) => {
                tracing::debug!(%error, "whether a message is encrypted could not be looked at");
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Fetches the calendar texts that say what they are for. `false` when one could not be had: the text is shown all the same.
async fn read_calendars(
    opened: &mut Opened,
    bare: &Mime,
    tree: &Tree<'_>,
    contents: &mut Contents,
) -> Result<bool, ImapError> {
    let content = bare.message().content();
    let calendars: Vec<&Part> = content
        .meetings()
        .filter_map(|calendar| tree.part(&calendar.path()?.to_string()))
        .collect();
    let mut room = MAX_CALENDARS;
    let mut is_whole = true;
    for part in calendars.into_iter().take(MOST_CALENDARS) {
        let Some(path) = part.path.as_ref().filter(|_| part.size > 0) else {
            continue;
        };
        if part.size > room {
            continue;
        }
        let length = Length::Part(part.size);
        match opened.all(Content::Part(path), room, length).await {
            Ok(bytes) => {
                room = room.saturating_sub(bytes.len() as u64);
                contents.insert(path.as_str().to_owned(), bytes);
            }
            // Longer than the server said, so it is a file.
            Err(ImapError::ContentTooLarge { .. }) => {}
            Err(error @ (ImapError::Incomplete | ImapError::Refused(_))) => {
                tracing::debug!(%error, "an invitation was not given");
                is_whole = false;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(is_whole)
}

/// The names of a message's files; `None` when the server cannot describe it.
pub(super) fn file_names(record: &MessageRecord) -> Option<Vec<String>> {
    let structure = record.structure.as_ref().ok()?;
    let bytes = skeleton::write(&record.header.0, structure, &Contents::new());
    let shown = Shown::of(&Mime::read(bytes).ok()?);
    let tree = Tree::of(structure);
    let files = shown.files.into_iter();
    Some(
        files
            .filter(|file| is_for_the_user(file, Some(&tree)))
            .map(|file| file.name.as_str().to_owned())
            .collect(),
    )
}

/// The invitation, or the answer to one, in a message that came in at `incoming`.
fn invitation_of(mime: &Mime, files: &[File], incoming: &str) -> Option<MailInvitation> {
    let message = mime.message();
    let mut room = MAX_CALENDARS;
    let mut parts = Vec::new();
    for calendar in message.content().meetings().take(MOST_CALENDARS) {
        let path = calendar.path()?.to_string();
        let Some(file) = files.iter().find(|file| file.path == path) else {
            continue;
        };
        // One that is empty was not fetched, or says nothing.
        if file.size == 0 || file.size > room {
            continue;
        }
        room -= file.size;
        parts.push(CalendarText {
            method: calendar.method().to_owned(),
            text: calendar.text(),
            file: file.clone().record()?,
        });
    }
    // Who signed it is not known here yet, so nothing is proven by it.
    let sender = || sender_check(&message, incoming, SenderSignature::None, false);
    (!parts.is_empty()).then(|| MailInvitation {
        parts,
        sender: sender(),
        is_whole: true,
    })
}

/// The text of a message that came in at the server `incoming`.
pub(crate) fn body_of(mime: &Mime, incoming: &str) -> Body {
    let message = mime.message();
    let shown = Shown::of(mime);
    let invitation = invitation_of(mime, &shown.files, incoming);
    let is_protected = shown.is_protected;
    let (kind, content) = shown.body();
    Body {
        kind,
        content,
        reply_to: message.reply_to().mailboxes,
        bcc: message.bcc().mailboxes,
        names: Some(Names {
            internet_id: message
                .message_id()
                .and_then(|id| InternetId::new(id.as_str())),
            in_reply_to: message
                .in_reply_to()
                .iter()
                .filter_map(|id| InternetId::new(id.as_str()))
                .collect(),
            references: message
                .references()
                .iter()
                .filter_map(|id| InternetId::new(id.as_str()))
                .collect(),
            size: None,
        }),
        web_link: None,
        // The list said it, from the parts.
        meeting: None,
        invitation,
        is_whole: true,
        is_protected,
    }
}

/// Something to write into a file.
struct Wanted<'a> {
    content: Content<'a>,
    encoding: TransferEncoding,
    /// How long it is on its way, as the server says.
    length: Length,
    /// About how long it is.
    size: Option<u64>,
    limit: u64,
}

/// Where a decoder writes, and where what it wrote is taken from.
#[derive(Clone, Default)]
struct Decoded(Arc<Mutex<Vec<u8>>>);

impl Decoded {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl io::Write for Decoded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

async fn copy<W: AsyncWrite + Unpin + Send>(
    opened: &mut Opened,
    file: Wanted<'_>,
    to: &mut W,
    progress: &mut (impl FnMut(DownloadProgress) + Send),
) -> Copied {
    let (mut near, mut far) = tokio::io::duplex(ON_THE_WAY);
    let limit = file.limit;
    // Whether what came was all, for whoever writes it: only then the decoder's last bytes are its end.
    let is_all = AtomicBool::new(false);
    let is_all = &is_all;
    // Each end goes with its future: when one side stops, the other one does.
    let fetching = async move {
        // The limit is on what is written, and what comes is encoded.
        let fetched = opened
            .fetch(file.content, u64::MAX, file.length, &mut near)
            .await;
        is_all.store(fetched.is_ok(), Ordering::Relaxed);
        fetched
    };
    let mut written = Written::default();
    let own = &mut written;
    let writing = async move {
        let decoded = Decoded::default();
        let mut open = Some(TransferDecoder::new(file.encoding, decoded.clone()));
        let mut buffer = vec![0; ON_THE_WAY];
        while let Some(mut now) = open.take() {
            let count = far.read(&mut buffer).await.map_err(DownloadError::Write)?;
            if count > 0 {
                io::Write::write_all(&mut now, &buffer[..count]).map_err(DownloadError::Write)?;
                open = Some(now);
            } else if is_all.load(Ordering::Relaxed) {
                now.finish().map_err(DownloadError::Write)?;
            } else {
                io::Write::flush(&mut now).map_err(DownloadError::Write)?;
            }
            let bytes = decoded.take();
            if own.length + bytes.len() as u64 > limit {
                return Err(DownloadError::TooLarge { limit });
            }
            to.write_all(&bytes).await.map_err(DownloadError::Write)?;
            own.add(&bytes);
            progress(DownloadProgress {
                received: own.length,
                total: file.size.map(|size| size.max(own.length)),
            });
        }
        to.flush().await.map_err(DownloadError::Write)
    };
    let (fetched, done) = tokio::join!(fetching, writing);
    let done = done.and_then(|()| {
        fetched.map(drop).map_err(|error| match error {
            ImapError::ContentTooLarge { .. } => DownloadError::TooLarge { limit },
            error => from_imap(error),
        })
    });
    Copied { done, written }
}

fn from_imap(error: ImapError) -> DownloadError {
    DownloadError::Provider(error.into())
}
