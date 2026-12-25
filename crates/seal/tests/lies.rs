//! A helper that a message has taken over can say anything. my-mail believes none of it that cannot be.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use my_mail_cms_envelope::{Cipher, Digest};
use my_mail_confine::Secret;
use my_mail_seal::facts::{Validity, Withdrawal};
use my_mail_seal::own::{OwnKey, Stored};
use my_mail_seal::pgp::{Fingerprint, Message, Pick, PublicKeys, SecretKey, Signatures, Subkey};
use my_mail_seal::protocol::{Certificates, Locked, SmimeReader, Unfit, Why, Withdraw};
use my_mail_seal::{Error, OwnPgp, OwnSmime, Seals, Signers};

#[path = "../../cms-envelope/tests/common/mod.rs"]
mod envelopes;
use envelopes::MARA;

fn seals() -> Seals {
    Seals::at(env!("CARGO_BIN_EXE_seal-test-liar"))
}

fn own(lie: char) -> Locked {
    Locked {
        key: b"key"[..].into(),
        passphrase: lie.to_string().into(),
    }
}

fn keys() -> PublicKeys {
    reader()
}

/// Runs a test that may not take longer than this, whatever hangs.
fn within(seconds: u64, test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(seconds), test).await })
        .unwrap();
}

/// A message whose last byte says which lie the second helper tells.
fn message(lie: char) -> Message {
    let point = [&[25][..], &[5; 32], &[41, 9], &[6; 40]].concat();
    let entry = [&[3][..], &[1; 8], &point].concat();
    let mut out = vec![0xc1, u8::try_from(entry.len()).unwrap()];
    out.extend(entry);
    out.extend([0xd2, 61, 1]);
    out.extend([0; 59]);
    out.push(lie as u8);
    Message::read(&out).unwrap()
}

async fn open(unlock: char, content: char) -> Result<Vec<u8>, Error> {
    let message = message(content);
    let part = Subkey {
        name: Fingerprint::V4([1; 20]),
        algorithm: 25,
    };
    let Pick::Ours { header, .. } = message.pick(&[part]).unwrap() else {
        unreachable!()
    };
    let signers = Signers {
        keys: keys(),
        readers: vec![],
    };
    let now = SystemTime::now();
    let seals = seals();
    let opened = seals.open_pgp(&message, header, own(unlock), part.name, &signers, now);
    opened.await.map(|opened| {
        assert_eq!(opened.signatures[0].addresses, ["mara@example.org"]);
        opened.content
    })
}

#[test]
fn a_message_is_opened_only_by_the_one_right_answer() {
    within(60, async {
        assert_eq!(open('r', 'c').await.unwrap(), b"text");
        // The first helper: nothing, two tickets, one too long, one for the other kind of mail, other answers, a panic.
        for lie in ['a', 'o', 'p', 's', 'b', 'q', 'g', 'm', 'Z'] {
            assert!(
                matches!(open(lie, 'c').await, Err(Error::Failed(_))),
                "{lie}"
            );
        }
        // The second one.
        for lie in ['a', 'b', 'd', 'e', 'f', 'g', 'h', 'i', 'q', 'r', 'Z'] {
            assert!(
                matches!(open('r', lie).await, Err(Error::Failed(_))),
                "{lie}"
            );
        }
    });
}

