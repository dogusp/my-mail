//! Drafts that only their writer can open: from the text and the files as they are to what is kept, and back.
//!
//! **What is to be encrypted is never written down readable**, not even when it can't be encrypted: then the last version that could be stays
//! what is kept, and the user hears that the newest is only in the window.

use std::io::Read as _;
use std::sync::Arc;

use my_mail_model::{AccountId, Mailbox};
use my_mail_store::{
    Copied, CopyError, DraftFile, DraftText, FileCopy, NewDraftFile, OwnKeyId, Protection,
    SealedFrom, Store, StoreError,
};
use sha2::{Digest as _, Sha256};

use super::attached::{self, WithoutBcc};
use super::fetching::Sources;
use super::open::Fresh;
use super::server_draft::Trouble;
use crate::ProblemReason;
use crate::mail;
use crate::protection::{NotProtected, Protects};
use crate::reading::Problem;

/// Why a draft was not made into what is to be kept.
#[derive(Debug, thiserror::Error)]
pub(super) enum NotClosed {
    #[error(transparent)]
    Keys(#[from] NotProtected),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A file of it that only the server has could not be brought here.
    #[error(transparent)]
    File(#[from] Trouble),
    /// The copy of a file is not what was attached.
    #[error("the copy of a file changed on the disk")]
    Damaged,
    #[error("work on a draft failed")]
    Stopped,
}

impl NotClosed {
    pub(super) fn problem(&self) -> Problem {
        match self {
            Self::Store(error) => Problem::from_store(error),
            Self::File(trouble) => trouble.problem(),
            Self::Keys(_) | Self::Damaged | Self::Stopped => Problem {
                reason: ProblemReason::Unexpected,
                details: self.to_string(),
            },
        }
    }
}

/// Encrypts and opens what is kept of drafts.
#[derive(Clone)]
pub(super) struct Closer {
    pub(super) store: Store,
    pub(super) protects: Arc<dyn Protects>,
    /// The address it is written from.
    pub(super) account: String,
}

/// What there is to be done.
pub(super) struct Work {
    /// The account it is written from.
    pub(super) account: AccountId,
    pub(super) body: String,
    /// How it is to go out from now on.
    pub(super) protection: Protection,
    /// The files that are kept in the other way, or for another key of ours.
    pub(super) files: Vec<DraftFile>,
    /// The files that are not kept yet.
    pub(super) fresh: Vec<Fresh>,
}

/// What is to be kept.
pub(super) struct Made {
    /// The account it was made for: another one has another key.
    pub(super) account: AccountId,
    /// The text it was made of.
    pub(super) body: String,
    pub(super) protection: Protection,
    pub(super) text: DraftText,
    /// Which of our keys opens the text, when it is encrypted.
    pub(super) sealed_for: Option<OwnKeyId>,
    pub(super) files: Vec<FileCopy>,
    /// Each with the number it has in the window.
    pub(super) fresh: Vec<(i64, NewDraftFile)>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, NotClosed> + Send + 'static,
) -> Result<T, NotClosed> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| NotClosed::Stopped)?
}

fn copied(error: CopyError) -> NotClosed {
    match error {
        CopyError::Store(error) => error.into(),
        _ => NotClosed::Stopped,
    }
}

fn read_whole(file: &mut std::fs::File) -> Result<Vec<u8>, NotClosed> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|_| NotClosed::Damaged)?;
    Ok(bytes)
}

/// The bytes of a copy, which are those that were noted.
async fn bytes_of(store: &Store, file: &DraftFile) -> Result<Vec<u8>, NotClosed> {
    let stored = file.stored.clone().ok_or(NotClosed::Damaged)?;
    let (store, sha256) = (store.clone(), file.sha256);
    blocking(move || {
        let mut file = store.open_draft_file(&stored).map_err(|error| {
            let is_gone = matches!(&error, StoreError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound);
            if is_gone { NotClosed::Damaged } else { error.into() }
        })?;
        let bytes = read_whole(&mut file)?;
        let is_it = sha256.is_none_or(|noted| noted == <[u8; 32]>::from(Sha256::digest(&bytes)));
        is_it.then_some(bytes).ok_or(NotClosed::Damaged)
    })
    .await
}

async fn keep(store: &Store, bytes: Vec<u8>) -> Result<Copied, NotClosed> {
    let store = store.clone();
    blocking(move || {
        let copy = store.copy_for_draft(&mut bytes.as_slice(), u64::MAX, &|| true);
        copy.map_err(copied)
    })
    .await
}

