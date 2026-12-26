//! What my-mail asks the helper, and what it answers.
//!
//! There are two kinds of work, for two processes, and **none has a private key and something that came by mail**.
//! [`KeyWork`] has the private key; the one thing from a stranger it ever gets is the entry of a message, made of
//! values that were read in safe Rust. [`ContentWork`] has what came by mail, and nothing in it can hold a private
//! key. A helper does one piece of work in its life. Other people's keys and certificates count as what came by mail.

use std::panic::Location;

use my_mail_cms_envelope::{Cipher as SmimeCipher, ContentHeader, Digest, KeyHeader};
use my_mail_confine::Secret;
use serde::{Deserialize, Serialize};

use crate::facts::{ChainFacts, PgpKey, PgpSignature, SmimeSignature};
use crate::passphrase::Easy;
use crate::pgp;

/// The length of every ticket for S/MIME.
pub const SMIME_TICKET: usize = 72;
/// The length of every ticket for OpenPGP: the number of the cipher, and room for the longest key.
pub const PGP_TICKET: usize = 33;

/// A private key under its passphrase.
#[derive(Debug, Serialize, Deserialize)]
pub struct Locked {
    /// PKCS #8 for S/MIME, packets for OpenPGP.
    pub key: Secret,
    /// Its passphrase.
    pub passphrase: Secret,
}

/// Work of either kind.
#[derive(Debug, Serialize, Deserialize)]
pub enum Work {
    /// With a private key.
    Keys(KeyWork),
    /// With what came by mail.
    Content(ContentWork),
}

/// Work with a private key.
#[derive(Debug, Serialize, Deserialize)]
pub enum KeyWork {
    /// The key of one message, out of its one entry. The answer is an [`Answer::Ticket`].
    UnlockSmime {
        /// Whose.
        own: Locked,
        /// The entry.
        header: KeyHeader,
    },
    /// The same for OpenPGP.
    UnlockPgp {
        /// Whose.
        own: Locked,
        /// Which part of the key.
        part: pgp::Fingerprint,
        /// The entry.
        header: pgp::KeyHeader,
    },
    /// A signature of S/MIME (DER) over the content that follows. Only what we wrote.
    SignSmime {
        /// Whose.
        own: Locked,
        /// The certificate of the key (DER).
        certificate: Vec<u8>,
        /// Those above it.
        above: Vec<Vec<u8>>,
        /// The hash.
        digest: Digest,
    },
    /// A signature of OpenPGP, as text, over the content that follows. Only what we wrote.
    SignPgp {
        /// Whose.
        own: Locked,
        /// The time now, in seconds since 1970.
        now: i64,
    },
    /// Looks at one of our own keys, tries the passphrase, and gives the public key as content. The answer is an
    /// [`Answer::OwnKey`].
    LookAtOwn {
        /// Whose.
        own: Locked,
        /// The time now.
        now: i64,
    },
    /// Makes a key of OpenPGP for one person. The answer is an [`Answer::Own`].
    MakePgp {
        /// Their name, which can be empty.
        name: String,
        /// Their address.
        address: String,
        /// The passphrase the key gets.
        passphrase: Secret,
        /// The time now.
        now: i64,
        /// When it ends.
        until: i64,
    },
    /// Takes one key of OpenPGP out of a file, and gives it our passphrase. **Whoever wrote the file may be anybody**, so
    /// nothing else that is secret is there. The answer is an [`Answer::Own`].
    TakePgp {
        /// The key, with the passphrase of the file, which is empty if it has none.
        own: Locked,
        /// The passphrase it gets.
        passphrase: Secret,
        /// The time now.
        now: i64,
    },
    /// Changes a key of our own. The answer is an [`Answer::Own`].
    ChangePgp {
        /// Which.
        own: Locked,
        /// What.
        change: PgpChange,
        /// The time now.
        now: i64,
    },
    /// Takes the keys for S/MIME out of a file (PKCS #12), as [`TakePgp`](Self::TakePgp) does. The answer is an
    /// [`Answer::OwnSmime`].
    TakeSmime {
        /// The file, with its passphrase.
        file: Locked,
        /// The passphrase the keys get.
        passphrase: Secret,
    },
    /// Writes such a file with one key, as a backup.
    WriteSmime {
        /// Whose.
        own: Locked,
        /// The certificate of the key (DER).
        certificate: Vec<u8>,
        /// Those above it.
        above: Vec<Vec<u8>>,
        /// The passphrase of the file.
        passphrase: Secret,
    },
    /// Gives a key for S/MIME another passphrase. The answer is an [`Answer::OwnSmime`] with this key alone.
    ChangeSmime {
        /// Whose.
        own: Locked,
        /// The certificate of the key (DER).
        certificate: Vec<u8>,
        /// Its new passphrase.
        passphrase: Secret,
    },
    /// Whether a key for S/MIME opens and is that of the certificate. The answer is [`Answer::Fits`].
    TrySmime {
        /// Whose.
        own: Locked,
        /// The certificate (DER).
        certificate: Vec<u8>,
    },
}

