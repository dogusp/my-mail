//! A look at the header of a message on its way out.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt as _};

/// How much is read at a time.
const BLOCK: usize = 8 * 1024;

/// The first bytes of a message, with its whole header among them.
pub(super) async fn read(source: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut start = Vec::with_capacity(BLOCK);
    let mut looked_at = 0;
    loop {
        let came = source.take(BLOCK as u64).read_buf(&mut start).await?;
        // The end of the last piece may be the start of what is looked for.
        let from = usize::saturating_sub(looked_at, 3);
        if came == 0
            || start.starts_with(b"\r\n")
            || start[from..].windows(4).any(|four| four == b"\r\n\r\n")
        {
            return Ok(start);
        }
        looked_at = start.len();
    }
}

/// Whether a field of the header tells who is in Bcc, for this sending or an earlier one (`Resent-Bcc`).
pub(super) fn names_bcc(start: &[u8]) -> bool {
    start
        .split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        // What follows is the text.
        .take_while(|line| !line.is_empty())
        // A line that goes on from the one before begins with a space, and so does no name.
        .filter_map(|line| line.split(|byte| *byte == b':').next())
        .map(<[u8]>::trim_ascii_end)
        .any(|name| name.eq_ignore_ascii_case(b"bcc") || name.eq_ignore_ascii_case(b"resent-bcc"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However small the pieces are, no more of a large mail is kept than its header.
    #[tokio::test]
    async fn it_ends_with_the_header() {
        let header = b"Subject: a\r\nBcc: eve@example.org\r\n\r\n";
        let (mut file, mut source) = tokio::io::duplex(1);
        let writing = tokio::spawn(async move {
            let letter = [header.as_slice(), &[b'x'; 100]].concat();
            let _ = tokio::io::AsyncWriteExt::write_all(&mut file, &letter).await;
        });
        let start = read(&mut source).await.unwrap();
        assert_eq!(start, header);
        assert!(names_bcc(&start));
        drop(source);
        writing.await.unwrap();
    }
}