#[test]
fn nothing_else_is_believed_either() {
    within(60, async {
        let (seals, now) = (seals(), SystemTime::now());
        let nonsense = |error: Error| matches!(error, Error::Nonsense);
        let signatures = Signatures::read(&[0xc2, 2, 4, 0]).unwrap();
        let signers = Signers {
            keys: keys(),
            readers: vec![],
        };
        for lie in ["a", "c", "h", "j", "k"] {
            let found = seals
                .check_pgp(&signatures, lie.as_bytes(), &signers, now)
                .await;
            assert!(nonsense(found.unwrap_err()), "{lie}");
        }
        assert!(
            seals
                .check_pgp(&signatures, b"i", &signers, now)
                .await
                .is_ok()
        );
        for lie in ["a", "i", "k", "l"] {
            let found = seals.check_smime(b"x", Some(lie.as_bytes()), vec![]).await;
            assert!(nonsense(found.unwrap_err()), "{lie}");
        }
        // Too long for a signature, not text, and nothing made at all.
        for lie in ["a", "c", "h"] {
            let made = seals.sign_pgp(lie.as_bytes(), own('a'), now).await;
            assert!(nonsense(made.unwrap_err()), "{lie}");
            let made = seals.sign_smime(lie.as_bytes(), own('a'), vec![], vec![], Digest::Sha256);
            assert!(nonsense(made.await.unwrap_err()), "{lie}");
        }
        // What signed gave no signature: nothing is encrypted then.
        let to = reader();
        let made = seals.seal_pgp(b"c", Some(own('a')), &to, back('r'), now);
        assert!(nonsense(made.await.unwrap_err()));
        let made = seal_smime(b"g", 's').await;
        assert!(matches!(made, Err(Error::Cannot(Why::Library))));
        // A panic is said where it does not tell a stranger anything. Its words are not.
        let broken = seal_smime(b"Z", 's').await;
        let Err(Error::Broken(why)) = broken else {
            unreachable!()
        };
        assert!(!why.to_string().contains("secret"));
    });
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
#[test]
fn one_piece_of_work_writes_one_line_into_the_log() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    within(60, async {
        for (lie, said) in [
            (b"g", "at=Some((\"crates/seal-helper/src/"),
            (b"G", "at=None"),
        ] {
            let made = seal_smime(lie, 's').await;
            assert!(matches!(made, Err(Error::Cannot(Why::Library))));
            let written = std::mem::take(&mut *log.0.lock().unwrap());
            let written = String::from_utf8(written).unwrap();
            assert_eq!(written.matches("a library failed").count(), 1, "{written}");
            assert!(written.contains(said), "{written}");
        }
    });
}

/// A key with one part, and nothing in it that anybody could compute with.
fn reader() -> PublicKeys {
    PublicKeys::read(&[0xc6, 6, 4, 0, 0, 0, 0, 25]).unwrap()
}

/// Its name, as `sha1sum` gives it for `99 00 06 04 00 00 00 00 19`.
const READER: [u8; 20] = [
    0xb3, 0x18, 0xca, 0x07, 0xe7, 0x28, 0xfc, 0x55, 0x6e, 0x18, 0xb7, 0xb4, 0xfa, 0xd4, 0x57, 0xc5,
    0xce, 0xff, 0xf5, 0x11,
];

fn back(lie: char) -> OwnPgp {
    let part = Subkey {
        name: Fingerprint::V4(READER),
        algorithm: 25,
    };
    OwnPgp {
        own: own(lie),
        parts: vec![part],
    }
}

/// A message for whoever has this name. The last byte says what the helper that opens it does.
fn made(to: &[u8], lie: char) -> Vec<u8> {
    let entry = [&[3][..], to, &[25], &[5; 32], &[41, 9], &[6; 40]].concat();
    let head = |tag, length: usize| [tag, 0xff, 0, 0, 0, u8::try_from(length).unwrap()];
    let sealed = [&[1][..], &[0; 59], &[lie as u8]].concat();
    let parts = [
        &head(0xc1, entry.len())[..],
        &entry,
        &head(0xd2, sealed.len()),
        &sealed,
    ];
    parts.concat()
}

async fn seal_smime(content: &[u8], lie: char) -> Result<Vec<u8>, Error> {
    let certificate = MARA.certificate();
    let readers = vec![SmimeReader {
        certificate: certificate.clone(),
        oaep: false,
    }];
    let back = OwnSmime {
        own: own(lie),
        certificate,
    };
    let now = SystemTime::now();
    let cipher = Cipher::Aes256Cbc;
    seals()
        .seal_smime(content, readers, cipher, back, now)
        .await
}