impl Closer {
    /// These bytes, encrypted, in a copy of their own, and which key opens that.
    pub(super) async fn close(&self, bytes: Vec<u8>) -> Result<(Copied, OwnKeyId), NotClosed> {
        let sealed = self.protects.close(self.account.clone(), bytes).await?;
        Ok((keep(&self.store, sealed.bytes).await?, sealed.key))
    }

    /// The copy of a file that is about to be added, kept in the other way. `sealed_from` says of what it is made when it is encrypted now.
    pub(super) async fn turn(
        &self,
        copy: Copied,
        sealed_from: Option<SealedFrom>,
        is_closed: bool,
    ) -> Result<(Copied, Option<SealedFrom>), NotClosed> {
        if sealed_from.is_some() == is_closed {
            return Ok((copy, sealed_from));
        }
        let bytes = self.bytes_of_copy(copy).await?;
        self.kept(bytes, sealed_from.is_some(), is_closed).await
    }

    /// The same for one that is encrypted, when nobody knows for which key: it is encrypted for ours, or not any more.
    async fn turn_sealed(
        &self,
        copy: Copied,
        is_closed: bool,
    ) -> Result<(Copied, Option<SealedFrom>), NotClosed> {
        let bytes = self.bytes_of_copy(copy).await?;
        self.kept(bytes, true, is_closed).await
    }

    /// What is in a copy, which goes.
    async fn bytes_of_copy(&self, copy: Copied) -> Result<Vec<u8>, NotClosed> {
        let store = self.store.clone();
        blocking(move || read_whole(&mut store.open_draft_copy(&copy)?)).await
    }

    /// A copy of these bytes as it is to be kept. **What is encrypted before and after is not written down readable in between.**
    async fn kept(
        &self,
        bytes: Vec<u8>,
        is_sealed: bool,
        is_closed: bool,
    ) -> Result<(Copied, Option<SealedFrom>), NotClosed> {
        let bytes = if is_sealed {
            self.protects.open(bytes).await?
        } else {
            bytes
        };
        if !is_closed {
            return Ok((keep(&self.store, bytes).await?, None));
        }
        let size = bytes.len() as u64;
        let (copy, key) = self.close(bytes).await?;
        Ok((copy, Some(SealedFrom { size, key })))
    }

    /// What is in the copy of a file, whichever way it is kept.
    pub(super) async fn read(&self, file: &DraftFile) -> Result<Vec<u8>, NotClosed> {
        let bytes = bytes_of(&self.store, file).await?;
        if file.sealed_size.is_none() {
            return Ok(bytes);
        }
        let opened = self.protects.open(bytes).await?;
        let is_whole = opened.len() as u64 == file.size;
        is_whole.then_some(opened).ok_or(NotClosed::Damaged)
    }
}

/// A copy of a file whose message doesn't name the people in its Bcc any more, kept as the file is.
pub(super) async fn without_hidden(
    store: &Store,
    closer: Option<&Closer>,
    file: &DraftFile,
) -> Result<(Copied, Option<SealedFrom>), NotClosed> {
    let bytes = read_file(store, closer, file).await?;
    let without = blocking(move || {
        let mut without = Vec::with_capacity(bytes.len());
        let read = WithoutBcc::new(bytes.as_slice()).read_to_end(&mut without);
        read.map_err(|_| NotClosed::Stopped)?;
        Ok(without)
    });
    let without = without.await?;
    if file.sealed_size.is_none() {
        return Ok((keep(store, without).await?, None));
    }
    let closer = closer.ok_or(NotProtected::NoKeyOfOurs)?;
    let size = without.len() as u64;
    let (copy, key) = closer.close(without).await?;
    Ok((copy, Some(SealedFrom { size, key })))
}

/// Who is in the Bcc of a file's message.
pub(super) async fn hidden_in(
    store: &Store,
    closer: Option<&Closer>,
    file: &DraftFile,
) -> Result<Vec<Mailbox>, NotClosed> {
    let bytes = read_file(store, closer, file).await?;
    let hidden =
        blocking(move || attached::hidden_in(bytes.as_slice()).map_err(|_| NotClosed::Stopped));
    Ok(hidden.await?.map_or_else(Vec::new, |hidden| hidden.people))
}

async fn read_file(
    store: &Store,
    closer: Option<&Closer>,
    file: &DraftFile,
) -> Result<Vec<u8>, NotClosed> {
    if file.sealed_size.is_none() {
        return bytes_of(store, file).await;
    }
    closer.ok_or(NotProtected::NoKeyOfOurs)?.read(file).await
}

