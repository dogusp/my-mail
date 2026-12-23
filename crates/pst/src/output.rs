//! Where a message goes.

use std::fs::File;
use std::io::{self, BufWriter, Cursor, Seek, SeekFrom, Write};

/// Something a message can be written to, and changed in afterwards in one place.
///
/// A message without a number (`Message-ID`) gets one that is made from all that is in it. To read its files only once,
/// they are written first; then the number is put into the room that was left for it in the header. That is part of
/// [`Pst::write_message`](crate::Pst::write_message), which gives an error when it does not succeed: a message
/// without its number is never one that was written.
///
/// What sends the bytes on while they come, such as a process that has only a pipe, has to send the [`Patch`]
/// after them, and who keeps the message there puts it in.
pub trait Output: Write {
    /// Puts bytes in place of others that were written.
    ///
    /// # Errors
    /// When they are not there afterwards.
    fn patch(&mut self, patch: Patch<'_>) -> io::Result<()>;
}

/// Bytes that belong in place of others.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Patch<'a> {
    /// Where, from the first byte of the message.
    pub at: u64,
    /// How long the message is. After it nothing was written.
    pub size: u64,
    /// What belongs there. It takes as much room as what is there.
    pub bytes: &'a [u8],
}

impl std::fmt::Debug for Patch<'_> {
    /// Without the bytes: the number of a message can be looked for.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Patch")
            .field("at", &self.at)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl Output for Vec<u8> {
    fn patch(&mut self, patch: Patch<'_>) -> io::Result<()> {
        let start = usize::try_from(patch.size).ok();
        let start = start.and_then(|size| self.len().checked_sub(size));
        let message = start.and_then(|start| self.get_mut(start..));
        let at = usize::try_from(patch.at).ok();
        let room = message
            .zip(at)
            .and_then(|(message, at)| message.get_mut(at..)?.get_mut(..patch.bytes.len()));
        room.ok_or_else(no_room)?.copy_from_slice(patch.bytes);
        Ok(())
    }
}

impl Output for Cursor<Vec<u8>> {
    fn patch(&mut self, patch: Patch<'_>) -> io::Result<()> {
        patch_in(self, patch)
    }
}

impl Output for File {
    /// The file must not be one that is open for appending: that writes everything to its end, which is an error
    /// here.
    fn patch(&mut self, patch: Patch<'_>) -> io::Result<()> {
        patch_in(self, patch)
    }
}

impl<W: Write + Seek> Output for BufWriter<W> {
    fn patch(&mut self, patch: Patch<'_>) -> io::Result<()> {
        patch_in(self, patch)
    }
}

/// Nothing is kept, so nothing has to be changed.
impl Output for io::Sink {
    fn patch(&mut self, _: Patch<'_>) -> io::Result<()> {
        Ok(())
    }
}

fn no_room() -> io::Error {
    io::Error::other("the message is not where it was written")
}

/// Goes back, writes, and returns to the end.
fn patch_in(out: &mut (impl Write + Seek), patch: Patch<'_>) -> io::Result<()> {
    let end = out.stream_position()?;
    let start = end.checked_sub(patch.size).ok_or_else(no_room)?;
    out.seek(SeekFrom::Start(start + patch.at))?;
    out.write_all(patch.bytes)?;
    // A file that is open for appending has written elsewhere, and is now there.
    out.flush()?;
    if out.stream_position()? != start + patch.at + patch.bytes.len() as u64 {
        return Err(no_room());
    }
    out.seek(SeekFrom::Start(end))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: Patch<'_> = Patch {
        at: 2,
        size: 6,
        bytes: b"XY",
    };

    /// Something before the message, and the message.
    fn fill(out: &mut dyn Write) {
        out.write_all(b"before").unwrap();
        out.write_all(b"ab  ef").unwrap();
    }

    #[test]
    fn in_memory() {
        let mut out = Vec::new();
        fill(&mut out);
        out.patch(PATCH).unwrap();
        out.push(b'.');
        assert_eq!(out, b"beforeabXYef.");
        for (at, size) in [(5, 6), (7, 6), (0, 14), (u64::MAX, 6), (0, u64::MAX)] {
            assert!(out.patch(Patch { at, size, ..PATCH }).is_err());
        }
        assert_eq!(out, b"beforeabXYef.");
    }

    #[test]
    fn where_one_can_go_back() {
        let mut out = Cursor::new(Vec::new());
        fill(&mut out);
        out.patch(PATCH).unwrap();
        out.write_all(b".").unwrap();
        assert_eq!(out.get_ref(), b"beforeabXYef.");
        let long = Patch { size: 14, ..PATCH };
        assert!(out.patch(long).is_err());
        io::sink().patch(PATCH).unwrap();
        assert_eq!(format!("{PATCH:?}"), "Patch { at: 2, size: 6, .. }");
    }

    #[test]
    fn in_a_file() {
        let name = format!("my-mail-pst-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut out = BufWriter::new(File::create(&path).unwrap());
        fill(&mut out);
        out.patch(PATCH).unwrap();
        out.write_all(b".").unwrap();
        out.into_inner()
            .unwrap()
            .patch(Patch { size: 7, ..PATCH })
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"beforeabXYef.");
        // One that can only grow keeps the room empty, and that is told.
        let file = File::options().append(true).open(&path).unwrap();
        let mut out = file;
        fill(&mut out);
        let told = out.patch(PATCH);
        std::fs::remove_file(&path).unwrap();
        assert!(told.is_err());
    }
}
