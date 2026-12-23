//! A helper without rights that takes keys out of messages, or opens them, and does one thing in its life.
#![allow(clippy::unwrap_used)]

use std::io::{self, Read, Write};
use std::process::ExitCode;

use my_mail_confine::Secret;
use my_mail_confine::helper::{Input, Output, Serve, run};
use my_mail_openssl_cms::{Memory, PrivateKey, Ticket, open, protect_memory};
use zeroize::Zeroizing;

mod words;
use words::{Do, Say};

struct Helper {
    memory: Memory,
    was_used: bool,
}

impl Serve for Helper {
    type Request = Do;
    type Answer = Say;

    fn serve(
        &mut self,
        request: Do,
        input: &mut Input<'_>,
        output: &mut Output<'_, Say>,
    ) -> io::Result<()> {
        if std::mem::replace(&mut self.was_used, true) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let answer = match request {
            Do::Unlock {
                key,
                passphrase,
                header,
            } => PrivateKey::read(&key, &passphrase)
                .and_then(|key| key.unlock(&header))
                .map_or(Say::Failed, |ticket| {
                    let ticket = Secret::from(&ticket.as_bytes()[..]);
                    Say::Ticket {
                        locked: (self.memory == Memory::Locked, ticket.is_locked()),
                        ticket,
                    }
                }),
            Do::Open { ticket, header } => {
                let mut content = Vec::new();
                input.read_to_end(&mut content)?;
                let ticket = Zeroizing::new(<[u8; Ticket::LENGTH]>::try_from(&ticket[..]).unwrap());
                match open(&header, &Ticket::from(&*ticket), &content) {
                    Ok(text) => {
                        output.write_all(&text)?;
                        Say::Opened
                    }
                    Err(_) => Say::Failed,
                }
            }
        };
        output.answer(&answer)
    }
}

fn main() -> ExitCode {
    // Before the lock: a system's OpenSSL reads its settings from the disk now.
    let memory = protect_memory();
    run(|_| Helper {
        memory,
        was_used: false,
    })
}
