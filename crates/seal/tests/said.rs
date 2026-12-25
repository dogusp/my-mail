//! What the log says when a library fails.
//!
//! **One test alone**, in a program of its own: whether a line is written at all is settled for the whole program when it is come
//! across first, and that can be in a test beside it that listens to nothing.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use my_mail_cms_envelope::Cipher;
use my_mail_seal::protocol::{Locked, SmimeReader, Why};
use my_mail_seal::{Error, OwnSmime, Seals};

#[path = "../../cms-envelope/tests/common/mod.rs"]
mod envelopes;
use envelopes::MARA;

/// Encrypts with a helper that tells the lie which `content` names.
async fn seal(content: &[u8]) -> Result<Vec<u8>, Error> {
    let certificate = MARA.certificate();
    let reader = SmimeReader {
        certificate: certificate.clone(),
        oaep: false,
    };
    let back = OwnSmime {
        own: Locked {
            key: b"key"[..].into(),
            passphrase: "s".to_owned().into(),
        },
        certificate,
    };
    let seals = Seals::at(env!("CARGO_BIN_EXE_seal-test-liar"));
    seals
        .seal_smime(
            content,
            vec![reader],
            Cipher::Aes256Cbc,
            back,
            SystemTime::now(),
        )
        .await
}

/// What is written into the log.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The helper says where a library failed. One that was taken over says it as often as it likes, and with any numbers.
#[tokio::test]
async fn one_piece_of_work_writes_one_line_into_the_log() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let work = async {
        for (lie, said) in [
            (b"g", "at=Some((\"crates/seal-helper/src/"),
            (b"G", "at=None"),
        ] {
            let made = seal(lie).await;
            assert!(matches!(made, Err(Error::Cannot(Why::Library))));
            let written = std::mem::take(&mut *log.0.lock().unwrap());
            let written = String::from_utf8(written).unwrap();
            assert_eq!(written.matches("a library failed").count(), 1, "{written}");
            assert!(written.contains(said), "{written}");
        }
    };
    tokio::time::timeout(Duration::from_mins(1), work)
        .await
        .unwrap();
}
