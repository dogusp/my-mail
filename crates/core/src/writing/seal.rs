//! Sealing: a mail that goes through an outgoing server is made here, whole, before anything is said to that server, and
//! every attempt hands over the same bytes.
//!
//! - **What is sealed is what the user agreed to**: this version, from this account, with these files. The store compares
//!   once more when it writes the parcel down; here it is looked at first, so that no long work is done for nothing.
//! - **Nobody in Bcc is in the bytes that travel.** They are in the envelope, and in the copy for Sent, which is made only
//!   when there are any.
//! - **Every sealing has a `Message-ID` of its own**, which nobody can guess and which is on no server before the mail goes: that
//!   is what tells later whether it was sent.
//! - The bytes are on the disk, with their folder, and were read once more from there when [`seal`] is done. A file that nothing
//!   names in the end is removed.

use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_compose::{Draft, FailureReason, MessageIdHeader, Sender};
use my_mail_mime::{Attached, FileContent, Outgoing, Seed, SentTime, WriteError, WriteOptions};
use my_mail_model::{DraftId, EmailAddress, InternetId, Timestamp};
use my_mail_provider::post::{Envelope, EnvelopeError, MessageFacts};
use my_mail_store::{Agreed, Copied, DraftRow, NewBytes, NewParcel, Store, StoreError};
use sha2::{Digest as _, Sha256};

use super::copies::damaged;
use super::record::{Fields, revive};

/// A mail, sealed. Nothing names its files yet: dropped, they are gone.
#[derive(Debug)]
pub(super) struct Sealed {
    /// What it was made of. It goes only while the outbox agrees to the same.
    pub(super) agreed: Agreed,
    /// Its `Message-ID`.
    pub(super) internet_id: MessageIdHeader,
    /// The time in its header: when the user pressed Send, however long it waits.
    pub(super) written_at: Timestamp,
    /// The minutes the user's clock was ahead of UTC then.
    pub(super) offset_minutes: i32,
    pub(super) sender: EmailAddress,
    /// Everybody who gets it, once: To, Cc and Bcc.
    pub(super) recipients: Vec<EmailAddress>,
    /// The bytes that travel.
    pub(super) bytes: Bytes,
    /// The bytes for Sent, when they are others: they name those in Bcc.
    pub(super) for_sent: Option<Bytes>,
}

/// A message in a file of its own.
#[derive(Debug)]
pub(super) struct Bytes {
    pub(super) file: Copied,
    pub(super) look: Look,
}

/// What was found by reading a message from its beginning to its end.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Look {
    pub(super) facts: MessageFacts,
    pub(super) sha256: [u8; 32],
}

impl std::fmt::Debug for Look {
    /// Without the hash: it says whether two people have the same mail.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Look({:?})", self.facts)
    }
}

