//! The commands, as bytes.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use secrecy::zeroize::Zeroizing;

use crate::content::MessageFacts;
use crate::envelope::Path;

/// The longest command line with its CRLF (RFC 5321, 4.5.3.1.4). A longer sign-in goes in two steps.
const MAX_COMMAND: usize = 512;

/// The greeting. An address that every computer has stands for ours, so that neither its name nor
/// its address in the local network is told.
pub(crate) const HELLO: &[u8] = b"EHLO [127.0.0.1]\r\n";
pub(crate) const STARTTLS: &[u8] = b"STARTTLS\r\n";
pub(crate) const DATA: &[u8] = b"DATA\r\n";
pub(crate) const RESET: &[u8] = b"RSET\r\n";
pub(crate) const QUIT: &[u8] = b"QUIT\r\n";

/// `MAIL FROM`. The size is declared only to a server that announced `SIZE`.
pub(crate) fn sender(from: &Path, facts: MessageFacts, declares_size: bool) -> Vec<u8> {
    let mut line = format!("MAIL FROM:<{}>", from.written);
    if declares_size {
        line.push_str(" SIZE=");
        line.push_str(&facts.len.to_string());
    }
    if facts.is_8bit {
        line.push_str(" BODY=8BITMIME");
    }
    if facts.is_international {
        line.push_str(" SMTPUTF8");
    }
    line.push_str("\r\n");
    line.into_bytes()
}

/// `RCPT TO`.
pub(crate) fn recipient(to: &Path) -> Vec<u8> {
    format!("RCPT TO:<{}>\r\n", to.written).into_bytes()
}

/// `AUTH` with what the client says first, and whether that is in it. It is left out when it does
/// not fit into the line (RFC 4954, 4: then it answers the server's empty question).
pub(crate) fn sign_in(mechanism: &str, initial: Option<&[u8]>) -> (Zeroizing<Vec<u8>>, bool) {
    if let Some(initial) = initial {
        let encoded = match initial {
            // An empty first word is written as `=`, to tell it from none.
            [] => Zeroizing::new(b"=\r\n".to_vec()),
            initial => sign_in_answer(initial),
        };
        let line = Zeroizing::new([b"AUTH ", mechanism.as_bytes(), b" ", &encoded].concat());
        if line.len() <= MAX_COMMAND {
            return (line, true);
        }
    }
    let line = [b"AUTH ", mechanism.as_bytes(), b"\r\n"].concat();
    (Zeroizing::new(line), false)
}

/// An answer inside the sign-in.
pub(crate) fn sign_in_answer(answer: &[u8]) -> Zeroizing<Vec<u8>> {
    let encoded = Zeroizing::new(BASE64.encode(answer));
    Zeroizing::new([encoded.as_bytes(), b"\r\n"].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope::Envelope;

    const FACTS: MessageFacts = MessageFacts {
        len: 1234,
        is_8bit: false,
        is_international: false,
    };

    #[test]
    fn the_envelope_is_written_with_what_the_message_needs() {
        let from = "josé@example.org".parse().unwrap();
        let to = "\"a>b\"@example.org".parse().unwrap();
        let envelope = Envelope::new(&from, [&to]).unwrap();
        assert_eq!(
            sender(&envelope.from, FACTS, false),
            "MAIL FROM:<josé@example.org>\r\n".as_bytes()
        );
        let facts = MessageFacts {
            is_8bit: true,
            is_international: true,
            ..FACTS
        };
        assert_eq!(
            sender(&envelope.from, facts, true),
            "MAIL FROM:<josé@example.org> SIZE=1234 BODY=8BITMIME SMTPUTF8\r\n".as_bytes()
        );
        assert_eq!(
            recipient(&envelope.to[0]),
            b"RCPT TO:<\"a>b\"@example.org>\r\n"
        );
    }

    #[test]
    fn a_sign_in_that_does_not_fit_goes_in_two_steps() {
        let (line, complete) = sign_in("PLAIN", Some(b"\0a\0b"));
        assert_eq!(&line[..], b"AUTH PLAIN AGEAYg==\r\n");
        assert!(complete);
        assert_eq!(&sign_in("X", Some(b"")).0[..], b"AUTH X =\r\n");
        assert_eq!(&sign_in("LOGIN", None).0[..], b"AUTH LOGIN\r\n");

        // `AUTH X `, the base64 and CRLF: 375 bytes become 500.
        let (line, complete) = sign_in("X", Some(&[1; 375]));
        assert_eq!((line.len(), complete), (509, true));
        let (line, complete) = sign_in("X", Some(&[1; 376]));
        assert_eq!((&line[..], complete), (&b"AUTH X\r\n"[..], false));
        assert_eq!(&sign_in_answer(b"")[..], b"\r\n");
    }
}