/// A change to a key of OpenPGP of our own.
#[derive(Debug, Serialize, Deserialize)]
pub enum PgpChange {
    /// Another passphrase.
    Passphrase {
        /// Which.
        passphrase: Secret,
        /// For a file that other programs are to read. Otherwise it is protected in a way only new programs know.
        is_for_others: bool,
    },
    /// Another end, in seconds since 1970.
    Until(i64),
    /// It is taken back, for good.
    Withdraw(Withdraw),
}

/// Why our own key is taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Withdraw {
    /// Somebody else may have it. Then nothing it ever signed counts.
    Unsafe,
    /// There is a new one.
    Replaced,
    /// It is no longer used.
    Unused,
}

/// Work with what came by mail, or with public things only. Nothing here can hold a private key.
#[derive(Debug, Serialize, Deserialize)]
pub enum ContentWork {
    /// Opens the encrypted content that follows.
    OpenSmime {
        /// Its key.
        ticket: Secret,
        /// How it is encrypted.
        header: ContentHeader,
    },
    /// Opens the message that follows, written anew by [`pgp::Message::for_content`].
    OpenPgp {
        /// Its key.
        ticket: Secret,
        /// The public keys that may have signed it.
        keys: Vec<Vec<u8>>,
        /// Our own keys: a signature may say who it is for.
        readers: Vec<pgp::Fingerprint>,
        /// The time now.
        now: i64,
    },
    /// Checks a signature that stands beside the content that follows.
    CheckSmime {
        /// The signature (CMS).
        signature: Vec<u8>,
        /// Certificates that may be missing in it.
        known: Vec<Vec<u8>>,
    },
    /// Checks the signed message that follows, and gives what was signed.
    CheckSmimeWhole {
        /// Certificates that may be missing in it.
        known: Vec<Vec<u8>>,
    },
    /// Checks signatures that stand beside the content that follows.
    CheckPgp {
        /// What [`pgp::Signatures`] wrote.
        signatures: Vec<u8>,
        /// The public keys that may have made them.
        keys: Vec<Vec<u8>>,
        /// Our own keys: a signature may say who it is for.
        readers: Vec<pgp::Fingerprint>,
        /// The time now.
        now: i64,
    },
    /// Encrypts the content that follows: CMS.
    SealSmime {
        /// For whom.
        readers: Vec<SmimeReader>,
        /// How.
        cipher: SmimeCipher,
        /// The time now.
        now: i64,
    },
    /// Encrypts the content that follows, as text, with OpenPGP. If it is signed, that was a step before: whole keys of
    /// others are never read where a private key is.
    SealPgp {
        /// Our signature of the content, one packet as [`pgp::Signatures`] wrote it.
        signature: Option<Vec<u8>>,
        /// For whom: whole public keys.
        readers: Vec<Vec<u8>>,
        /// The time now.
        now: i64,
    },
    /// Judges a certificate by those above it.
    Judge(Certificates),
    /// Finds out which signatures on a public key count for it: its own, and those of whoever it named to take it back.
    Clean {
        /// The whole public key.
        key: Vec<u8>,
    },
    /// Looks at public keys.
    LookAt {
        /// Whole public keys.
        keys: Vec<Vec<u8>>,
        /// The time now.
        now: i64,
    },
}

/// A certificate that is to be judged, and all that is known. The helper looks nothing up, and could not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificates {
    /// The certificate (DER).
    pub certificate: Vec<u8>,
    /// Those that may stand above it. They are not trusted for being here.
    pub others: Vec<Vec<u8>>,
    /// Who is trusted for mail.
    pub roots: Vec<Vec<u8>>,
    /// Lists of certificates that were taken back (CRL).
    pub lists: Vec<Vec<u8>>,
    /// Answers about single certificates (OCSP).
    pub answers: Vec<Vec<u8>>,
    /// When it was used, in seconds since 1970.
    pub at: i64,
    /// The time now.
    pub now: i64,
    /// Whether it signed; otherwise mail is to be encrypted for it.
    pub signs: bool,
}

