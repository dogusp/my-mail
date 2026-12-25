//! From facts to what is shown beside a message.
//!
//! A signature that fits says only whose key made it. Whether that is the person the message names, is another matter,
//! and forgetting one of its questions is how mail programs were fooled ("Johnny, you are fired!", 2019). So the
//! questions are the fields of [`SmimeAnswers`] and [`PgpAnswers`]: they have no default, a verdict cannot be had
//! without each of them, and [`Verdict::InOrder`] cannot be made anywhere else.

use my_mail_cms_envelope::{Digest, Purposes};

use serde::{Deserialize, Serialize};

use crate::facts::{
    Address, KeyKind, PgpSignature, PgpState, SmimeSignature, SmimeState, WhyWithdrawn, Withdrawn,
};
pub use crate::facts::{Chain, Validity, Withdrawal};
use crate::pgp::KeyName;

/// The shortest RSA key that proves anything.
const RSA_BITS: u32 = 2048;
/// The same for a key on a curve.
const CURVE_BITS: u32 = 256;
/// How long a message can be on its way, in seconds: servers try for five days.
const WAY: i64 = 5 * 24 * 60 * 60;

/// Who a message says it is from, once by what the servers saw and once by what the sender protected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    outer: Address,
    inner: Option<Address>,
}

impl Sender {
    /// `outer` is the one address in the one `From` of the message as it came, `inner` that of the protected header if
    /// it has one. A message with several gets no mark at all.
    #[must_use]
    pub fn new(outer: Address, inner: Option<Address>) -> Self {
        Self { outer, inner }
    }

    /// Whether both say the same, as far as there are two.
    #[must_use]
    pub fn is_one(&self) -> bool {
        self.inner.as_ref().is_none_or(|inner| *inner == self.outer)
    }

    /// The address among these that is the sender's; or those to show because the signature is somebody else's.
    fn among(&self, addresses: &[String]) -> Result<String, Verdict> {
        let read = addresses.iter().map(|one| (one, Address::read(one)));
        let read: Vec<_> = read.filter(|(_, address)| address.is_some()).collect();
        let who = read
            .iter()
            .find(|(_, address)| address.as_ref() == Some(&self.outer));
        match who {
            Some((who, _)) if self.is_one() => Ok((*who).clone()),
            // Also if he signed that somebody else wrote it. Who signed is said by the key alone.
            _ => Err(Verdict::OtherSender(
                read.into_iter().map(|(one, _)| one.clone()).collect(),
            )),
        }
    }
}

/// What is known of this key for this sender from before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// The person compared it with the sender.
    Compared,
    /// It has been the sender's before. That proves nothing: whoever wrote the first message with it in somebody's
    /// name can write a second.
    Seen,
    /// It is new, and none of the sender's was compared.
    First,
    /// It is new, and the person had compared another one with the sender.
    Changed,
    /// The person compared it, and it is **not** the sender's.
    Denied,
}

/// What is kept of one key that came with somebody's name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record<K> {
    /// The key: a [`Fingerprint`](crate::pgp::Fingerprint), or for a certificate
    /// [`Identity::key`](my_mail_cms_envelope::Identity::key).
    pub key: K,
    /// What the person found.
    pub found: Found,
}

/// What a person found when comparing a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Found {
    /// It was not compared.
    Nothing,
    /// "They match."
    Same,
    /// "They don't."
    Other,
}

impl Known {
    /// What is known of a key, by all records of **this sender's address**.
    #[must_use]
    pub fn of<K: PartialEq>(key: &K, records: &[Record<K>]) -> Self {
        let own = records.iter().filter(|one| one.key == *key);
        let own: Vec<_> = own.map(|one| one.found).collect();
        if own.contains(&Found::Other) {
            Self::Denied
        } else if own.contains(&Found::Same) {
            Self::Compared
        } else if records.iter().any(|one| one.found == Found::Same) {
            Self::Changed
        } else if own.is_empty() {
            Self::First
        } else {
            Self::Seen
        }
    }
}

/// What a signature of S/MIME leaves open. All of it has to be found out outside of the helper.
#[derive(Debug, Clone)]
pub struct SmimeAnswers {
    /// Who is trusted.
    pub chain: Chain,
    /// Whether it was valid, **also if nobody who is trusted is above it**: then by its own dates.
    pub validity: Validity,
    /// Whether it was taken back.
    pub withdrawal: Withdrawal,
    /// What the certificate is for ([`Purposes::of_certificate`]).
    pub purposes: Purposes,
    /// The addresses in the certificate.
    pub addresses: Vec<String>,
    /// What was known before.
    pub known: Known,
}

/// What a signature of OpenPGP leaves open: whose key it is nobody but the person can know.
#[derive(Debug, Clone, Copy)]
pub struct PgpAnswers {
    /// What was known before.
    pub known: Known,
    /// When the message arrived, in seconds since 1970, **as our own server says**, not the message. For one that came only
    /// as a file: when that was brought here.
    pub arrived: i64,
}

