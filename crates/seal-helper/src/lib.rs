//! What the program `my-mail-seal` does: every computation for signed and encrypted mail.
//!
//! It runs without rights (`my-mail-confine`), does one piece of work in its life, and is asked by `my-mail-seal`
//! (`crates/seal`), where the questions and the answers are described. **my-mail itself never links this crate**: a
//! message that breaks a library here breaks a process that has nothing else.
//!
//! | | |
//! | --- | --- |
//! | `Worker` | Takes the one piece of work and gives the answer |
//! | `smime` | S/MIME, with `my-mail-openssl-cms` |
//! | `pgp` | OpenPGP, with Sequoia |
//!
//! Without the feature `program` there is nothing here.
#![allow(clippy::doc_markdown)] // OpenPGP and GnuPG are names of things, not code.
#![cfg(feature = "program")]

mod pgp;
mod smime;

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::panic::Location;

use my_mail_confine::helper::{Input, Output, Serve};
use my_mail_openssl_cms::Memory;
use my_mail_seal::protocol::{Answer, ContentWork, KeyWork, Where, Why, Work};

/// The parts that read what a stranger wrote, for the fuzz target.
#[cfg(feature = "fuzzing")]
pub mod fuzzing {
    use my_mail_confine::Secret;
    use my_mail_seal::facts::{PgpKey, PgpSignature};
    use my_mail_seal::pgp::{Cipher, Fingerprint, SecretKey};
    use my_mail_seal::protocol::{Locked, PgpOwn, Why};

    /// See [`ContentWork::OpenPgp`](my_mail_seal::protocol::ContentWork::OpenPgp).
    #[must_use]
    pub fn open(
        ticket: &Secret,
        signers: &[Vec<u8>],
        readers: Vec<Fingerprint>,
        now: i64,
        message: &[u8],
    ) -> Option<(Vec<u8>, Cipher, Vec<PgpSignature>)> {
        crate::pgp::open(ticket, signers, readers, now, message)
    }

    /// See [`ContentWork::CheckPgp`](my_mail_seal::protocol::ContentWork::CheckPgp).
    ///
    /// # Errors
    /// Any [`Why`].
    pub fn check(
        signatures: &[u8],
        keys: &[Vec<u8>],
        readers: Vec<Fingerprint>,
        now: i64,
        content: &[u8],
    ) -> Result<Vec<PgpSignature>, Why> {
        crate::pgp::check(signatures, keys, readers, now, content)
    }

    /// See [`ContentWork::LookAt`](my_mail_seal::protocol::ContentWork::LookAt).
    #[must_use]
    pub fn look_at(keys: &[Vec<u8>], now: i64) -> Vec<Option<PgpKey>> {
        crate::pgp::look_at(keys, now)
    }

    /// See [`KeyWork::TakePgp`](my_mail_seal::protocol::KeyWork::TakePgp), for a file without a passphrase.
    ///
    /// # Errors
    /// Any [`Why`].
    pub fn take(key: &SecretKey, passphrase: &Secret, now: i64) -> Result<PgpOwn, Why> {
        crate::pgp::take(&Locked::pgp(key, Secret::zeros(0)), passphrase, now)
    }
}

/// What was found out or made: answers, and content that goes before them.
type Done = (Vec<Answer>, Vec<u8>);

/// Does one piece of work, and no second one.
#[derive(Debug)]
pub struct Worker {
    memory: Memory,
    was_used: bool,
}

/// Loads what the libraries read from the disk and need from the system, and sets up memory for keys. **Before the process locks itself in**: it
/// could not any more afterwards.
#[must_use]
pub fn prepare() -> Worker {
    let memory = my_mail_openssl_cms::protect_memory();
    // Key files of old Windows. Where the module for them is missing they are refused, and nothing else is.
    // Sequoia happens to load the same module, but may stop doing so.
    let _ = my_mail_openssl_cms::prepare_old_key_files();
    pgp::prepare();
    // Windows loads its random numbers with the first of them. A failure is told by the work that needs one.
    let _ = has_random_numbers();
    Worker {
        memory,
        was_used: false,
    }
}

/// Whether the system gives random numbers, to OpenSSL and to Sequoia, which asks it anew for each of its own.
fn has_random_numbers() -> bool {
    openssl::rand::rand_bytes(&mut [0]).is_ok() && pgp::has_random_numbers()
}

thread_local! {
    /// Where a library failed last. There is one thread.
    static FAILED: Cell<Option<Where>> = const { Cell::new(None) };
}

/// A library could not do what it always can. Keeps in mind where that was, for the log.
#[track_caller]
fn library() -> Why {
    FAILED.set(Where::of(Location::caller()));
    Why::Library
}

/// The answer to work that could not be done.
fn cannot(why: Why) -> Vec<Answer> {
    if why != Why::Library {
        return vec![Answer::Cannot(why)];
    }
    let place = FAILED.take().map(Answer::Stuck);
    let why = if has_random_numbers() {
        why
    } else {
        Why::Random
    };
    place.into_iter().chain([Answer::Cannot(why)]).collect()
}

impl Serve for Worker {
    type Request = Work;
    type Answer = Answer;

