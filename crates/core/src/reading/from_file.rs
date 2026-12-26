//! A message that is a file (`offer.eml`) and in none of the accounts: read in a window like any other, answered and
//! forwarded, and never written to the store.
//!
//! - It has a number of its own, above every number the store gives, so whatever is shown or asked for by number finds it. Two
//!   runs never give the same: an answer that is kept may name the message it answers.
//! - It is untrusted as any mail, and more than one that a server took in, which checked its sender: its sender's pictures
//!   are never loaded by themselves ([`super::sender`]), and an invitation in it is a file.
//! - All of it is in memory while its window is open. What becomes of the file meanwhile changes nothing.
//! - Signed or encrypted, it is opened as any other (`crate::protection`). Which key opened it and what it is about inside are known only
//!   as long as it is open. The key of its signature is kept, as that of any mail: only a key that is here can be compared.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use my_mail_mime::{MAX_MESSAGE_BYTES, Mime};
use my_mail_model::{
    AccountId, Classification, FlagStatus, FolderId, FolderRole, MessageId, MessageProtection,
    MessageSummary, Preview, SUMMARY_RECIPIENTS, SafeFileName, ServerId, Timestamp,
};
use my_mail_pictures::{Picture, PictureRoom};
use my_mail_provider::{Names, Readable, loose_file, read_loose};
use my_mail_sanitize::{RemoteContent, Sanitized};
use my_mail_store::{BodyRevision, KeptBody, MessageToRead};

use super::load::{
    End, Job, Known, MAX_PARTS_BYTES, Told, files_of, fits, inside_file, page, parts_of, prepare,
    remote_of, tell_opened, to_show,
};
use super::view::Attachments;
use crate::protection::{self, Asked, Opened, Opens, SubjectInside};

/// The first number of a message that is a file. The store counts from 1.
const FIRST: i64 = 1 << 62;

/// Whether this is a message that is a file.
#[must_use]
pub fn is_from_file(message: MessageId) -> bool {
    // The highest number is that of a message only the server has.
    (FIRST..i64::MAX).contains(&message.raw())
}

/// A number no other file has, of this run or an earlier one.
pub(super) fn next_number() -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    // Room for a thousand in each millisecond.
    let now = Timestamp::now().unix_millis().clamp(0, (1 << 51) - 1) << 10;
    let after = |last: i64| now.max(last + 1);
    let last = LAST.try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
        Some(after(last))
    });
    FIRST + after(last.unwrap_or_else(|last| last))
}

/// A message that was read from a file.
pub(crate) struct FileMail {
    pub(super) path: PathBuf,
    /// The file's name.
    pub(super) name: SafeFileName,
    mime: Mime,
    pub(crate) read: MessageToRead,
    pub(crate) body: Arc<KeptBody>,
    /// What it says of its conversation.
    pub(crate) names: Names,
    /// What of it is signed or encrypted.
    protection: Option<MessageProtection>,
    /// What it is about, as it says inside: known once it was opened and that is the one that counts.
    subject: OnceLock<SubjectInside>,
}

impl FileMail {
    /// Reads the file. Blocks.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let found = std::fs::metadata(path)?;
        if !found.is_file() {
            // A pipe would be waited for without end.
            return Err(ErrorKind::InvalidInput.into());
        }
        let most = MAX_MESSAGE_BYTES as u64;
        if found.len() > most {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let mut bytes = Vec::new();
        File::open(path)?.take(most + 1).read_to_end(&mut bytes)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let written = found.modified().ok();
        let written = written.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
        let written = written.and_then(|since| i64::try_from(since.as_millis()).ok());
        Self::of(
            path.to_owned(),
            SafeFileName::new(&name),
            bytes,
            Timestamp::from_unix_millis(written.unwrap_or(0)),
        )
        .ok_or_else(|| ErrorKind::InvalidData.into())
    }