/// Why a mail was not sealed. Nothing of it is left on the disk, and nothing was said to a server.
#[derive(Debug, thiserror::Error)]
pub(super) enum NotSealed {
    /// The draft is gone, or not on its way any more, or not what the user agreed to: whoever asked looks again.
    #[error("the mail is not what was agreed to any more")]
    NotAgreed,
    /// The user agreed to these pictures, and the text shows them no more. They are taken out of the agreement first.
    #[error("{} pictures are not shown any more", .0.len())]
    Unused(Vec<i64>),
    /// A file of it is not on this computer.
    #[error("a file of the mail is not here")]
    File,
    /// The copies of these files are gone, or not as they were attached.
    #[error("the copies of {} files are damaged or gone", .0.len())]
    Damaged(Vec<i64>),
    /// What is typed as a recipient is no address, or nobody is, or the domain of one cannot exist.
    #[error("the mail cannot go to one of its recipients")]
    Recipient,
    /// The domain of the address it is from cannot exist.
    #[error("the mail cannot be from its sender")]
    Sender,
    /// The stored draft cannot be read whole.
    #[error("the draft cannot be read whole")]
    Unreadable,
    /// What was written is no message. The fault is ours.
    #[error("what was written is no message")]
    Fault(#[source] io::Error),
    /// The disk or the computer refused; it may work later.
    #[error("the disk refused")]
    Disk(#[source] io::Error),
    /// The same, from the store.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Nobody wants it any more.
    #[error("the sealing was stopped")]
    Stopped,
}

/// What is done about a mail that was not sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Then {
    /// It is sealed again after a while.
    Later,
    /// It is looked at anew: something else is agreed to by now.
    LookAgain,
    /// These files are taken out of the agreement, and it is sealed again.
    LeaveOut(Vec<i64>),
    /// It needs the user, who has to attach these files again.
    Damaged(Vec<i64>),
    /// It needs the user.
    Failed(FailureReason),
}

impl NotSealed {
    pub(super) fn then(&self) -> Then {
        match self {
            Self::NotAgreed => Then::LookAgain,
            Self::Unused(files) => Then::LeaveOut(files.clone()),
            Self::File => Then::Failed(FailureReason::AttachmentFailed),
            Self::Damaged(files) => Then::Damaged(files.clone()),
            Self::Recipient => Then::Failed(FailureReason::RecipientRefused),
            Self::Sender => Then::Failed(FailureReason::FromRefused),
            Self::Unreadable | Self::Fault(_) => Then::Failed(FailureReason::NotAsAgreed),
            Self::Disk(_) | Self::Store(_) | Self::Stopped => Then::Later,
        }
    }
}

/// Tells the work on another thread that nobody waits for it any more.
struct Wanted(Arc<AtomicBool>);

impl Drop for Wanted {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Seals the mail `draft`, which is in the outbox, as it is stored. `from` is its account as it is now. It may be dropped at any time,
/// and called again after whatever came of the last call.
pub(super) async fn seal(store: &Store, draft: DraftId, from: Sender) -> Result<Sealed, NotSealed> {
    let (row, body) = store
        .whole_draft(draft)
        .await?
        .ok_or(NotSealed::NotAgreed)?;
    let is_wanted = Arc::new(AtomicBool::new(true));
    let _wanted = Wanted(Arc::clone(&is_wanted));
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        let seed = Seed::random().map_err(refused)?;
        match make(&store, &row, &body, from, seed, &is_wanted) {
            // The writer does not say which file it was.
            Err(NotSealed::Damaged(_)) => Err(which(&store, &row)),
            made => made,
        }
    })
    .await
    .map_err(|_| NotSealed::Stopped)?
}

/// A file could not be read, or was not what was attached: which one it was. Blocks.
fn which(store: &Store, row: &DraftRow) -> NotSealed {
    let files = damaged(store, &row.files);
    if files.is_empty() {
        // Whatever it was, it has passed.
        NotSealed::Disk(io::Error::other("a file could not be read for a moment"))
    } else {
        NotSealed::Damaged(files)
    }
}

/// Seals the mail `draft` and keeps what it was sealed as, unless something else is agreed to by then: then nothing of it is kept.
pub(super) async fn seal_and_keep(
    store: &Store,
    draft: DraftId,
    from: Sender,
) -> Result<(), NotSealed> {
    let sealed = seal(store, draft, from).await?;
    let agreed = sealed.agreed.clone();
    if store.seal(draft, agreed, vec![sealed.parcel()?]).await? {
        Ok(())
    } else {
        Err(NotSealed::NotAgreed)
    }
}

impl Sealed {
    /// It as the store keeps it.
    pub(super) fn parcel(self) -> Result<NewParcel, NotSealed> {
        let new = |bytes: Bytes| NewBytes {
            file: bytes.file,
            sha256: bytes.look.sha256,
        };
        let facts = self.bytes.look.facts;
        Ok(NewParcel {
            protection: self.agreed.protection,
            internet_id: InternetId::new(self.internet_id.as_str()).ok_or(NotSealed::Sender)?,
            written_at: self.written_at,
            offset_minutes: self.offset_minutes,
            sender: self.sender,
            recipients: self.recipients,
            is_8bit: facts.is_8bit,
            is_international: facts.is_international,
            bytes: new(self.bytes),
            for_sent: self.for_sent.map(new),
        })
    }
}

