//! The marks and notices of `docs/DESIGN.md` §3.39 as values. The words are the interface's.

use std::fmt;

use my_mail_model::Timestamp;
use my_mail_store::{KeyKind, KeyRef, OwnKeyId};

use crate::reading::{AttachedFile, TextBody};

/// The mark "Encrypted".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncryptionMark {
    /// "Encrypted".
    Whole,
    /// "Partly encrypted": what is protected is in a frame of its own.
    Partly,
}

/// Why a signature in order is believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HowKnown {
    /// Somebody who is trusted for mail says whose certificate it is.
    Certified,
    /// The user compared the key.
    Compared,
}

/// Whether it was looked up that a certificate wasn't withdrawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookedUp {
    /// It was, and it wasn't withdrawn. **Only then it is called "in order".**
    NotWithdrawn,
    /// "Whether the certificate was withdrawn wasn't looked up, because opening a message asks nobody." Look it up.
    NotYet,
    /// Nobody can look it up: it is a key and no certificate, or one that names no place or nobody who is trusted. It is neither
    /// offered nor called "in order".
    Nowhere,
}

/// The mark of the signature. Only the first is good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureMark {
    /// "Signed by Priya Raman".
    SignedBy {
        /// The address, as the certificate or the key has it.
        who: String,
        /// Why.
        how: HowKnown,
        /// Whether it was looked up that it wasn't withdrawn.
        looked_up: LookedUp,
    },
    /// "Signed, key not checked".
    NotCompared {
        /// Whether it is the first message with it.
        is_first: bool,
    },
    /// "Signed with a new key".
    NewKey,
    /// "Signature doesn't match".
    DoesNotMatch,
    /// "Signed by somebody else".
    SomebodyElse,
    /// "Not Mateo's key".
    NotTheirKey,
    /// "Signed for somebody else".
    ForSomebodyElse,
    /// "Key may be withdrawn".
    PerhapsWithdrawn,
    /// Signed, and it doesn't count.
    Doubtful(Doubt),
    /// "Signed, key not known".
    KeyNotKnown,
    /// "Signature can't be checked".
    NotChecked(NotKnown),
}

impl SignatureMark {
    /// Whether it is said without any warning that the message is the sender's.
    #[must_use]
    pub const fn is_good(&self) -> bool {
        matches!(self, Self::SignedBy { .. })
    }
}

/// Why a signature that fits doesn't count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// "Signed with a key that had ended".
    Ended,
    /// "Signed with a withdrawn key", in seconds since 1970 if that is known. Somebody else may have the key.
    WithdrawnUnsafe(Option<i64>),
    /// The same, and its owner only no longer uses it.
    WithdrawnRetired(Option<i64>),
    /// "Nobody known vouches for this certificate."
    Untrusted,
}

/// Why nothing is known of a signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotKnown {
    /// It can be forged today.
    TooWeak,
    /// It was made in a way my-mail doesn't know.
    NotSupported,
    /// It is damaged.
    Damaged,
    /// The message is too large for it.
    TooLarge,
    /// Encryption doesn't work on this computer.
    NotHere,
}

/// What stands over the text, or in its place. At most one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectionNotice {
    /// "This is the first signed message from Mateo."
    FirstKey,
    /// "Mateo's key has changed".
    KeyChanged {
        /// When the key that the user had compared was seen last.
        until: Option<Timestamp>,
    },
    /// "This is not exactly what was signed".
    Changed {
        /// Whether the sender may be named: only if the key that is said to have signed bears the sender's address.
        is_by_sender: bool,
    },
    /// "The sender and the signature don't match", with the addresses the signature belongs to.
    OtherSigner(Vec<String>),
    /// "This isn't Mateo's key".
    NotTheirKey,
    /// "This was signed for somebody else, not for you."
    ForSomebodyElse,
    /// "Mateo's key may have been withdrawn".
    PerhapsWithdrawn,
    /// "Mateo's key was withdrawn", when, and whether its owner only replaced it.
    Withdrawn {
        /// In seconds since 1970.
        since: Option<i64>,
        /// Whether nobody else has it.
        is_retired: bool,
    },
    /// "Unlock your key to read this".
    Unlock {
        /// Which key.
        key: OwnKeyId,
        /// "That isn't the passphrase of this key."
        is_wrong: bool,
    },
    /// "Unlock your keyring to read this".
    KeyringLocked,
    /// "This message can't be opened now": no keyring runs.
    KeyringMissing,
    /// "Your key can't be unlocked": its passphrase is no longer in the keyring.
    PassphraseGone,
    /// The key is there and can't be read any more, or was removed meanwhile.
    KeyUnreadable,
    /// "This message can't be read here": it is for a key that isn't here.
    NoKey,
    /// The same, for a part of a key that is kept elsewhere.
    PartElsewhere,
    /// "This message doesn't say which of your keys it is for."
    WhichKey {
        /// The keys it may be for.
        choices: Vec<KeyChoice>,
        /// Those that were tried since it is shown, and didn't open it.
        tried: Vec<OwnKeyId>,
    },
    /// "This message is damaged".
    Damaged,
    /// "This message can't be opened".
    CannotOpen(CannotOpen),
}