    /// `written` stands for the date of a message that has none. `None` when it is no message.
    fn of(path: PathBuf, name: SafeFileName, bytes: Vec<u8>, written: Timestamp) -> Option<Self> {
        let size = bytes.len() as u64;
        let mime = Mime::read(bytes).ok()?;
        let view = mime.message();
        let (mut answer, files) = read_loose(&mime);
        let names = answer.names.take().unwrap_or_default();
        let protection = answer.is_protected.then(|| {
            if Readable::of(view).encrypted.is_empty() {
                MessageProtection::Signed
            } else {
                MessageProtection::Encrypted
            }
        });
        let (to, sent_at) = (view.to().mailboxes, view.date());
        let read = MessageToRead {
            message: MessageSummary {
                id: MessageId::from_raw(next_number())?,
                // One that nobody has.
                account: AccountId::random(),
                folder: FolderId::from_raw(i64::MAX)?,
                server_id: "file".parse().ok()?,
                conversation: None,
                from: view.from(),
                sender: view.sender(),
                to: to.iter().take(SUMMARY_RECIPIENTS).cloned().collect(),
                to_count: u32::try_from(to.len()).unwrap_or(u32::MAX),
                subject: view.subject(),
                preview: Preview::new(""),
                received_at: sent_at.or_else(|| view.received_at()).unwrap_or(written),
                sent_at,
                // Nobody counts it.
                read: true,
                draft: false,
                flag: FlagStatus::NotFlagged,
                flag_dates: None,
                categories: Vec::new(),
                importance: view.importance(),
                has_attachments: !files.is_empty(),
                meeting: None,
                classification: Classification::Focused,
                size: Some(size),
                snoozed_until: None,
                woken_at: None,
                protection,
                hides_subject: false,
            },
            to,
            cc: view.cc().mailboxes,
            revision: BodyRevision::default(),
            role: FolderRole::Regular,
            own: Vec::new(),
            pictures_allowed: false,
        };
        Some(Self {
            path,
            name,
            read,
            body: Arc::new(to_show(answer, files)),
            names,
            mime,
            protection,
            subject: OnceLock::new(),
        })
    }

    /// As it is shown: about what it says inside, once that is known.
    pub(crate) fn to_read(&self) -> MessageToRead {
        let mut read = self.read.clone();
        if let Some(inside) = self.subject.get() {
            read.message.subject = inside.subject.clone();
            read.message.hides_subject = inside.is_hidden;
        }
        read
    }

    /// From now on it is about what it says inside. Opened again, it says the same.
    pub(super) fn is_about(&self, inside: SubjectInside) {
        let _ = self.subject.set(inside);
    }

    pub(crate) fn id(&self) -> MessageId {
        self.read.message.id
    }

    /// The message as it is in the file.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.mime.bytes()
    }

    /// The content of one of its files. Takes time in proportion to it.
    pub(crate) fn file(&self, file: &ServerId) -> Option<Vec<u8>> {
        loose_file(&self.mime, file)
    }
}

/// The messages from files that are open. The writing hub answers and forwards them.
#[derive(Clone, Default)]
pub(crate) struct FromFiles(Arc<Mutex<HashMap<MessageId, Arc<FileMail>>>>);

