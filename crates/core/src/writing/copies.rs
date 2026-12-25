//! Whether my-mail's own copies of the files of a mail are still what was attached.
//!
//! A copy can be lost or changed on the disk after it was made. It does not go then, neither with the message that is made here nor up to
//! the server, and the user is told which file has to be attached again.

use std::io::{self, Read};

use my_mail_store::{DraftFile, Store};
use sha2::{Digest as _, Sha256};

/// Whether the copy of `file` cannot be read whole, or has not the bytes it had when it was attached. A file that has no copy
/// is not damaged. Without a sum, from before those were kept, only the size tells. Blocks.
pub(super) fn is_damaged(store: &Store, file: &DraftFile) -> bool {
    let Some(stored) = file.stored.as_deref() else {
        return false;
    };
    let copy = match store.open_draft_file(stored) {
        Ok(copy) => copy,
        Err(error) => {
            tracing::error!(%error, "the copy of an attached file cannot be opened");
            return true;
        }
    };
    match sum(copy) {
        Ok((size, sha256)) => {
            let is_other = size != file.sealed_size.unwrap_or(file.size)
                || file.sha256.is_some_and(|noted| noted != sha256);
            if is_other {
                tracing::error!("the copy of an attached file is not what was attached");
            }
            is_other
        }
        Err(error) => {
            tracing::error!(kind = ?error.kind(), "the copy of an attached file cannot be read");
            true
        }
    }
}

/// Which of `files` are damaged. Blocks.
pub(super) fn damaged(store: &Store, files: &[DraftFile]) -> Vec<i64> {
    let files = files.iter().filter(|file| !file.dropped);
    files
        .filter(|file| is_damaged(store, file))
        .map(|file| file.id)
        .collect()
}

fn sum(mut copy: impl Read) -> io::Result<(u64, [u8; 32])> {
    let mut hash = Sha256::new();
    let size = io::copy(&mut copy, &mut HashWriter(&mut hash))?;
    Ok((size, hash.finalize().into()))
}

/// The sum of what is written to it.
pub(super) struct HashWriter<'a>(pub(super) &'a mut Sha256);

impl io::Write for HashWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
