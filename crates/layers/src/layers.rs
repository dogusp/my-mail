//! What came of the layers of a message, and what follows from it.

use my_mail_mime::{MessageView, Scheme};
use my_mail_seal::facts::{PgpSignature, SmimeSignature};
use my_mail_seal::pgp::Fingerprint;
use my_mail_seal::verdict::{Known, PgpAnswers, Record, Sender, Verdict, pgp};
use my_mail_trust::{Certified, Headers, Judge};

use crate::{Own, Source};

/// What the layers lie around.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// All of the message.
    Whole,
    /// All of what its sender wrote. A mailing list put a footer beside it, which nobody signed: it is shown apart.
    List,
    /// A part among others. It says nothing about the message and is never quoted in an answer.
    Part,
}

/// How something was encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encryption {
    /// Whose way it is.
    pub scheme: Scheme,
    /// Whether it would show that somebody altered the message. Much of S/MIME does not, Outlook's for one.
    pub is_sealed: bool,
    /// Whether the cipher is too old to be safe.
    pub is_old: bool,
}

/// A signature that was checked. Whose it is, is judged with the message at hand: [`Layers::mark`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Signed {
    /// Of S/MIME.
    Smime {
        /// What the mathematics says of it.
        signature: SmimeSignature,
        /// What is known of its certificate.
        certified: Box<Certified>,
    },
    /// Of OpenPGP.
    Pgp(PgpSignature),
    /// Made in a way my-mail does not know.
    Unknown,
}

/// Why there is a signature and nothing is known of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unchecked {
    /// It is damaged, or was none.
    #[error("the signature is damaged")]
    Damaged,
    /// It, or what it signs, is larger than what is checked.
    #[error("the message is too large for checking its signature")]
    TooLarge,
    /// Nothing is checked on this computer: the helper does not run here.
    #[error("signatures cannot be checked on this computer")]
    Unavailable,
}

/// Why there is nothing to show. Every case has its own words for the user, so a new one must not compile without them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Closed {
    /// It is encrypted for keys that are not on this computer.
    #[error("the message is encrypted for a key that is not here")]
    NotForUs,
    /// It is encrypted for a part of this key of ours that is kept elsewhere, on a smart card for example.
    #[error("the message is encrypted for a part of the key that is kept elsewhere")]
    PartElsewhere(Fingerprint),
    /// The person has to give the passphrase of this key. Nothing was tried yet.
    #[error("the key has to be unlocked first")]
    Locked(Own),
    /// The passphrase of this key was wrong.
    #[error("this is not the passphrase of the key")]
    WrongPassphrase(Own),
    /// The store of the system did not give this key.
    #[error("the key could not be had")]
    KeyUnavailable(Own),
    /// The sender hid whom it is for, and it may be any of these keys. The person says which
    /// ([`Reader::chosen`](crate::Reader::chosen)); they are not tried one after the other.
    #[error("the message does not say for which key it is")]
    WhichKey(Vec<Fingerprint>),
    /// It is damaged, or altered, or was put together by somebody else. Which of these is not known, on purpose.
    #[error("the message is damaged and cannot be opened")]
    Damaged,
    /// Nothing in it would show that it was altered, so it is not opened, and there is no way around that.
    #[error("nothing in the message would show that it was altered")]
    NoIntegrity,
    /// It opens with a passphrase that both sides know.
    #[error("the message is encrypted with a passphrase, not for a key")]
    SharedPassphrase,
    /// It was made in the way only GnuPG has, which never became a standard. It opens there.
    #[error("the message was made in a way only GnuPG reads")]
    OnlyGnuPg,
    /// It was made in a way my-mail does not read.
    #[error("the message was made in a way my-mail does not read")]
    Unsupported,
    /// It is larger than what is opened.
    #[error("the message is too large to be opened")]
    TooLarge,
    /// Too much is signed or encrypted in each other.
    #[error("too much is signed or encrypted in each other")]
    TooDeep,
    /// Nothing encrypted is opened on this computer: the helper does not run here. The log says why.
    #[error("encryption does not work on this computer")]
    Unavailable,
}

/// What is kept of the keys of **the address the message says it is from**.
#[derive(Debug, Clone, Copy, Default)]
pub struct Records<'a> {
    /// Keys of OpenPGP.
    pub pgp: &'a [Record<Fingerprint>],
    /// Keys in certificates ([`Certified::key`]).
    pub smime: &'a [Record<Vec<u8>>],
}

/// What is said about who signed a message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mark {
    /// The signature that counts: the best one of the sender. `None` for a message that is shown as not signed.
    pub verdict: Option<Verdict>,
    /// The others, for the details.
    pub others: Vec<Verdict>,
}

impl Mark {
    /// Whether the message is certainly the sender's: one that is in order, also if nobody looked up whether the
    /// certificate was taken back.
    #[must_use]
    pub fn is_good(&self) -> bool {
        let verdict = self.verdict.as_ref();
        verdict.is_some_and(|one| matches!(one, Verdict::InOrder(_) | Verdict::NotChecked(_)))
    }
}