/// One of one's own keys, to choose from.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyChoice {
    /// Which it is.
    pub key: OwnKeyId,
    /// Whose it is: an address of the user.
    pub address: Option<String>,
    /// Whether an account writes with it now, so that it is no older one.
    pub is_used: bool,
    /// When it was made, in seconds since 1970, if that can be found out.
    pub made: Option<i64>,
    /// When it ends or ended.
    pub until: Option<i64>,
    /// What people compare.
    pub fingerprint: String,
}

impl fmt::Debug for KeyChoice {
    /// Without whose it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "KeyChoice({:?})", self.key)
    }
}

/// Why a message is never opened, or not on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotOpen {
    /// Nothing would show that it was changed.
    NoIntegrity,
    /// It was encrypted with a passphrase, not for a key.
    SharedPassphrase,
    /// Only GnuPG reads it.
    OnlyGnuPg,
    /// It was encrypted in a way my-mail doesn't know.
    Unsupported,
    /// It is too large.
    TooLarge,
    /// It is encrypted many times over.
    TooDeep,
    /// Encryption doesn't work on this computer. The message itself is unchanged, and it may be tried again.
    NotHere,
}

/// Everything that is said of a message in which something is signed or encrypted. It comes before the text it is about, and again
/// whenever something of it changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtectionView {
    /// "Encrypted" or "Partly encrypted".
    pub encryption: Option<EncryptionMark>,
    /// The mark of the signature that counts.
    pub signature: Option<SignatureMark>,
    /// What stands over the text, or in its place.
    pub notice: Option<ProtectionNotice>,
    /// Whether the text stayed closed, so that the notice stands in its place.
    pub is_closed: bool,
    /// Whom the message names as its sender inside, if that isn't the one outside, or the one the server shows.
    pub other_sender: Option<String>,
    /// What the panel of the marks says.
    pub details: ProtectionDetails,
    /// The protected parts of a message that isn't protected as a whole, in their order.
    pub frames: Vec<ProtectedFrame>,
}

impl ProtectionView {
    /// Whether there is anything to say.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The notice of a part, or of the message itself where `part` is empty.
    fn notice_of(&self, part: &str) -> Option<&ProtectionNotice> {
        if part.is_empty() {
            return self.notice.as_ref();
        }
        match &self.frames.iter().find(|frame| frame.part == part)?.state {
            FrameState::Closed(notice) => Some(notice),
            FrameState::Asks | FrameState::Text(_) => None,
        }
    }

    /// The keys there are to choose from for a part, and those that were tried.
    pub(crate) fn choices_of(&self, part: &str) -> Option<(&[KeyChoice], &[OwnKeyId])> {
        match self.notice_of(part)? {
            ProtectionNotice::WhichKey { choices, tried } => Some((choices, tried)),
            _ => None,
        }
    }

    /// Whether a part waits for "Open it".
    pub(crate) fn asks_for(&self, part: &str) -> bool {
        let mut frames = self.frames.iter();
        frames.any(|frame| frame.part == part && frame.state == FrameState::Asks)
    }
}

/// What is said about the way it is protected and about who signed.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ProtectionDetails {
    /// Which of the two ways it is.
    pub kind: Option<KeyKind>,
    /// Who the signature belongs to.
    pub signer: Option<Signer>,
    /// The other signatures.
    pub others: Vec<SignatureMark>,
    /// The user compared the key of the signature that counts.
    pub is_compared: bool,
    /// Whether anybody can be asked if the certificate was withdrawn.
    pub can_look_up: bool,
    /// It was asked just now, and nobody answered.
    pub is_look_up_failed: bool,
    /// When it was looked up that it wasn't withdrawn.
    pub looked_up_at: Option<Timestamp>,
}

impl fmt::Debug for ProtectionDetails {
    /// Without who it is about.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProtectionDetails")
            .field("kind", &self.kind)
            .field("is_compared", &self.is_compared)
            .field("can_look_up", &self.can_look_up)
            .finish_non_exhaustive()
    }
}

/// The key or certificate of a signature, **as it says itself**: it is shown only beside the mark.
#[derive(Clone, PartialEq, Eq)]
pub struct Signer {
    /// Which key.
    pub key: KeyRef,
    /// What people compare: the fingerprint of the key, or the SHA-256 of the certificate.
    pub fingerprint: String,
    /// The name in a certificate; may be empty.
    pub name: String,
    /// Its addresses.
    pub addresses: Vec<String>,
    /// Who made the certificate; empty for a key.
    pub issuer: String,
    /// When it ends or ended, in seconds since 1970.
    pub until: Option<i64>,
}

impl fmt::Debug for Signer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Signer({:?})", self.key.kind())
    }
}

/// A protected part among others, which is a document of its own: "Encrypted part · not signed".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedFrame {
    /// Which part, for the commands about it.
    pub part: String,
    /// Whether anything in it is signed. **Nobody can say what of the message that covers**, so no mark is made of it; it is only not
    /// called "not signed".
    pub is_signed: bool,
    /// What is in it.
    pub state: FrameState,
    /// Its files.
    pub files: Vec<AttachedFile>,
}

/// What stands in a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameState {
    /// "Open it": text that somebody wrote into the message in encrypted form.
    Asks,
    /// What came out of it. **Always as plain text**, whatever it was written in: nothing of what stands around it can reach it, nor it
    /// anything else.
    Text(TextBody),
    /// Why it is closed.
    Closed(ProtectionNotice),
}