/// When a signature was made, as far as anybody but the signer can say. His own word counts for the days a message can
/// be on its way; whoever gets hold of a key that has ended could otherwise date everything back.
#[must_use]
pub fn made_at(claimed: Option<i64>, arrived: i64) -> i64 {
    claimed.map_or(arrived, |claimed| {
        claimed.clamp(arrived.saturating_sub(WAY), arrived)
    })
}

/// Why a signature that is in order is believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HowKnown {
    /// Somebody who is trusted for mail says whose key it is.
    Certified,
    /// The person compared the key.
    Compared,
}

/// What is known of whether a key in order was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookedUp {
    /// It was looked up: it wasn't.
    NotWithdrawn,
    /// It wasn't looked up, and can be.
    NotYet,
    /// Nobody can look it up: the certificate names no place for it, nobody who is trusted has made it, or it is a key, of
    /// which only what came with it is known.
    Nowhere,
}

/// A signature that is in order. Only [`smime`] and [`pgp`] make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InOrder {
    who: String,
    how_known: HowKnown,
    looked_up: LookedUp,
}

impl InOrder {
    /// The address, as the certificate or the key writes it.
    #[must_use]
    pub fn who(&self) -> &str {
        &self.who
    }

    /// Why it is believed.
    #[must_use]
    pub fn how_known(&self) -> HowKnown {
        self.how_known
    }

    /// Whether it was looked up that it wasn't taken back. **Why it is believed says nothing about that.**
    #[must_use]
    pub fn looked_up(&self) -> LookedUp {
        self.looked_up
    }
}

/// What is shown for one signature.
///
/// Whoever says it to the user answers every case: one that is new must not compile until it has its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Signed by the sender.
    InOrder(InOrder),
    /// Signed with a key that nobody has compared. **Not in order**, however often it was seen.
    NotCompared {
        /// Whether this is the first message with it.
        is_first: bool,
    },
    /// Signed with another key than before.
    KeyChanged,
    /// Signed by somebody else than the sender: these are his addresses.
    OtherSender(Vec<String>),
    /// The signature does not fit this message.
    BytesChanged,
    /// Nobody knows this key.
    UnknownKey(Option<KeyName>),
    /// The certificate is from nobody who is trusted, or not for signing mail.
    Untrusted,
    /// Signed with a key that the person found not to be the sender's.
    NotTheirs,
    /// The key had ended.
    Ended,
    /// The key was taken back.
    Withdrawn(Withdrawn),
    /// All is well, but whether the certificate was taken back was not looked up. **The usual case** for a certificate:
    /// opening a message asks nobody.
    NotChecked(InOrder),
    /// Too weak to prove anything.
    TooWeak,
    /// Made in a way my-mail does not know.
    NotSupported,
    /// The sender signed it for others. Somebody passed on what was written to him. Where the signer is not the
    /// sender, or his key does not count, that is said instead: it is worse.
    ForOthers {
        /// Whether the person compared the key. If not, that is said too.
        is_compared: bool,
    },
}

/// Whether a hash is below SHA-256. SHA-1 can be forged since 2020.
fn is_weak(digest: Option<Digest>) -> bool {
    matches!(digest, Some(Digest::Md5 | Digest::Sha1 | Digest::Sha224))
}

/// What the mathematics alone says against a signature of S/MIME, before anything else is asked. `None` if it fits.
#[must_use]
pub fn smime_alone(signature: &SmimeSignature) -> Option<Verdict> {
    // First what makes everything else worthless. A weak hash comes even before "it does not fit": some systems
    // forbid their library SHA-1, and it then says that of every such signature.
    let is_short = |(kind, bits)| match kind {
        KeyKind::Rsa => bits < RSA_BITS,
        KeyKind::Curve => bits < CURVE_BITS,
        KeyKind::Edwards | KeyKind::Other => false,
    };
    if is_weak(signature.digest) || signature.key.is_some_and(is_short) {
        return Some(Verdict::TooWeak);
    }
    if matches!(signature.key, Some((KeyKind::Other, _))) {
        return Some(Verdict::NotSupported);
    }
    match signature.state {
        SmimeState::Fits => None,
        SmimeState::OtherContent | SmimeState::Wrong => Some(Verdict::BytesChanged),
        SmimeState::Unsupported => Some(Verdict::NotSupported),
        SmimeState::NoCertificate => Some(Verdict::UnknownKey(None)),
    }
}

/// What to show for a signature of S/MIME.
#[must_use]
pub fn smime(signature: &SmimeSignature, answers: &SmimeAnswers, from: &Sender) -> Verdict {
    if let Some(verdict) = smime_alone(signature) {
        return verdict;
    }
    certificate(answers, Use::Signs, from)
}