/// Somebody a message of S/MIME is encrypted for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmimeReader {
    /// His certificate (DER).
    pub certificate: Vec<u8>,
    /// Whether he has said that he can read a key encrypted with OAEP.
    pub oaep: bool,
}

/// What the helper answers. What it made or opened comes as content before it.
#[derive(Debug, Serialize, Deserialize)]
pub enum Answer {
    /// To every work that unlocks, **whether the entry fitted or not**. Only a wrong passphrase is told, as
    /// [`Why::Key`]: that depends on nothing a stranger wrote.
    Ticket {
        /// The key of the message, or what looks like one: always [`SMIME_TICKET`] or [`PGP_TICKET`] bytes.
        ticket: Secret,
        /// Whether the library's memory for keys is kept out of the swap space.
        is_locked: bool,
    },
    /// The message was opened, and its content is what came before.
    Opened,
    /// The same for OpenPGP.
    OpenedPgp {
        /// The cipher.
        cipher: pgp::Cipher,
        /// Everybody who signed inside.
        signatures: Vec<PgpSignature>,
    },
    /// It was not opened. **There is no more to say, and that is on purpose.**
    Failed,
    /// Signatures of S/MIME were looked at.
    Smime {
        /// Each.
        signatures: Vec<SmimeSignature>,
        /// Every certificate in the message.
        certificates: Vec<Vec<u8>>,
    },
    /// A certificate was judged.
    Judged(ChainFacts),
    /// Signatures of OpenPGP were looked at.
    Pgp(Vec<PgpSignature>),
    /// Something was made.
    Made,
    /// One key; there is an answer for each that was given, in their order.
    Key(Option<PgpKey>),
    /// Which signatures of a public key count, by their places among all of them.
    Counts(Vec<u32>),
    /// One of our own keys was looked at.
    OwnKey {
        /// What it is, and what can be done with it **here**: it signs with what is here, and is encrypted for only if
        /// everything can be opened that others would encrypt for it.
        key: PgpKey,
        /// Every part of it whose secret is not here, or of no use here.
        missing: Vec<pgp::Subkey>,
    },
    /// A key of OpenPGP of our own was made, taken or changed.
    Own(Box<PgpOwn>),
    /// Keys for S/MIME were taken out of a file, or one was changed.
    OwnSmime {
        /// Each, with one certificate.
        keys: Vec<SmimeOwn>,
        /// Those that cannot be used.
        left_out: Vec<LeftOut>,
    },
    /// The key opens, and is the right one.
    Fits,
    /// Where a library failed, before the [`Why::Library`] or [`Why::Random`] that says so. For the log alone.
    Stuck(Where),
    /// It cannot be done. Never the answer to anything that opens a message.
    Cannot(Why),
}

/// The helper's own files, by the names the log has for them.
pub(crate) const FILES: [&str; 9] = [
    "crates/seal-helper/src/main.rs",
    "crates/seal-helper/src/lib.rs",
    "crates/seal-helper/src/pgp/mod.rs",
    "crates/seal-helper/src/pgp/check.rs",
    "crates/seal-helper/src/pgp/keys.rs",
    "crates/seal-helper/src/pgp/open.rs",
    "crates/seal-helper/src/pgp/own.rs",
    "crates/seal-helper/src/pgp/seal.rs",
    "crates/seal-helper/src/smime.rs",
];

/// A line of the helper's own files. Two small numbers, so that a helper that was taken over cannot write into the log what it
/// likes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Where {
    file: u8,
    line: u32,
}

impl Where {
    /// A place in the helper, `None` for one in a library.
    #[must_use]
    pub fn of(place: &Location<'_>) -> Option<Self> {
        // A compiler for Windows parts folders by the other sign.
        let said = place.file().replace('\\', "/");
        let file = FILES.iter().position(|file| said.ends_with(file))?;
        Some(Self {
            file: file.try_into().ok()?,
            line: place.line(),
        })
    }

    #[cfg(any(test, feature = "test-helpers"))]
    #[doc(hidden)]
    #[must_use]
    pub fn new(file: u8, line: u32) -> Self {
        Self { file, line }
    }

