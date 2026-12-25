//! The marks and notices of `docs/DESIGN.md` §3.39 as values. The words are the interface's.

use my_mail_store::OwnKeyId;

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
    KeyChanged,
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
        choices: Vec<OwnKeyId>,
        /// Those that were tried since it is shown, and didn't open it.
        tried: Vec<OwnKeyId>,
    },
    /// "This message is damaged".
    Damaged,
    /// "This message can't be opened".
    CannotOpen(CannotOpen),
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