#[test]
fn what_was_not_encrypted_as_asked_never_leaves() {
    within(60, async {
        let (seals, now) = (seals(), SystemTime::now());
        let nonsense = |made| matches!(made, Err(Error::Nonsense));
        let seal = async |content: &[u8], lie| {
            let to = reader();
            seals.seal_pgp(content, None, &to, back(lie), now).await
        };
        // Two megabytes of nothing, and the text as it is.
        assert!(nonsense(seal(b"h", 'r').await) && nonsense(seal(b"y", 'r').await));
        assert!(nonsense(seal_smime(b"y", 's').await));
        let give = |message: Vec<u8>| [&b"x"[..], &message].concat();
        let ours = |lie| give(made(&READER[12..], lie));
        // For somebody else, and with the text behind it.
        assert!(nonsense(seal(&give(made(&[1; 8], 'c')), 'r').await));
        let with_text = [&ours('c')[..], &[0xcb, 4], b"text"].concat();
        assert!(nonsense(seal(&with_text, 'r').await));
        // From here on it looks right, so it is opened again: the first shows that, by the passphrase.
        let read_back = seal(&ours('c'), 'K').await;
        assert!(matches!(read_back, Err(Error::Cannot(Why::Key))));
        let content = b"e and so many more bytes";
        let read_back = seal_smime(content, 'K').await;
        assert!(matches!(read_back, Err(Error::Cannot(Why::Key))));
        // It opens as something else, with a signature nobody made, or not at all.
        for lie in ['1', '2', 'q'] {
            assert!(nonsense(seal(&ours(lie), 'r').await), "{lie}");
        }
        // And this is the one that is right.
        let good = seal(&ours('0'), 'r').await.unwrap();
        assert!(good.starts_with(b"-----BEGIN PGP MESSAGE-----"));
        assert!(nonsense(seal_smime(content, 's').await));
        // Whoever does not write to himself too could not look.
        let nobody = OwnPgp {
            own: own('r'),
            parts: vec![],
        };
        let made = seals.seal_pgp(b"y", None, &reader(), nobody, now).await;
        assert!(matches!(made, Err(Error::Cannot(Why::Unusable))));
        let unknown = PublicKeys::read(&[0xc6, 1, 1]).unwrap();
        let made = seals.seal_pgp(b"y", None, &unknown, back('r'), now).await;
        let why = Why::Reader {
            at: 0,
            why: Unfit::Damaged,
        };
        assert!(matches!(made, Err(Error::Cannot(found)) if found == why));
    });
}

#[test]
fn nobody_is_asked_about_a_certificate_for_a_lie() {
    within(60, async {
        let (seals, now) = (seals(), 1);
        let judge = async |lie: char| {
            let certificates = Certificates {
                certificate: lie.to_string().into(),
                others: vec![],
                roots: vec![],
                lists: vec![],
                answers: vec![],
                at: now,
                now,
                signs: true,
            };
            seals.judge(certificates).await
        };
        let nobody = judge('t').await.unwrap();
        assert_eq!(nobody.places.len(), 0);
        assert_eq!(nobody.withdrawal, Withdrawal::NotChecked);
        let good = judge('u').await.unwrap();
        assert_eq!((good.places.len(), good.validity), (8, Validity::Ended));
        for place in good.places {
            assert_eq!(place.lists, ["http://example.org/list"]);
            assert_eq!(place.ask, None);
        }
        for lie in ['a', 'h', 'v', 'w'] {
            assert!(matches!(judge(lie).await, Err(Error::Nonsense)), "{lie}");
        }
    });
}

#[test]
fn a_key_is_looked_at_with_care() {
    within(60, async {
        let seals = seals();
        let look = async |lie: char| {
            let now = UNIX_EPOCH + Duration::from_secs(u64::from(lie));
            seals.look_at(&keys(), now).await
        };
        let found = look('m').await.unwrap();
        assert_eq!(found[0].as_ref().unwrap().names, ["Mara"]);
        // One answer for each key, and the name is that of this one.
        for lie in ['a', 'n', 'i', 'P'] {
            assert!(matches!(look(lie).await, Err(Error::Nonsense)), "{lie}");
        }
        let now = SystemTime::now();
        assert!(seals.look_at_own(own('0'), now).await.is_ok());
        // Nothing, two answers, what is said of others' keys, and a private key given as the public one.
        for lie in ['a', 'n', 'm', 'M', '<', '=', '>', '@', 'G'] {
            let found = seals.look_at_own(own(lie), now).await;
            assert!(matches!(found, Err(Error::Nonsense)), "{lie}");
        }
    });
}