    fn serve(
        &mut self,
        work: Work,
        input: &mut Input<'_>,
        output: &mut Output<'_, Answer>,
    ) -> io::Result<()> {
        // One unlock for each message, and nothing of one message left for the next.
        if std::mem::replace(&mut self.was_used, true) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut content = Vec::new();
        input.read_to_end(&mut content)?;
        let is_locked = self.memory == Memory::Locked;
        let done = match work {
            Work::Keys(work) => with_key(work, &content, is_locked),
            Work::Content(work) => with_content(work, &content),
        };
        let (answers, made) = done.unwrap_or_else(|why| (cannot(why), Vec::new()));
        output.write_all(&made)?;
        answers.iter().try_for_each(|answer| output.answer(answer))
    }
}

fn with_key(work: KeyWork, content: &[u8], is_locked: bool) -> Result<Done, Why> {
    let ticket = |ticket| {
        let ticket = Answer::Ticket { ticket, is_locked };
        (vec![ticket], Vec::new())
    };
    let made = |made| (vec![Answer::Made], made);
    let answer = |answer| (vec![answer], Vec::new());
    let own = |own| answer(Answer::Own(Box::new(own)));
    match work {
        KeyWork::UnlockSmime { own, header } => smime::unlock(&own, &header).map(ticket),
        KeyWork::UnlockPgp { own, part, header } => pgp::unlock(&own, &part, &header).map(ticket),
        KeyWork::SignSmime {
            own,
            certificate,
            above,
            digest,
        } => smime::sign(&own, &certificate, &above, digest, content).map(made),
        KeyWork::SignPgp { own, now } => pgp::sign(&own, now, content).map(made),
        KeyWork::LookAtOwn { own, now } => {
            let (key, missing, public) = pgp::look_at_own(&own, now)?;
            Ok((vec![Answer::OwnKey { key, missing }], public))
        }
        KeyWork::MakePgp {
            name,
            address,
            passphrase,
            now,
            until,
        } => pgp::make(&name, &address, &passphrase, now, until).map(own),
        KeyWork::TakePgp {
            own: key,
            passphrase,
            now,
        } => pgp::take(&key, &passphrase, now).map(own),
        KeyWork::ChangePgp {
            own: key,
            change,
            now,
        } => pgp::change(&key, &change, now).map(own),
        KeyWork::TakeSmime { file, passphrase } => smime::take(&file, &passphrase).map(answer),
        KeyWork::WriteSmime {
            own,
            certificate,
            above,
            passphrase,
        } => smime::write(&own, &certificate, &above, &passphrase).map(made),
        KeyWork::ChangeSmime {
            own,
            certificate,
            passphrase,
        } => smime::change(&own, certificate, &passphrase).map(answer),
        KeyWork::TrySmime { own, certificate } => {
            smime::fits(&own, &certificate).map(|()| answer(Answer::Fits))
        }
    }
}

fn with_content(work: ContentWork, content: &[u8]) -> Result<Done, Why> {
    let failed = || (vec![Answer::Failed], Vec::new());
    match work {
        ContentWork::OpenSmime { ticket, header } => Ok(smime::open(&ticket, &header, content)
            .map_or_else(failed, |text| (vec![Answer::Opened], text))),
        ContentWork::OpenPgp {
            ticket,
            keys,
            readers,
            now,
        } => Ok(pgp::open(&ticket, &keys, readers, now, content)
            .map_or_else(failed, |(text, cipher, signatures)| {
                (vec![Answer::OpenedPgp { cipher, signatures }], text)
            })),
        ContentWork::CheckSmime { signature, known } => {
            smime::check(&signature, Some(content), &known)
        }
        ContentWork::CheckSmimeWhole { known } => smime::check(content, None, &known),
        ContentWork::CheckPgp {
            signatures,
            keys,
            readers,
            now,
        } => {
            let checked = pgp::check(&signatures, &keys, readers, now, content)?;
            Ok((vec![Answer::Pgp(checked)], Vec::new()))
        }
        ContentWork::SealSmime {
            readers,
            cipher,
            now,
        } => {
            let made = smime::seal(&readers, cipher, now, content)?;
            Ok((vec![Answer::Made], made))
        }
        ContentWork::SealPgp {
            signature,
            readers,
            now,
        } => {
            let made = pgp::seal(signature.as_deref(), &readers, now, content)?;
            Ok((vec![Answer::Made], made))
        }
        ContentWork::Judge(certificates) => {
            let facts = smime::judge(&certificates)?;
            Ok((vec![Answer::Judged(facts)], Vec::new()))
        }
        ContentWork::Clean { key } => {
            let places = pgp::counts(&key)?;
            Ok((vec![Answer::Counts(places)], Vec::new()))
        }
        ContentWork::LookAt { keys, now } => {
            let looked = pgp::look_at(&keys, now).into_iter();
            Ok((looked.map(Answer::Key).collect(), Vec::new()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_library_failed_is_said_once_and_only_then() {
        let [Answer::Cannot(Why::Key)] = cannot(Why::Key)[..] else {
            panic!("more than one word");
        };
        let why = library();
        let [Answer::Stuck(place), Answer::Cannot(Why::Library)] = cannot(why)[..] else {
            panic!("no place");
        };
        assert_eq!(place.file(), Some("crates/seal-helper/src/lib.rs"));
        let [Answer::Cannot(Why::Library)] = cannot(Why::Library)[..] else {
            panic!("an old place");
        };
    }
}