/// What must not be done with what was in a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Rules that have nothing to do with each other.
pub struct Rules {
    /// Nothing is loaded from the internet, whoever wrote it and whatever the person allowed him. There is no button for it:
    /// an address can carry the text away.
    pub is_offline: bool,
    /// Only the plain text is shown.
    pub is_plain: bool,
    /// Every link shows its full address before it opens: somebody could have written it into the message unseen.
    pub has_full_links: bool,
    /// Nothing goes out by itself: no receipt, no automatic reply, nothing that says whether it opened.
    pub is_silent: bool,
    /// An answer does not quote it: somebody could have put another's encrypted text among his own, or have sent it on as
    /// his own, to get it back in the answer.
    pub is_never_quoted: bool,
    /// An answer that quotes it goes out encrypted, or it does not quote it. **Nothing shows that somebody sent on what he
    /// cannot read himself if nobody signed it inside**, and then this keeps the text at least from everybody else.
    pub is_quoted_encrypted: bool,
}

/// What came of taking the layers off.
#[derive(Debug, Clone)]
pub struct Layers {
    pub(crate) place: Place,
    pub(crate) outside: Source,
    pub(crate) encryption: Option<Encryption>,
    pub(crate) signatures: Vec<Signed>,
    pub(crate) unchecked: Option<Unchecked>,
    pub(crate) certificates: Vec<Vec<u8>>,
    pub(crate) chosen: Option<Fingerprint>,
    pub(crate) arrived: i64,
    pub(crate) inside: Result<Source, Closed>,
}

impl Layers {
    /// The message or part as it came, with the layers.
    #[must_use]
    pub fn outside(&self) -> &Source {
        &self.outside
    }

    /// What is said of one of its [signatures](Self::signatures) alone, whether it counts or not. `None` where nobody could be meant
    /// by any.
    #[must_use]
    pub fn verdict_of(&self, signature: &Signed, records: Records<'_>) -> Option<Verdict> {
        let sender = self.headers().sender()?;
        Some(signature.verdict(records, &sender, self.arrived))
    }

    /// The same with the certificates judged once more, by who is trusted and what is kept now. Nothing is opened for it.
    ///
    /// # Errors
    /// Any [`Error`](my_mail_seal::Error) of the helper.
    pub async fn judged_again(&self, judge: &Judge<'_>) -> Result<Self, my_mail_seal::Error> {
        let mut layers = self.clone();
        for signature in &mut layers.signatures {
            if let Signed::Smime { certified, .. } = signature {
                **certified = judge.again(certified).await?;
            }
        }
        Ok(layers)
    }

    /// When the message arrived, in seconds since 1970, as it was said when it was opened.
    #[must_use]
    pub fn arrived(&self) -> i64 {
        self.arrived
    }

    /// What they lie around.
    #[must_use]
    pub fn place(&self) -> Place {
        self.place
    }

    /// How it was encrypted. `None` if it was only signed. Of several layers the weakest is told.
    #[must_use]
    pub fn encryption(&self) -> Option<Encryption> {
        self.encryption
    }

    /// Everybody who signed **the content that is shown**, whoever it is. For what is said about them take
    /// [`mark`](Self::mark).
    #[must_use]
    pub fn signatures(&self) -> &[Signed] {
        &self.signatures
    }

    /// The key that opened it because the [person chose it](crate::Reader::chosen), as the message does not say whom it is
    /// for. **To be remembered** for this message, or this part of it, and given to the next [`Reader`](crate::Reader) of
    /// it: then the person is asked once. `None` if nobody had to choose, or the chosen key did not open it.
    #[must_use]
    pub fn chosen(&self) -> Option<Fingerprint> {
        self.chosen
    }

    /// Why nothing is known of a signature, if there is such a one.
    #[must_use]
    pub fn unchecked(&self) -> Option<Unchecked> {
        self.unchecked
    }

    /// The certificates that came with the signatures (DER). One that signed is what its owner can be written to with,
    /// once it is judged, and those above it are needed when he does not send them again.
    #[must_use]
    pub fn certificates(&self) -> &[Vec<u8>] {
        &self.certificates
    }

    /// What was in it, for frames in it and messages attached to it.
    ///
    /// # Errors
    /// Why there is nothing.
    pub fn inside(&self) -> Result<&Source, &Closed> {
        self.inside.as_ref()
    }

