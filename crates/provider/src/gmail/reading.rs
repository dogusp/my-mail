//! Opening messages: the text, what goes with it, and the files.
//!
//! - **The text comes with the message**; a very long one, and files, Gmail gives only when they are asked for.
//! - **Files are written as they arrive**, so no size of theirs is ever held in memory.
//! - **The id of a file is the number of its part** (`skeleton`). Gmail's own id of a file is another one with every answer, so the
//!   message is asked for first.
//! - A message of too many parts, or none that Gmail knows, is fetched whole and read here.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use my_mail_gmail::{AttachmentId, FullMessage, GmailError, MessageId, PartBody};
use my_mail_mime::{FileRole, Mime};
use my_mail_model::ServerId;
use my_mail_store::AttachmentRecord;
use tokio::io::{AsyncWrite, AsyncWriteExt as _};

use super::skeleton::{self, Contents, Leaf};
use super::{GmailMailbox, NAME, message_id};
use crate::error::ProviderError;
use crate::imap::reading::{File, Shown, body_of, is_for_the_user};
use crate::reading::{
    Body, DownloadError, DownloadProgress, MAX_CALENDARS, MOST_CALENDARS, meeting_of,
};

/// The most that is fetched of all texts of a message: what the reader shows, in the longest way to write it.
const MAX_TEXT: u64 = 4 * my_mail_mime::MAX_BODY_BYTES as u64;
/// How many texts are fetched each on its own, and how many pictures between them. With more texts the whole message is.
const MOST_ASKED: usize = 20;
/// The server mail to Gmail comes in at, by the name [`crate::sender_check`] has for it.
const INCOMING: &str = "imap.gmail.com";
/// The start of a picture by which the reader knows it.
const PICTURE_START: u64 = 512;

/// The part before what is encrypted with `OpenPGP`: `Version: 1`. By it the reader knows that the message is encrypted.
const VERSION: &str = "application/pgp-encrypted";
/// More than such a part ever has.
const VERSION_START: u64 = 4096;

/// The most header of an attached mail, of which only the subject is wanted.
const MAIL_HEADER: u64 = 64 * 1024;

/// Reading a message takes time in proportion to its size.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ProviderError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ProviderError::Interrupted)
}

fn read(bytes: Vec<u8>) -> Result<Mime, ProviderError> {
    Mime::read(bytes).map_err(|_| ProviderError::Unreadable(NAME))
}

/// The text, and what the message has to do with a meeting: Gmail's list names no parts, so it is known only now.
pub(super) fn body_and_meeting(mime: &Mime) -> Body {
    let content = mime.message().content();
    let calendar = content.calendar();
    let calendar = calendar.filter(|file| file.media_type.as_str() == "text/calendar");
    let method = calendar.and_then(|calendar| calendar.part.parameter("method"));
    Body {
        meeting: method.and_then(|method| meeting_of(method.as_bytes())),
        ..body_of(mime, INCOMING)
    }
}

impl GmailMailbox {
    /// The text of a message; `None` when it is gone.
    pub(crate) async fn body(&self, message: &ServerId) -> Result<Option<Body>, ProviderError> {
        let Some(id) = message_id(message) else {
            return Ok(None);
        };
        let Some(full) = self.client.full_message(&id).await? else {
            return Ok(None);
        };
        let Some(root) = full.content.as_ref().filter(|_| !full.is_cut) else {
            return self.body_of_whole(&id).await;
        };
        let leaves = skeleton::leaves(root);
        let bare = read(skeleton::write(root, &Contents::new()))?;
        let files = Shown::of(&bare).files;
        let is_file = |leaf: &Leaf<'_>| files.iter().any(|file| file.path == leaf.path);
        let texts: Vec<_> = leaves
            .iter()
            .filter_map(|leaf| {
                let is_shown = match leaf.part.media_type.as_str() {
                    "text/html" => true,
                    // Beside HTML that says the same it is not.
                    "text/plain" => !leaf.has_html_beside,
                    _ => false,
                };
                apart(leaf).filter(|_| is_shown && !is_file(leaf))
            })
            .collect();
        if texts.len() > MOST_ASKED {
            return self.body_of_whole(&id).await;
        }
        let mut contents = Contents::new();
        let mut left = MAX_TEXT;
        for (path, file) in texts {
            if left == 0 {
                break;
            }
            // What is longer than a text can be is shown up to there.
            let text = self.beginning(&id, file, left).await?;
            left = left.saturating_sub(text.len() as u64);
            contents.insert(path.to_owned(), text);
        }
        // Pictures between pieces of the text, as Apple Mail sends them: what they are is known by their beginning.
        let pictures = leaves.iter().filter(|leaf| {
            let part = leaf.part;
            let is_inline = part
                .headers
                .get("content-disposition")
                .is_some_and(|field| {
                    let word = field.split(';').next().unwrap_or_default();
                    word.trim().eq_ignore_ascii_case("inline")
                });
            part.media_type.starts_with("image/")
                && is_inline
                && leaf.stands_alone
                && part.headers.get("content-id").is_some()
        });
        for (path, file) in pictures.filter_map(apart).take(MOST_ASKED) {
            let start = self.beginning(&id, file, PICTURE_START).await?;
            contents.insert(path.to_owned(), start);
        }
        self.read_versions(&id, &leaves, &mut contents).await?;
        self.read_calendars(&id, &bare, &leaves, &mut contents)
            .await?;
        let bytes = skeleton::write(root, &contents);
        blocking(move || read(bytes).map(|mime| Some(body_and_meeting(&mime)))).await?
    }