/// What a certificate is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// It signed.
    Signs,
    /// Mail is encrypted for it.
    Encrypts,
}

/// What a certificate alone comes to: for a signature that fits, or before somebody is written to. For that, `from` is
/// the one who is written to.
#[must_use]
pub fn certificate(answers: &SmimeAnswers, purpose: Use, from: &Sender) -> Verdict {
    let who = match from.among(&answers.addresses) {
        Ok(who) => who,
        Err(verdict) => return verdict,
    };
    if answers.known == Known::Denied {
        return Verdict::NotTheirs;
    }
    if let Withdrawal::Yes(withdrawn) = answers.withdrawal {
        return Verdict::Withdrawn(withdrawn);
    }
    let purposes = answers.purposes;
    let is_for_this = purposes.for_mail()
        && match purpose {
            Use::Signs => purposes.signs(),
            Use::Encrypts => purposes.wraps_keys() || purposes.agrees_on_keys(),
        };
    let is_trusted = answers.chain == Chain::Trusted && is_for_this;
    // A person who compared the key needs nobody else's word for whose it is, but only for what it is for.
    let is_compared = answers.known == Known::Compared && is_for_this;
    if !is_trusted && !is_compared {
        return Verdict::Untrusted;
    }
    if answers.validity != Validity::Valid {
        return Verdict::Ended;
    }
    if answers.known == Known::Changed {
        return Verdict::KeyChanged;
    }
    let how_known = if is_compared {
        HowKnown::Compared
    } else {
        HowKnown::Certified
    };
    let looked_up = match answers.withdrawal {
        Withdrawal::No => LookedUp::NotWithdrawn,
        Withdrawal::NotChecked if is_trusted => LookedUp::NotYet,
        // Of somebody who is not trusted there is nothing to look up: his addresses are not asked.
        Withdrawal::NotChecked | Withdrawal::Nowhere => LookedUp::Nowhere,
        Withdrawal::Yes(withdrawn) => return Verdict::Withdrawn(withdrawn),
    };
    let good = InOrder {
        who,
        how_known,
        looked_up,
    };
    if looked_up == LookedUp::NotYet {
        return Verdict::NotChecked(good);
    }
    Verdict::InOrder(good)
}

/// What to show for a signature of OpenPGP.
#[must_use]
pub fn pgp(signature: &PgpSignature, answers: PgpAnswers, from: &Sender) -> Verdict {
    if is_weak(signature.digest) {
        return Verdict::TooWeak;
    }
    match signature.state {
        PgpState::Fits | PgpState::ForOthers | PgpState::OutOfTime => {}
        PgpState::Wrong | PgpState::OtherLines => return Verdict::BytesChanged,
        PgpState::UnknownKey => return Verdict::UnknownKey(signature.named),
        PgpState::TooWeak => return Verdict::TooWeak,
        PgpState::Unsupported => return Verdict::NotSupported,
        PgpState::UnfitKey if signature.withdrawn.is_some() || has_ended(signature) => {}
        PgpState::UnfitKey => return Verdict::Untrusted,
    }
    // Whose key it is comes first: everything below is said of the sender's.
    let who = match from.among(&signature.addresses) {
        Ok(who) => who,
        Err(verdict) => return verdict,
    };
    if answers.known == Known::Denied {
        return Verdict::NotTheirs;
    }
    let made = made_at(signature.claimed_time, answers.arrived);
    // One that was taken back because somebody else has it signs whatever that one wants, with any date.
    if let Some(withdrawn) = signature.withdrawn
        && (signature.state == PgpState::UnfitKey
            || withdrawn.why != WhyWithdrawn::Retired
            || withdrawn.when.is_none_or(|when| when <= made))
    {
        return Verdict::Withdrawn(withdrawn);
    }
    if matches!(signature.state, PgpState::UnfitKey | PgpState::OutOfTime)
        || signature.ended.is_some_and(|ended| ended <= made)
    {
        return Verdict::Ended;
    }
    let is_compared = answers.known == Known::Compared;
    match answers.known {
        Known::Changed => Verdict::KeyChanged,
        _ if signature.state == PgpState::ForOthers => Verdict::ForOthers { is_compared },
        Known::Compared => Verdict::InOrder(InOrder {
            who,
            how_known: HowKnown::Compared,
            looked_up: LookedUp::Nowhere,
        }),
        Known::Seen => Verdict::NotCompared { is_first: false },
        Known::First => Verdict::NotCompared { is_first: true },
        Known::Denied => Verdict::NotTheirs,
    }
}

/// Whether the key had ended when the signature says it was made.
fn has_ended(signature: &PgpSignature) -> bool {
    let then = signature.claimed_time;
    let ended = signature.ended;
    ended.is_some_and(|ended| then.is_none_or(|then| ended <= then))
}

#[cfg(test)]
mod tests;