impl FromFiles {
    fn with<R>(&self, f: impl FnOnce(&mut HashMap<MessageId, Arc<FileMail>>) -> R) -> R {
        // Nothing panics while it is held.
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn get(&self, message: MessageId) -> Option<Arc<FileMail>> {
        self.with(|open| open.get(&message).cloned())
    }

    /// The one that was read from this file.
    pub(super) fn at(&self, path: &Path) -> Option<Arc<FileMail>> {
        self.with(|open| open.values().find(|mail| mail.path == path).cloned())
    }

    pub(crate) fn add(&self, mail: Arc<FileMail>) {
        self.with(|open| open.insert(mail.id(), mail));
    }

    pub(crate) fn remove(&self, message: MessageId) {
        self.with(|open| open.remove(&message));
    }
}

/// The pictures of its own that its text shows.
#[derive(Default)]
struct Shown {
    parts: HashMap<String, Picture>,
    inside: HashSet<ServerId>,
    /// There was no room for some.
    left_out: bool,
}

async fn pictures(
    mail: &Arc<FileMail>,
    (body, opened): (&KeptBody, Option<&Arc<Opened>>),
    message: &Sanitized,
) -> Shown {
    let mut shown = Shown::default();
    let mut room = MAX_PARTS_BYTES;
    let mut space = PictureRoom::beside(message.report().data_pixels);
    for (content_id, record) in parts_of(message, &body.attachments) {
        if usize::try_from(record.size).unwrap_or(usize::MAX) > room {
            shown.left_out = true;
            continue;
        }
        let bytes = match opened {
            Some(opened) if opened.has(&record.server_id) => {
                inside_file(opened, &record.server_id).await
            }
            _ => {
                let (from, part) = (Arc::clone(mail), record.server_id.clone());
                let read = tokio::task::spawn_blocking(move || from.file(&part)).await;
                read.ok().flatten()
            }
        };
        let Some(bytes) = bytes else { continue };
        let length = bytes.len();
        match super::load::read(bytes).await {
            Some(picture) if length <= room && fits(&picture, &mut space) => {
                room -= length;
                shown.parts.insert(content_id, picture);
                shown.inside.insert(record.server_id);
            }
            Some(_) => shown.left_out = true,
            None => {}
        }
    }
    shown
}

/// Its files that its text, `body`, shows as pictures: they are none for the user.
pub(super) async fn inside(
    mail: &Arc<FileMail>,
    body: Arc<KeptBody>,
    opened: Option<&Arc<Opened>>,
) -> HashSet<ServerId> {
    match prepare(Arc::clone(&body), RemoteContent::Block).await {
        Ok(message) => pictures(mail, (&body, opened), &message).await.inside,
        Err(_) => HashSet::new(),
    }
}

/// What of it is signed or encrypted, and what is in that. `None` when nothing is.
async fn look(
    mail: &Arc<FileMail>,
    job: &Job,
    opens: Option<Arc<dyn Opens>>,
    tell: &(impl Fn(Told) + Sync),
) -> Option<Arc<Opened>> {
    if let Some(known) = &job.known {
        return known.opened.clone();
    }
    let opens = opens?;
    let source = if mail.protection.is_none() {
        if !protection::has_written(&mail.body) {
            return None;
        }
        None
    } else if mail.bytes().len() > my_mail_seal::MESSAGE {
        return Some(Arc::new(protection::too_large(mail.protection)));
    } else {
        Some(Arc::new(mail.bytes().to_vec()))
    };
    let asked = Asked {
        message: mail.id(),
        source,
        outer: Arc::clone(&mail.body),
        // No server says when it arrived, and what it says itself may be made up.
        arrived: Timestamp::now(),
        account: String::new(),
        // It is read from the same bytes.
        shown_from: None,
        chosen: Vec::new(),
        trying: job.trying.clone(),
        wanted: job.wanted.clone(),
    };
    let (opened, found) = opens.open(asked).await?;
    if let Some(subject) = found.subject {
        mail.is_about(subject.clone());
        tell(Told::Subject(subject));
    }
    Some(Arc::new(opened))
}

/// Shows a message from a file: opened if it is encrypted, and made safe, with its own pictures.
pub(super) async fn show(
    mail: Arc<FileMail>,
    job: Job,
    opens: Option<Arc<dyn Opens>>,
    tell: impl Fn(Told) + Sync,
) {
    let opened = look(&mail, &job, opens, &tell).await;
    let known = Known {
        body: Arc::clone(&mail.body),
        problem: None,
        opened: opened.clone(),
    };
    let body = Arc::clone(known.shown());
    if tell_opened(known, job.known.is_none(), &tell) {
        tell(Told::End(End::Done));
        return;
    }
    let opened = opened.as_ref();
    let is_encrypted = opened.is_some_and(|opened| opened.is_encrypted());
    let remote = remote_of(opened, job.remote);
    let (shown, page): (Shown, Told) = match prepare(Arc::clone(&body), remote.0).await {
        Ok(message) => {
            let message = Arc::new(message);
            let shown = pictures(&mail, (&body, opened), &message).await;
            let page = page(&message, remote, &shown.parts, shown.left_out);
            (shown, page)
        }
        Err(ready) => (Shown::default(), Told::Body(ready)),
    };
    // What the text doesn't show as a picture is a file.
    tell(Told::Attachments(Attachments {
        files: files_of(mail.id(), &body, &shown.inside, is_encrypted),
        problem: None,
    }));
    tell(page);
    tell(Told::End(End::Done));
}