    /// What is shown of it, as a document of its own: never together with anything beside it, the footer of a list
    /// either. `None` if it is [closed](Self::inside).
    #[must_use]
    pub fn shown(&self) -> Option<MessageView<'_>> {
        let inside = self.inside.as_ref().ok()?.mime.message();
        // The headers of a whole message can lie in a wrapping of their own.
        Some(self.headers().inside().unwrap_or(inside))
    }

    /// The headers of the message: what stands inside for what stands outside. For a [part](Place::Part) they are those of
    /// the message around it, as nothing in a part says anything about the message.
    #[must_use]
    pub fn headers(&self) -> Headers<'_> {
        let payload = self.inside.as_ref().ok().map(|one| one.mime.message());
        let payload = payload.filter(|_| self.place != Place::Part);
        let is_encrypted = self.encryption.is_some();
        Headers::read(self.outside.mime.message(), payload, is_encrypted)
    }

    /// What is said about who signed the message. It needs no helper, so it is made again whenever the person compared a
    /// key.
    ///
    /// Nothing is said of a [part](Place::Part), of a message that names several senders, and of one that came over a list
    /// unless the signature is the sender's.
    #[must_use]
    pub fn mark(&self, records: Records<'_>) -> Mark {
        if self.place == Place::Part || self.inside.is_err() {
            return Mark::default();
        }
        let Some(sender) = self.headers().sender() else {
            return Mark::default();
        };
        let all = self.signatures.iter();
        let mut all: Vec<_> = all
            .map(|one| one.verdict(records, &sender, self.arrived))
            .collect();
        // Those that are equally good stay in the order of the message.
        all.sort_by_key(rank);
        if all.is_empty() || (self.place == Place::List && !is_senders(&all[0])) {
            return Mark::default();
        }
        Mark {
            verdict: Some(all.remove(0)),
            others: all,
        }
    }

    /// What must not be done with it. `mark` is [its own](Self::mark).
    #[must_use]
    pub fn rules(&self, mark: &Mark) -> Rules {
        let encryption = Encryption::weakest(self.outside.encryption, self.encryption);
        // Without a signature there is no signer who could be another one, but for what the message itself says.
        let is_signed = !self.signatures.is_empty() || self.unchecked.is_some();
        let is_anothers = match &mark.verdict {
            Some(verdict) if is_senders(verdict) => false,
            Some(Verdict::OtherSender(_) | Verdict::ForOthers { .. } | Verdict::NotTheirs) => true,
            _ => is_signed && encryption.is_some(),
        };
        let has_other_sender = self.headers().other_sender().is_some();
        Rules {
            is_never_quoted: self.place == Place::Part || is_anothers || has_other_sender,
            ..Rules::of(encryption, mark.is_good())
        }
    }

    /// Another layer of encryption.
    pub(crate) fn encrypted(&mut self, one: Encryption) {
        // Who signed outside of it did not have to know what is in it.
        self.signatures.clear();
        self.certificates.clear();
        self.unchecked = None;
        self.encryption = Encryption::weakest(self.encryption, Some(one));
    }
}

impl Encryption {
    /// Of two in each other. What one of them does not protect is not made better by the other.
    pub(crate) fn weakest(outer: Option<Self>, inner: Option<Self>) -> Option<Self> {
        let (Some(first), Some(second)) = (outer, inner) else {
            return inner.or(outer);
        };
        Some(Self {
            scheme: second.scheme,
            is_sealed: first.is_sealed && second.is_sealed,
            is_old: first.is_old || second.is_old,
        })
    }
}

impl Rules {
    /// `is_good` tells that what is shown was signed by its sender, so nobody else can have changed it.
    pub(crate) fn of(encryption: Option<Encryption>, is_good: bool) -> Self {
        Self {
            is_offline: encryption.is_some(),
            is_plain: encryption.is_some_and(|one| one.is_old),
            has_full_links: encryption.is_some_and(|one| !one.is_sealed) && !is_good,
            is_silent: encryption.is_some(),
            is_never_quoted: false,
            is_quoted_encrypted: encryption.is_some(),
        }
    }
}

impl Signed {
    fn verdict(&self, records: Records<'_>, from: &Sender, arrived: i64) -> Verdict {
        match self {
            Self::Smime { certified, .. } => certified.verdict(records.smime, from),
            Self::Pgp(signature) => {
                let known = signature.key.as_ref();
                // Only one that nobody can name has no key.
                let known = known.map_or(Known::First, |key| Known::of(key, records.pgp));
                pgp(signature, PgpAnswers { known, arrived }, from)
            }
            Self::Unknown => Verdict::NotSupported,
        }
    }
}

/// Whether the key says of itself that it is the sender's. For [`Verdict::KeyChanged`] another one was known before.
fn is_senders(verdict: &Verdict) -> bool {
    matches!(
        verdict,
        Verdict::InOrder(_)
            | Verdict::NotChecked(_)
            | Verdict::NotCompared { .. }
            | Verdict::KeyChanged
    )
}

/// Which signature counts if there are several: first one that is the sender's, then what may still be his, and only then
/// that somebody else signed too.
fn rank(verdict: &Verdict) -> usize {
    match verdict {
        Verdict::InOrder(_) => 0,
        Verdict::NotChecked(_) => 1,
        Verdict::KeyChanged => 2,
        Verdict::NotCompared { .. } => 3,
        Verdict::NotTheirs => 4,
        Verdict::Withdrawn(_) => 5,
        Verdict::Ended => 6,
        Verdict::Untrusted => 7,
        Verdict::OtherSender(_) => 8,
        Verdict::BytesChanged => 9,
        Verdict::ForOthers { .. } => 10,
        Verdict::TooWeak => 11,
        Verdict::UnknownKey(_) => 12,
        Verdict::NotSupported => 13,
    }
}