    /// Fetches what says that a message is encrypted, where it did not come with the message.
    async fn read_versions(
        &self,
        id: &MessageId,
        leaves: &[Leaf<'_>],
        contents: &mut Contents,
    ) -> Result<(), ProviderError> {
        let versions = leaves.iter().filter(|leaf| leaf.part.media_type == VERSION);
        for (path, file) in versions.filter_map(apart).take(MOST_ASKED) {
            let start = self.beginning(id, file, VERSION_START).await?;
            contents.insert(path.to_owned(), start);
        }
        Ok(())
    }

    /// Fetches the calendar texts that say what they are for and did not come with the message.
    async fn read_calendars(
        &self,
        id: &MessageId,
        bare: &Mime,
        leaves: &[Leaf<'_>],
        contents: &mut Contents,
    ) -> Result<(), ProviderError> {
        let content = bare.message().content();
        let paths: Vec<String> = content
            .meetings()
            .filter_map(|calendar| calendar.path().map(ToString::to_string))
            .take(MOST_CALENDARS)
            .collect();
        let calendars = leaves.iter().filter(|leaf| paths.contains(&leaf.path));
        let mut room = MAX_CALENDARS;
        for leaf in calendars {
            let Some((path, file)) = apart(leaf).filter(|_| leaf.part.size <= room) else {
                continue;
            };
            let text = self.beginning(id, file, room + 1).await?;
            // Longer than Gmail said, so it is a file.
            let length = text.len() as u64;
            if length <= room {
                room -= length;
                contents.insert(path.to_owned(), text);
            }
        }
        Ok(())
    }

    async fn body_of_whole(&self, id: &MessageId) -> Result<Option<Body>, ProviderError> {
        match self.whole_message(id).await {
            Ok(mime) => Ok(Some(blocking(move || body_and_meeting(&mime)).await?)),
            Err(ProviderError::Gone(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// A content up to `limit` bytes.
    async fn beginning(
        &self,
        message: &MessageId,
        file: &AttachmentId,
        limit: u64,
    ) -> Result<Vec<u8>, ProviderError> {
        let mut bytes = Vec::new();
        let mut out = Metered::new(&mut bytes, limit, |_| {});
        let done = self
            .client
            .download_attachment(message, file, &mut out)
            .await;
        let is_full = out.is_full;
        match done {
            Err(_) if is_full => Ok(bytes),
            Ok(_) => Ok(bytes),
            Err(error) => Err(error.into()),
        }
    }

    /// The whole message.
    async fn whole_message(&self, id: &MessageId) -> Result<Mime, ProviderError> {
        let raw = self.client.raw_message(id).await?;
        let raw = raw.ok_or(ProviderError::Gone(NAME))?;
        blocking(move || read(raw.bytes)).await?
    }

    async fn full(&self, message: &ServerId) -> Result<(MessageId, FullMessage), ProviderError> {
        let gone = || ProviderError::Gone(NAME);
        let id = message_id(message).ok_or_else(gone)?;
        let full = self.client.full_message(&id).await?.ok_or_else(gone)?;
        Ok((id, full))
    }

    /// Everything that goes with a message, without the content.
    pub(crate) async fn attachments(
        &self,
        message: &ServerId,
    ) -> Result<Vec<AttachmentRecord>, ProviderError> {
        let (id, full) = self.full(message).await?;
        let root = full.content.as_ref().filter(|_| !full.is_cut);
        let (mut files, leaves) = if let Some(root) = root {
            let leaves = skeleton::leaves(root);
            let mut contents = Contents::new();
            let mails = leaves
                .iter()
                .filter(|leaf| skeleton::is_nameless_mail(leaf.part));
            for (path, mail) in mails.filter_map(apart).take(MOST_ASKED) {
                // Only its name depends on it.
                let start = self.beginning(&id, mail, MAIL_HEADER).await?;
                contents.insert(path.to_owned(), start);
            }
            self.read_versions(&id, &leaves, &mut contents).await?;
            let mime = read(skeleton::write(root, &contents))?;
            (Shown::of(&mime).files, leaves)
        } else {
            let mime = self.whole_message(&id).await?;
            (blocking(move || Shown::of(&mime).files).await?, Vec::new())
        };
        files.retain_mut(|file| {
            let Some(leaf) = leaves.iter().find(|leaf| leaf.path == file.path) else {
                return true;
            };
            file.size = leaf.part.size;
            // An invitation is shown as one; a file of it, which many send beside it, is a file.
            let is_only_a_version = leaf.is_a_version && leaf.part.file_name.is_none();
            file.role != FileRole::Calendar || !is_only_a_version
        });
        Ok(files
            .into_iter()
            .filter(|file| is_for_the_user(file, None))
            .filter_map(File::record)
            .collect())
    }

    /// Writes a file of a message, or the whole message as it came, to `to` as it arrives, and returns its length. More than
    /// `limit` bytes end it. Dropping the future stops it.
    pub(crate) async fn download<W: AsyncWrite + Unpin + Send>(
        &self,
        message: &ServerId,
        attachment: Option<&ServerId>,
        to: &mut W,
        limit: u64,
        mut progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError> {
        let gone = || DownloadError::Provider(ProviderError::Gone(NAME));
        let Some(attachment) = attachment else {
            let id = message_id(message).ok_or_else(gone)?;
            let mut out = Metered::new(to, limit, |received| {
                // Gmail says only about how long it is.
                progress(DownloadProgress {
                    received,
                    total: None,
                });
            });
            let done = self.client.download_message(&id, &mut out).await;
            return out.end(done.map(|_| ())).await;
        };
        let (id, full) = self.full(message).await?;
        let root = full.content.as_ref().filter(|_| !full.is_cut);
        let leaves = root.map(skeleton::leaves).unwrap_or_default();
        let leaf = leaves.iter().find(|leaf| leaf.path == attachment.as_str());
        let total = leaf.map(|leaf| leaf.part.size);
        let mut out = Metered::new(to, limit, |received| {
            progress(DownloadProgress {
                received,
                total: total.map(|total| total.max(received)),
            });
        });
        let content = match leaf.map(|leaf| &leaf.part.body) {
            Some(PartBody::Apart(file)) => {
                let done = self.client.download_attachment(&id, file, &mut out).await;
                return out.end(done.map(|_| ())).await;
            }
            Some(PartBody::Here(content)) => content.clone(),
            Some(PartBody::Empty) if total == Some(0) => Vec::new(),
            // Gmail took it apart, or does not know it: it is taken out of the whole message.
            _ => {
                let path = attachment.as_str().parse().map_err(|_| gone())?;
                let mime = self.whole_message(&id).await?;
                blocking(move || mime.part(&path).map(|part| part.decode()))
                    .await?
                    .ok_or_else(gone)?
            }
        };
        let done = out.write_all(&content).await;
        out.end(done.map_err(GmailError::Write)).await
    }
}

/// The number and the id of what has to be asked for.
fn apart<'a>(leaf: &'a Leaf<'_>) -> Option<(&'a str, &'a AttachmentId)> {
    match &leaf.part.body {
        PartBody::Apart(file) => Some((leaf.path.as_str(), file)),
        PartBody::Empty | PartBody::Here(_) => None,
    }
}

/// Passes on up to `limit` bytes, and says how many came.
struct Metered<'w, W, P> {
    to: &'w mut W,
    limit: u64,
    received: u64,
    /// More came than fits.
    is_full: bool,
    progress: P,
}

impl<'w, W: AsyncWrite + Unpin, P: FnMut(u64) + Unpin> Metered<'w, W, P> {
    const fn new(to: &'w mut W, limit: u64, progress: P) -> Self {
        Self {
            to,
            limit,
            received: 0,
            is_full: false,
            progress,
        }
    }

    /// What came of the download.
    async fn end(self, done: Result<(), GmailError>) -> Result<u64, DownloadError> {
        match done {
            _ if self.is_full => Err(DownloadError::TooLarge { limit: self.limit }),
            Ok(()) => {
                self.to.flush().await.map_err(DownloadError::Write)?;
                Ok(self.received)
            }
            Err(GmailError::Write(error)) => Err(DownloadError::Write(error)),
            Err(GmailError::NotFound(_)) => Err(DownloadError::Provider(ProviderError::Gone(NAME))),
            Err(error) => Err(DownloadError::Provider(error.into())),
        }
    }
}

impl<W: AsyncWrite + Unpin, P: FnMut(u64) + Unpin> AsyncWrite for Metered<'_, W, P> {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let room = usize::try_from(this.limit - this.received).unwrap_or(usize::MAX);
        if room == 0 && !bytes.is_empty() {
            this.is_full = true;
            return Poll::Ready(Err(io::ErrorKind::FileTooLarge.into()));
        }
        let now = &bytes[..bytes.len().min(room)];
        let written = std::task::ready!(Pin::new(&mut *this.to).poll_write(context, now))?;
        this.received += written as u64;
        (this.progress)(this.received);
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.get_mut().to).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.get_mut().to).poll_shutdown(context)
    }
}