/// Makes everything that is to be kept. Without a `closer` nothing is encrypted or opened, and what needs that fails.
pub(super) async fn make<M: mail::Mailbox>(
    store: &Store,
    closer: Option<&Closer>,
    work: Work,
    sources: &Sources<M>,
) -> Result<Made, NotClosed> {
    let is_closed = work.protection == Protection::Encrypted;
    let need = || closer.ok_or(NotClosed::Keys(NotProtected::NoKeyOfOurs));
    let is_sealed = |file: &DraftFile| file.stored.is_some() && file.sealed_size.is_some();
    let ours = if is_closed && work.files.iter().any(is_sealed) {
        let closer = need()?;
        let account = closer.account.clone();
        Some(closer.protects.closes_with(account).await?)
    } else {
        None
    };
    let mut files = Vec::new();
    for file in work.files {
        if ours.is_some() && is_sealed(&file) && file.sealed_for == ours {
            continue;
        }
        let bytes = if file.stored.is_none() {
            // The server's copy of the draft goes, and this with it.
            sources.bytes(&file).await?
        } else if file.sealed_size.is_some() {
            match need()?.read(&file).await {
                Ok(bytes) => bytes,
                // It stays encrypted for the key it had, and no change of the text is lost for that. [`super::closed_for`] sees to it.
                Err(error) if is_closed => {
                    tracing::warn!(%error, "a file stays encrypted for another key of ours");
                    continue;
                }
                Err(error) => return Err(error),
            }
        } else {
            bytes_of(store, &file).await?
        };
        let size = bytes.len() as u64;
        let (copy, sealed_from) = if is_closed {
            let (copy, key) = need()?.close(bytes).await?;
            (copy, Some(SealedFrom { size, key }))
        } else {
            (keep(store, bytes).await?, None)
        };
        files.push(FileCopy {
            file: file.id,
            copy,
            sealed_from,
        });
    }
    let mut fresh = Vec::new();
    for one in work.fresh {
        fresh.push((one.id, new_file(store, closer, one, is_closed).await?));
    }
    let (text, sealed_for) = if is_closed {
        let closer = need()?;
        let bytes = work.body.clone().into_bytes();
        let sealed = closer.protects.close(closer.account.clone(), bytes).await?;
        (DraftText::Sealed(sealed.bytes), Some(sealed.key))
    } else {
        (DraftText::Readable(work.body.clone()), None)
    };
    Ok(Made {
        account: work.account,
        body: work.body,
        protection: work.protection,
        text,
        sealed_for,
        files,
        fresh,
    })
}

/// A file that is not kept yet. What is in memory is on the disk only as it is to be kept.
async fn new_file(
    store: &Store,
    closer: Option<&Closer>,
    mut one: Fresh,
    is_closed: bool,
) -> Result<NewDraftFile, NotClosed> {
    let need = || closer.ok_or(NotClosed::Keys(NotProtected::NoKeyOfOurs));
    if is_closed && let Some(bytes) = one.bytes.take() {
        let (copy, key) = need()?.close(bytes).await?;
        let mut file = into_new(store, one).await?;
        (file.copy, file.sealed_for) = (Some(copy), Some(key));
        return Ok(file);
    }
    // The copy of a draft that is gone is as that was kept, and its key may be another account's.
    let was_sealed = one.is_sealed;
    let mut file = into_new(store, one).await?;
    let Some(copy) = file.copy.take() else {
        return Ok(file);
    };
    let (copy, sealed_from) = if was_sealed {
        need()?.turn_sealed(copy, is_closed).await?
    } else if is_closed {
        need()?.turn(copy, None, true).await?
    } else {
        (copy, None)
    };
    file.sealed_for = sealed_from.map(|from| from.key);
    file.copy = Some(copy);
    Ok(file)
}

async fn into_new(store: &Store, one: Fresh) -> Result<NewDraftFile, NotClosed> {
    let store = store.clone();
    blocking(move || one.into_new(&store).map_err(copied)).await
}

/// The text of a draft as it was written. `None` when nothing of an encrypted one was kept yet.
pub(super) async fn text(
    protects: Option<&Arc<dyn Protects>>,
    text: DraftText,
) -> Result<Option<String>, NotClosed> {
    match text {
        DraftText::Readable(text) => Ok(Some(text)),
        DraftText::NotYet => Ok(None),
        DraftText::Sealed(bytes) => {
            let protects = protects.ok_or(NotProtected::NoKeyOfOurs)?;
            let opened = protects.open(bytes).await?;
            let text = String::from_utf8(opened).map_err(|_| NotProtected::Unreadable)?;
            Ok(Some(text))
        }
    }
}