/// Blocks: it reads and writes files.
fn make(
    store: &Store,
    row: &DraftRow,
    body: &str,
    from: Sender,
    seed: Seed,
    is_wanted: &AtomicBool,
) -> Result<Sealed, NotSealed> {
    let order = row.outbox.as_ref().ok_or(NotSealed::NotAgreed)?;
    if row.dropped || order.agreed != row.as_it_is() || from.account != row.account {
        return Err(NotSealed::NotAgreed);
    }
    let read = revive(row, &Fields::read(&row.fields), body, from, &[]);
    if read.is_cut || !read.embedded.is_empty() {
        return Err(NotSealed::Unreadable);
    }
    let written_at = order.queued_at;
    let offset_minutes = super::open::offset_minutes(written_at);
    let time = SentTime::new(written_at, offset_minutes);
    let message = message_of(store, row, &read.draft, time, seed)?;
    let people = [&message.to, &message.cc, &message.bcc];
    let recipients: Vec<_> = people
        .into_iter()
        .flatten()
        .map(|person| person.address().clone())
        .collect();
    let sender = message.from.address().clone();
    let internet_id = message.message_id().map_err(|_| NotSealed::Sender)?;
    // As the server will be told. What it does not take is said now, and not when the mail was to go.
    Envelope::new(&sender, &recipients).map_err(|error| match error {
        EnvelopeError::ImpossibleDomain(address) if address == sender => NotSealed::Sender,
        _ => NotSealed::Recipient,
    })?;
    let options = WriteOptions {
        with_bcc: false,
        is_international: message.needs_international_server(),
        draft_mark: None,
    };
    let bytes = written(store, &message, &options, is_wanted)?;
    let for_sent = if message.bcc.is_empty() {
        None
    } else {
        let options = WriteOptions {
            with_bcc: true,
            ..options
        };
        Some(written(store, &message, &options, is_wanted)?)
    };
    Ok(Sealed {
        agreed: order.agreed.clone(),
        internet_id,
        written_at,
        offset_minutes,
        sender,
        recipients,
        bytes,
        for_sent,
    })
}

/// The message a draft is.
fn message_of(
    store: &Store,
    row: &DraftRow,
    draft: &Draft,
    time: SentTime,
    seed: Seed,
) -> Result<Outgoing, NotSealed> {
    let lists = [&draft.to, &draft.cc, &draft.bcc];
    if lists.iter().any(|list| list.invalid().next().is_some()) {
        return Err(NotSealed::Recipient);
    }
    let text = draft.body();
    let shown: Vec<_> = draft.parts(&text).attachments;
    let unused: Vec<_> = draft
        .attachments
        .iter()
        .filter(|file| !shown.iter().any(|shown| shown.id == file.id))
        .map(|file| file.id.0)
        .collect();
    if !unused.is_empty() {
        return Err(NotSealed::Unused(unused));
    }
    let mut places = std::collections::HashMap::new();
    // Other bytes in the place of what was attached do not go, whatever their size is.
    let sums: std::collections::HashMap<_, _> = row
        .files
        .iter()
        .map(|file| (file.id, file.sha256))
        .collect();
    for file in row.files.iter().filter(|file| !file.dropped) {
        let stored = file.stored.as_deref().ok_or(NotSealed::File)?;
        let place = store.draft_file_place(stored).map_err(|error| {
            if matches!(&error, StoreError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
            {
                NotSealed::Damaged(Vec::new())
            } else {
                error.into()
            }
        })?;
        places.insert(file.id, place);
    }
    let message = Outgoing::from_draft(draft, text, time, seed, |file| {
        Attached::File(FileContent::File {
            // Every file of the draft is one of the row's, and has a place. An empty one is a file that is not there.
            path: places.remove(&file.id.0).unwrap_or_default(),
            size: file.size,
            sha256: sums.get(&file.id.0).copied().flatten(),
        })
    });
    message.map_err(refused)
}

/// Writes a message to a file of its own, and reads it again from there.
fn written(
    store: &Store,
    message: &Outgoing,
    options: &WriteOptions,
    is_wanted: &AtomicBool,
) -> Result<Bytes, NotSealed> {
    let (copy, file) = store.begin_draft_copy()?;
    let mut out = BufWriter::new(While {
        inner: &file,
        is_wanted,
    });
    let result = message.write(options, &mut out);
    let result = result.and_then(|()| out.flush().map_err(WriteError::Output));
    // What is left in it is not written: the file goes, or is whole.
    drop(out.into_parts());
    if !is_wanted.load(Ordering::Relaxed) {
        return Err(NotSealed::Stopped);
    }
    result.map_err(refused)?;
    let file = store.seal_draft_copy(copy, &file)?;
    Ok(Bytes {
        look: look(While {
            inner: store.open_draft_copy(&file)?,
            is_wanted,
        })?,
        file,
    })
}

/// Reads a message to its end: what a server has to be told of it, and its hash. Blocks.
pub(super) fn look(message: impl Read) -> Result<Look, NotSealed> {
    let mut message = Hashed {
        inner: message,
        hash: Sha256::new(),
    };
    let facts = MessageFacts::read(&mut message).map_err(|error| match error.kind() {
        io::ErrorKind::InvalidData => {
            tracing::error!(%error, "a mail of ours is no message");
            NotSealed::Fault(error)
        }
        io::ErrorKind::Other
            if error
                .get_ref()
                .is_some_and(<dyn std::error::Error + Send + Sync>::is::<Unwanted>) =>
        {
            NotSealed::Stopped
        }
        _ => NotSealed::Disk(error),
    })?;
    Ok(Look {
        facts,
        sha256: message.hash.finalize().into(),
    })
}

/// What an error of writing means for the mail.
fn refused(error: WriteError) -> NotSealed {
    match error {
        WriteError::Output(error) => NotSealed::Disk(error),
        WriteError::Random(error) => NotSealed::Disk(io::Error::other(error)),
        WriteError::File(error) => {
            tracing::warn!(kind = ?error.kind(), "a file of a mail cannot be read");
            NotSealed::Damaged(Vec::new())
        }
        WriteError::FileChanged => NotSealed::Damaged(Vec::new()),
        WriteError::MissingPictures(_) => NotSealed::File,
        WriteError::ImpossibleDomain => NotSealed::Recipient,
        error => {
            tracing::error!(%error, "a mail could not be written");
            NotSealed::Fault(io::Error::other(error))
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("nobody waits for it any more")]
struct Unwanted;

/// A file that is read or written only while somebody wants that.
struct While<'a, F> {
    inner: F,
    is_wanted: &'a AtomicBool,
}

impl<F> While<'_, F> {
    fn go_on(&self) -> io::Result<()> {
        if self.is_wanted.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err(io::Error::other(Unwanted))
        }
    }
}

