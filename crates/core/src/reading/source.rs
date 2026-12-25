//! A message as it is on the wire, for "View source": its start, as text that shows everything there
//! is, also what a sender hides.

use std::io::{self, ErrorKind};
use std::pin::Pin;
use std::task::{Context, Poll};

use my_mail_model::ServerId;
use my_mail_provider::{Client, DownloadError};
use tokio::io::AsyncWrite;

use super::view::{MessageSource, Problem};
use crate::mail::Mailbox;

/// How much of a message is shown: all the headers and the text, and of the files after them no more
/// than anybody reads.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// Takes the first bytes and then ends the download.
#[derive(Default)]
struct Start {
    bytes: Vec<u8>,
    full: bool,
}

impl AsyncWrite for Start {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let room = MAX_SOURCE_BYTES - self.bytes.len();
        if room == 0 && !bytes.is_empty() {
            self.full = true;
            return Poll::Ready(Err(ErrorKind::WriteZero.into()));
        }
        let taken = &bytes[..bytes.len().min(room)];
        self.bytes.extend_from_slice(taken);
        Poll::Ready(Ok(taken.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Reads the source of `message`.
pub(super) async fn read<M: Mailbox>(
    client: &Client<M>,
    message: &ServerId,
) -> Result<MessageSource, Problem> {
    let mut start = Start::default();
    let done = client
        .download(message, None, &mut start, u64::MAX, |_| {})
        .await;
    match done {
        Ok(_) => {}
        Err(_) if start.full => {}
        Err(DownloadError::Provider(error)) => return Err(Problem::from_provider(&error)),
        // Nothing else fails: the memory takes what comes, and any size is accepted.
        Err(_) => return Err(Problem::not_found()),
    }
    Ok(MessageSource {
        text: visible(&start.bytes),
        whole: !start.full,
    })
}

/// The source of a message whose bytes are here.
pub(super) fn of(bytes: &[u8]) -> MessageSource {
    MessageSource {
        text: visible(&bytes[..bytes.len().min(MAX_SOURCE_BYTES)]),
        whole: bytes.len() <= MAX_SOURCE_BYTES,
    }
}

/// The bytes as text. What is not UTF-8, and every character that would not be seen or would turn
/// the order of others around, is shown as U+FFFD.
fn visible(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' if characters.peek() == Some(&'\n') => {}
            '\r' => out.push('\n'),
            '\n' | '\t' => out.push(character),
            '\u{AD}'
            | '\u{61C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}' => out.push(char::REPLACEMENT_CHARACTER),
            character if character.is_control() => out.push(char::REPLACEMENT_CHARACTER),
            character => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt as _;

    use super::*;

    #[test]
    fn what_is_hidden_is_seen() {
        assert_eq!(visible(b"A: b\r\n\tc\rd\n"), "A: b\n\tc\nd\n");
        assert_eq!(
            visible("Zoë \u{202E}fdp.exe".as_bytes()),
            "Zoë \u{FFFD}fdp.exe"
        );
        assert_eq!(
            visible("a\u{200B}b\u{0}c\u{1b}".as_bytes()),
            "a\u{FFFD}b\u{FFFD}c\u{FFFD}"
        );
        assert_eq!(visible(b"\xff"), "\u{FFFD}");
        assert_eq!(visible(b""), "");
    }

    #[tokio::test]
    async fn only_the_start_is_kept() {
        let mut start = Start::default();
        start
            .write_all(&vec![b'a'; MAX_SOURCE_BYTES])
            .await
            .unwrap();
        start.write_all(b"").await.unwrap();
        start.flush().await.unwrap();
        assert!(!start.full);
        assert!(start.write_all(b"b").await.is_err());
        assert!(start.full);
        assert_eq!(start.bytes.len(), MAX_SOURCE_BYTES);
        start.shutdown().await.unwrap();
    }
}