    /// The file, if there is one of that number.
    #[must_use]
    pub fn file(self) -> Option<&'static str> {
        FILES.get(usize::from(self.file)).copied()
    }

    /// The line. Nobody has looked yet whether the file has it.
    #[must_use]
    pub fn line(self) -> u32 {
        self.line
    }
}

/// A key of OpenPGP of our own.
#[derive(Debug, Serialize, Deserialize)]
pub struct PgpOwn {
    /// The private key, as packets, under the passphrase that was asked for.
    pub secret: Secret,
    /// Parts of the file's key that were left out, as my-mail can do nothing with their kind.
    pub left_out: Vec<pgp::Subkey>,
}

/// A key for S/MIME of our own.
#[derive(Debug, Serialize, Deserialize)]
pub struct SmimeOwn {
    /// The private key (PKCS #8) under the passphrase that was asked for.
    pub key: Secret,
    /// Its certificate (DER).
    pub certificate: Vec<u8>,
    /// Those above it, as far as they are known.
    pub above: Vec<Vec<u8>>,
}

/// Why a key in a file was not taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeftOut {
    /// Its certificate is not in the file.
    NoCertificate,
    /// It is of a kind that is not for mail: the number of the kind, for example `1.2.840.10040.4.1`, which is DSA.
    Kind(String),
    /// It is damaged, far too short or far too long.
    Damaged,
}

impl LeftOut {
    /// What people call the kind of the key, if it has a name.
    #[must_use]
    pub fn kind_name(&self) -> Option<&'static str> {
        let Self::Kind(kind) = self else { return None };
        Some(match kind.as_str() {
            "1.2.840.113549.1.1.10" => "RSASSA-PSS",
            "1.2.840.10040.4.1" => "DSA",
            "1.2.840.10045.2.1" => "ECC",
            "1.2.840.113549.1.3.1" | "1.2.840.10046.2.1" => "Diffie-Hellman",
            gost if gost.starts_with("1.2.643.") => "GOST",
            _ => return None,
        })
    }
}

/// Why something cannot be done with our own keys, our own words, or a signature that is no secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum Why {
    /// A wrong passphrase, or no key. Also a key without a passphrase.
    #[error("the private key could not be opened")]
    Key,
    /// Our own key or certificate cannot sign.
    #[error("the own key cannot sign mail: {0}")]
    Signer(Unfit),
    /// A message cannot be encrypted for this one of the people it was asked for.
    #[error("nothing can be encrypted for person {at}: {why}")]
    Reader {
        /// Which one, counted from 0.
        at: u32,
        /// Why.
        why: Unfit,
    },
    /// What was asked for does not go together.
    #[error("this cannot be done with these keys")]
    Unusable,
    /// The signature cannot be read.
    #[error("the signature is damaged")]
    Damaged,
    /// The file with keys cannot be read, or a key in it was altered.
    #[error("the key file is damaged")]
    BadFile,
    /// The private key is not there: not in the file, or a part of it is kept elsewhere.
    #[error("there is no private key for this")]
    NoKey,
    /// Something is signed that is no mail.
    #[error("what is signed there is no mail")]
    NotMail,
    /// There is more in it than in any mail or key file, or trying the passphrase would take far too long.
    #[error("there is more in it than in any mail or key file")]
    TooLarge,
    /// The new passphrase is easy to guess. Said by my-mail itself, before any helper is started.
    #[error("the new passphrase is easy to guess: {0}")]
    Easy(Easy),
    /// The library could not do it.
    #[error("the library could not do it")]
    Library,
    /// The system gives no random numbers, and without them nothing is made or signed.
    #[error("the system gives no random numbers")]
    Random,
}

/// Why a key or certificate cannot be used for something new.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum Unfit {
    /// It cannot be read.
    #[error("it cannot be read")]
    Damaged,
    /// It is too weak.
    #[error("it is too weak")]
    Weak,
    /// It is of a kind that my-mail cannot use for this.
    #[error("it is of another kind")]
    OtherKind,
    /// It is not for mail.
    #[error("it is not for mail")]
    NotForMail,
    /// It is not for this use.
    #[error("it is not for this use")]
    NotForThis,
    /// Its time is over.
    #[error("it has ended")]
    Ended,
    /// Its time has not begun.
    #[error("it has not begun")]
    NotYet,
    /// It was taken back.
    #[error("it was taken back")]
    Withdrawn,
}