impl Write for While<'_, &File> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.go_on()?;
        self.inner.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<F: Read> Read for While<'_, F> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.go_on()?;
        self.inner.read(bytes)
    }
}

/// Takes the hash of what is read.
struct Hashed<R> {
    inner: R,
    hash: Sha256,
}

impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(bytes)?;
        self.hash.update(&bytes[..count]);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read that comes after whoever waited has gone.
    struct LeavesAt<'a>(&'a AtomicBool, usize);

    impl Read for LeavesAt<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            assert!(self.1 > 0, "it reads on");
            self.1 -= 1;
            if self.1 == 0 {
                self.0.store(false, Ordering::Relaxed);
            }
            bytes[..3].copy_from_slice(b"a\r\n");
            Ok(3)
        }
    }

    /// Long work ends in the middle, and says that it was stopped and not that the disk is bad.
    #[test]
    fn work_nobody_waits_for_ends_where_it_is() {
        let is_wanted = AtomicBool::new(true);
        let reading = While {
            inner: LeavesAt(&is_wanted, 3),
            is_wanted: &is_wanted,
        };
        let error = look(reading).unwrap_err();
        assert!(matches!(error, NotSealed::Stopped), "{error:?}");
        assert_eq!(error.then(), Then::Later);

        let file = tempfile::tempfile().unwrap();
        let mut writing = While {
            inner: &file,
            is_wanted: &is_wanted,
        };
        assert!(writing.write(b"a").is_err());
        is_wanted.store(true, Ordering::Relaxed);
        writing.write_all(b"ab").unwrap();
        assert_eq!(file.metadata().unwrap().len(), 2);
    }

    /// What is no message is a fault of ours, and what cannot be read may pass.
    #[test]
    fn a_look_tells_a_bad_message_from_a_bad_disk() {
        struct Bad;
        impl Read for Bad {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        assert!(matches!(look(Bad), Err(NotSealed::Disk(_))));
        for bytes in [&b""[..], b"a\nb\r\n", b"a"] {
            let error = look(bytes).unwrap_err();
            assert!(matches!(error, NotSealed::Fault(_)), "{error:?}");
            assert_eq!(error.then(), Then::Failed(FailureReason::NotAsAgreed));
        }
    }
}
