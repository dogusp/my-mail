//! What one start of my-mail says to the one that runs: a line of JSON, answered by a line. It can be of another version,
//! before or after an update, so what is not known is passed over.

use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::Arrived;

/// More than any link that is of use.
const LONGEST: u64 = 256 * 1024;

const HEARD: u8 = b'.';

#[derive(Serialize, Deserialize)]
struct Words {
    #[serde(default)]
    link: Option<String>,
}

/// Says what this one was `started_with`, and waits until it was heard.
pub(super) async fn say(
    to: &mut (impl AsyncRead + AsyncWrite + Unpin),
    started_with: &Arrived,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(&Words {
        link: started_with.link.clone(),
    })?;
    line.push(b'\n');
    to.write_all(&line).await?;
    if to.read_u8().await? == HEARD {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

/// Hears what another start says. It is to be answered with [`heard`].
pub(super) async fn hear(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Arrived> {
    let mut line = Vec::new();
    let mut from = from.take(LONGEST);
    // Not a byte at a time, and no further than the line: nothing follows it before the answer.
    while line.last() != Some(&b'\n') {
        if from.read_buf(&mut line).await? == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    let words: Words = serde_json::from_slice(&line)?;
    Ok(Arrived {
        link: words.link,
        activation: None,
    })
}

/// Tells the other one that it was heard.
pub(super) async fn heard(to: &mut (impl AsyncWrite + Unpin)) -> io::Result<()> {
    to.write_u8(HEARD).await?;
    to.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrived(link: Option<&str>) -> Arrived {
        Arrived {
            link: link.map(str::to_owned),
            activation: None,
        }
    }

    #[tokio::test]
    async fn what_is_said_is_heard_whole() {
        let long = format!("mailto:ann@example.com?body={}", "a".repeat(100_000));
        for link in [
            None,
            Some("mailto:ann@example.com?subject=a%0Ab\n\"c\""),
            Some(&long),
        ] {
            let (mut outside, mut inside) = tokio::io::duplex(1000);
            let listening = async {
                let said = hear(&mut inside).await.unwrap();
                heard(&mut inside).await.unwrap();
                said
            };
            let started_with = arrived(link);
            let (told, said) = tokio::join!(say(&mut outside, &started_with), listening);
            told.unwrap();
            assert!(said == started_with);
        }
    }

    #[tokio::test]
    async fn what_makes_no_sense_is_an_error_and_has_an_end() {
        let endless = vec![b' '; 300 * 1024];
        for said in [
            &b""[..],
            b"\n",
            b"{}",
            b"hello\n",
            b"{\"link\":5}\n",
            &endless,
        ] {
            assert!(hear(&mut &said[..]).await.is_err());
        }
        // Of a later version.
        let later = hear(&mut &b"{\"new\":[1],\"link\":\"mailto:a@b\"}\n"[..]).await;
        assert!(later.unwrap() == arrived(Some("mailto:a@b")));
        assert!(hear(&mut &b"{}\n"[..]).await.unwrap() == arrived(None));
    }

    #[tokio::test]
    async fn one_that_goes_away_without_an_answer_did_not_hear() {
        for answer in [None, Some(b'?')] {
            let (mut outside, mut inside) = tokio::io::duplex(1000);
            let listening = async move {
                hear(&mut inside).await.unwrap();
                if let Some(answer) = answer {
                    inside.write_u8(answer).await.unwrap();
                }
            };
            let nothing = arrived(None);
            let (told, ()) = tokio::join!(say(&mut outside, &nothing), listening);
            assert!(told.is_err());
        }
    }
}
