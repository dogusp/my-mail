//! The parsers of untrusted input and a whole conversation, reachable from the fuzz targets
//! (`fuzz/`) and the property tests. Built only with the `fuzzing` feature; not part of the crate's
//! API. Each function checks the promises its subject makes.

#![allow(
    clippy::missing_panics_doc,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a fuzz target reports a broken promise by panicking"
)]

use my_mail_net::{Credential, Host};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::capabilities::Capabilities;
use crate::connection::{Parcel, send, sign_in};
use crate::content::{MessageFacts, Outflow, unstuff};
use crate::envelope::Envelope;
use crate::error::{NotSent, SendError, Step};
use crate::reply::{Answer, ReplyReader};
use crate::wire::Wire;

fn answers(input: &[u8], step: usize) -> (Vec<Answer>, bool) {
    let mut reader = ReplyReader::default();
    let mut found = Vec::new();
    for piece in input.chunks(step.max(1)) {
        reader.push(piece);
        loop {
            match reader.next() {
                Ok(Some(answer)) => found.push(answer),
                Ok(None) => break,
                Err(_) => return (found, false),
            }
        }
    }
    (found, true)
}

/// Any bytes as answers: the same ones however the network cuts them, each within its limits.
pub fn reply(input: &[u8]) {
    let (step, input) = input.split_first().unwrap_or((&1, input));
    let found = answers(input, usize::from(*step));
    assert_eq!(found, answers(input, usize::MAX));
    for answer in found.0 {
        assert!((200..600).contains(&answer.code));
        assert!((1..=100).contains(&answer.lines.len()));
        let reply = answer.into_reply();
        assert!(reply.text().for_user().chars().count() <= 300);
    }
}

/// Any bytes as the answer to `EHLO`.
pub fn ehlo(input: &[u8]) {
    for answer in answers(input, usize::MAX).0 {
        let capabilities = Capabilities::read(&answer);
        assert!(capabilities.mechanisms().count() <= 40);
        assert!(capabilities.mechanisms().all(|name| name.len() <= 32));
        assert_ne!(capabilities.max_message_len(), Some(0));
    }
}

/// A whole conversation with a server that says whatever is in `input`: what stands between two
/// bytes of 255 is one thing it says, after it heard something. Whatever it says, the result must be
/// true.
pub fn conversation(input: &[u8]) {
    const PASSWORD: &str = "correct horse";
    const MESSAGE: &[u8] = b"Subject: x\r\n\r\n.one\r\n..\r\ntwo\r\n";
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    runtime.block_on(async {
        let (ours, mut theirs) = tokio::io::duplex(64 * 1024);
        let sayings: Vec<Vec<u8>> = input.split(|b| *b == 255).map(<[u8]>::to_vec).collect();
        let server = tokio::spawn(async move {
            let mut heard = Vec::new();
            for saying in sayings {
                if theirs.read_buf(&mut heard).await.unwrap_or(0) == 0
                    || theirs.write_all(&saying).await.is_err()
                {
                    break;
                }
            }
            let _ = theirs.shutdown().await;
            let _ = theirs.read_to_end(&mut heard).await;
            heard
        });

        let mut wire = Wire::new(ours);
        let capabilities = Capabilities::read(&Answer {
            code: 250,
            lines: ["x", "PIPELINING", "SIZE 1000", "AUTH LOGIN"]
                .map(|line| line.as_bytes().to_vec())
                .to_vec(),
        });
        let credential = Credential::password("me", PASSWORD.into()).unwrap();
        let host = Host::new("mail.example.org").unwrap();
        let mut marked = false;
        let mut result = None;
        if sign_in(&mut wire, &capabilities, credential, host, 465)
            .await
            .is_ok()
        {
            let to = ["a@example.org", "b@example.org"].map(|text| text.parse().unwrap());
            let envelope = Envelope::new(&to[0], &to).unwrap();
            let parcel = Parcel {
                envelope: &envelope,
                facts: MessageFacts::read(MESSAGE).unwrap(),
                message: MESSAGE,
            };
            let mark = || {
                marked = true;
                async { Ok(()) }
            };
            let stop = std::future::pending();
            result = Some(send(&mut wire, &capabilities, parcel, mark, stop).await);
        }
        wire.leave(b"QUIT\r\n").await;

        let heard = server.await.unwrap();
        let end = heard
            .windows(Outflow::END.len())
            .position(|window| window == Outflow::END);
        if let Some(end) = end {
            assert!(marked, "the end left without the mark");
            let begin = heard
                .windows(6)
                .position(|window| window == b"DATA\r\n")
                .expect("a message without DATA")
                + 6;
            let message = unstuff(&heard[begin..end + Outflow::END.len()]);
            assert_eq!(message.as_deref(), Some(MESSAGE));
        }
        match result {
            Some(Ok(accepted)) => {
                assert!(end.is_some(), "sent, and the server has no whole message");
                assert_eq!(accepted.reply.code() / 100, 2);
            }
            Some(Err(SendError::NotSent(NotSent::Refused {
                step: Step::Message,
                reply,
            }))) => assert!(reply.code() >= 400),
            Some(Err(SendError::NotSent(why))) => {
                assert!(end.is_none(), "not sent ({why}), and the server has it all");
            }
            Some(Err(SendError::Unknown(_))) => assert!(marked),
            None => assert!(end.is_none()),
        }
    });
}