#[test]
fn what_is_too_large_is_not_even_asked() {
    within(60, async {
        let content = vec![0; my_mail_seal::MESSAGE + 5000];
        let made = seals()
            .seal_pgp(&content, None, &reader(), back('r'), SystemTime::now())
            .await;
        assert!(matches!(made, Err(Error::TooLarge)));
    });
}

fn secret_key() -> SecretKey {
    let packet = [0xc5, 8, 4, 0, 0, 0, 0, 27, 1, 0];
    SecretKey::read(&packet).unwrap().remove(0)
}

/// A key that does not open, or is not what was asked for, may never take the place of the old one.
#[test]
fn a_new_key_is_tried_before_it_is_believed() {
    within(60, async {
        let (seals, secret) = (seals(), secret_key());
        let public = PublicKeys::read(&[0xc6, 8, 4, 0, 0, 0, 0, 27, 1, 0]).unwrap();
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        let words = |lie: char| Secret::from(format!("{lie} and more words"));
        let new = async |lie: char| {
            let words = words(lie);
            let made = seals.make_pgp("", "mara@example.org", &words, at(2000), at(1000));
            made.await
        };
        assert_eq!(new('0').await.unwrap().public, public);
        for lie in "123456789:;<=>?@ABCDEFG".chars() {
            // The one with another public half is a new key as good as any.
            let is_good = lie == '9';
            let made = new(lie).await;
            assert_eq!(made.is_ok(), is_good, "{lie}");
            assert!(is_good || matches!(made, Err(Error::Nonsense)), "{lie}");
        }

        let nonsense = |made: Result<OwnKey, Error>| matches!(made, Err(Error::Nonsense));
        for lie in "0149:;AF".chars() {
            let words = words(lie);
            let own = Stored {
                secret: &secret,
                public: &public,
                missing: &[],
                passphrase: &words,
            };
            let renewed = seals.renew_pgp(own, at(2000), at(1000)).await;
            assert_eq!(nonsense(renewed), !"0:;".contains(lie), "{lie}");
            let withdrawn = seals.withdraw_pgp(own, Withdraw::Unused, at(1000)).await;
            assert_eq!(nonsense(withdrawn), lie != ':', "{lie}");
            // Who may have it now is not told as "no longer used".
            let withdrawn = seals.withdraw_pgp(own, Withdraw::Unsafe, at(1000)).await;
            assert!(nonsense(withdrawn), "{lie}");
            let locked = seals.lock_pgp(own, &words, at(1000)).await;
            assert_eq!(nonsense(locked), !"04:;".contains(lie), "{lie}");
            let backup = seals.back_up_pgp(own, &words, at(1000)).await;
            assert_eq!(backup.is_ok(), "04:;".contains(lie), "{lie}");
        }
    });
}

#[test]
fn keys_for_smime_are_tried_too() {
    within(60, async {
        let seals = seals();
        let take = async |lie: char| {
            let words = format!("{lie} and more words").into();
            seals.take_smime(b"0", &words, &words).await
        };
        let certificate = MARA.certificate();
        let lock = async |lie: char| {
            let words = format!("{lie} and more words").into();
            seals.lock_smime(own(lie), &certificate, &words).await
        };
        assert_eq!(take('0').await.unwrap().keys.len(), 1);
        assert_eq!(take('K').await.unwrap().keys.len(), 2);
        assert_eq!(take('L').await.unwrap().left_out.len(), 1);
        assert!(lock('0').await.is_ok());
        for lie in "ABCDEFGHIJN".chars() {
            assert!(matches!(take(lie).await, Err(Error::Nonsense)), "{lie}");
        }
        for lie in "ABCDEFGHIJKLMN".chars() {
            assert!(matches!(lock(lie).await, Err(Error::Nonsense)), "{lie}");
        }
        let fits = async |lie: char| seals.try_smime(own(lie), &certificate).await;
        assert!(fits('0').await.is_ok());
        assert!(matches!(fits('A').await, Err(Error::Cannot(Why::Key))));
        for lie in ['B', 'C'] {
            assert!(matches!(fits(lie).await, Err(Error::Nonsense)), "{lie}");
        }
    });
}
