//! Judges certificates: with whom is trusted, with what is kept, and with what a message says about its sender.

use std::sync::Arc;

use my_mail_cms_envelope::{Identity, Purposes};
use my_mail_seal::facts::{
    Address, Chain, ChainFacts, Place, SmimeSignature, Validity, Withdrawal, Withdrawn, clean_name,
    name_of_certificate,
};
use my_mail_seal::protocol::{Certificates, Why};
use my_mail_seal::verdict::{
    Known, Record, Sender, SmimeAnswers, Use, Verdict, certificate, made_at, smime_alone,
};
use my_mail_seal::{Error, Seals};

use crate::kept::{Found, Made};
use crate::{Kept, Roots};

/// Everything there is for judging a certificate. **It asks nobody.**
#[derive(Debug, Clone, Copy)]
pub struct Judge<'a> {
    /// The helper.
    pub seals: &'a Seals,
    /// Who is trusted.
    pub roots: &'a Roots,
    /// What was looked up before.
    pub kept: &'a Kept,
    /// The time now, in seconds since 1970.
    pub now: i64,
}

/// A certificate that was judged. What is shown also depends on whose message it is and on what the person found:
/// [`verdict`](Self::verdict).
#[derive(Debug, Clone)]
pub struct Certified {
    alone: Option<Verdict>,
    purpose: Use,
    read: Option<Read>,
    facts: ChainFacts,
    /// When it was used.
    at: i64,
    /// The certificates [`Place`]s are about, in their order (DER).
    chain: Vec<Vec<u8>>,
    /// What was asked about, and the others that were given with it (DER). `None` if nothing depends on whose it is. A message may
    /// have many signatures and many certificates: all its signatures share the others.
    given: Option<Given>,
}

/// A certificate that was asked about, and the others that were given with it (DER).
type Given = (Vec<u8>, Arc<[Vec<u8>]>);

#[derive(Debug, Clone)]
struct Read {
    identity: Identity,
    purposes: Purposes,
}

/// What is known of a certificate that nobody vouches for.
fn nobody() -> ChainFacts {
    ChainFacts {
        chain: Chain::Untrusted,
        validity: Validity::Unknown,
        withdrawal: Withdrawal::NotChecked,
        places: Vec::new(),
    }
}

impl Judge<'_> {
    /// Judges who signed a message that arrived then, **as our own server says**. `others` are the certificates in the
    /// message, and those from earlier ones that may stand above it: the same for all its signatures.
    ///
    /// # Errors
    /// Any [`Error`] of the helper. A certificate that cannot be read is no error but [`Verdict::Untrusted`].
    pub async fn signer(
        &self,
        signature: &SmimeSignature,
        others: &Arc<[Vec<u8>]>,
        arrived: i64,
    ) -> Result<Certified, Error> {
        let alone = smime_alone(signature);
        let at = made_at(signature.claimed_time, arrived);
        // Nothing depends on whose it is if it does not fit.
        let der = signature.certificate.as_deref();
        let der = der.filter(|_| alone.is_none());
        let mut judged = self.judge(der, others, Use::Signs, at).await?;
        judged.alone = alone;
        Ok(judged)
    }

    /// Judges the certificate of somebody a message is to be encrypted for.
    ///
    /// # Errors
    /// As for [`signer`](Self::signer).
    pub async fn reader(&self, der: &[u8], others: &[Vec<u8>]) -> Result<Certified, Error> {
        let others = Arc::from(others);
        self.judge(Some(der), &others, Use::Encrypts, self.now)
            .await
    }

    async fn judge(
        &self,
        der: Option<&[u8]>,
        others: &Arc<[Vec<u8>]>,
        purpose: Use,
        at: i64,
    ) -> Result<Certified, Error> {
        let read = der.and_then(|der| {
            Some(Read {
                identity: Identity::of_certificate(der).ok()?,
                purposes: Purposes::of_certificate(der).ok()?,
            })
        });
        // Its own dates count whoever is above it: a certificate that the person compared ends as well.
        let is_in_time = |read: &Read| (read.identity.from..=read.identity.until).contains(&at);
        let own = if read.as_ref().is_some_and(is_in_time) {
            Validity::Valid
        } else {
            Validity::Ended
        };
        let mut judged = Certified {
            alone: None,
            purpose,
            read,
            facts: nobody(),
            at,
            chain: Vec::new(),
            given: None,
        };
        judged.facts.validity = own;
        let (Some(der), Some(read)) = (der, &judged.read) else {
            return Ok(judged);
        };
        judged.given = Some((der.to_vec(), Arc::clone(others)));
        let Some(allowed) = self.roots.allowed([der.to_vec()].into_iter()).pop() else {
            return Ok(judged);
        };
        let others = self.roots.allowed(others.iter().cloned());
        let question = self.question(allowed, others, read, purpose, at);
        let mut facts = self.ask(question.clone()).await?;
        // Where to look is known only now, and it is trusted only now.
        let found = self.kept.of(&facts.places);
        if !found.is_empty() {
            facts = self.ask_with(question.clone(), &found).await?;
        }
        judged.chain = chain_of(&facts.places, &question);
        if facts.validity == Validity::Unknown || own == Validity::Ended {
            facts.validity = own;
        }
        judged.facts = facts;
        Ok(judged)
    }

    /// What of `news` counts for a certificate that was judged, to be [added](Kept::add) to what is kept: what is by whoever may
    /// say whether it, or one above it, was taken back, and isn't older than what is [here](Self::kept). **Everything else is as
    /// if nothing had come.** It comes over plain HTTP, where anybody on the way can give another file, or an old one that
    /// was right once.
    ///
    /// # Errors
    /// Any [`Error`] of the helper.
    pub async fn sift(&self, certified: &Certified, news: &Kept) -> Result<Kept, Error> {
        let (Some(read), Some((certificate, others))) =
            (&certified.read, certified.chain.split_first())
        else {
            return Ok(Kept::default());
        };
        let Certified { purpose, at, .. } = certified;
        let (certificate, others) = (certificate.clone(), others.to_vec());
        let question = self.question(certificate, others, read, *purpose, *at);
        let places = &certified.facts.places;
        let (new, here) = (news.of(places), self.kept.of(places));
        if new.is_empty() {
            return Ok(Kept::default());
        }
        let made = self.made(&question, &new).await?;
        let before = self.made(&question, &here).await?;
        Ok(Kept::newer(&new, &made, &before))
    }

    /// When each of these was made that is by whoever may say it.
    async fn made(&self, question: &Certificates, found: &Found<'_>) -> Result<Made, Error> {
        if found.is_empty() {
            return Ok(Made::default());
        }
        let facts = self.ask_with(question.clone(), found).await?;
        Ok(found.made(&facts.places))
    }

    /// Judges a certificate once more, with who is trusted and what is kept now. Everything else is as it was.
    ///
    /// # Errors
    /// As for [`signer`](Self::signer).
    pub async fn again(&self, certified: &Certified) -> Result<Certified, Error> {
        let Some((certificate, others)) = &certified.given else {
            return Ok(certified.clone());
        };
        let der = Some(certificate.as_slice());
        let judged = self.judge(der, others, certified.purpose, certified.at);
        Ok(Certified {
            alone: certified.alone.clone(),
            ..judged.await?
        })
    }

    fn question(
        &self,
        certificate: Vec<u8>,
        others: Vec<Vec<u8>>,
        read: &Read,
        purpose: Use,
        at: i64,
    ) -> Certificates {
        Certificates {
            certificate,
            others,
            roots: self.roots.for_certificate(read.identity.from),
            lists: Vec::new(),
            answers: Vec::new(),
            at,
            now: self.now,
            signs: purpose == Use::Signs,
        }
    }

    async fn ask_with(
        &self,
        question: Certificates,
        found: &Found<'_>,
    ) -> Result<ChainFacts, Error> {
        let question = Certificates {
            lists: found.lists(),
            answers: found.answers(),
            ..question
        };
        self.ask(question).await
    }

    async fn ask(&self, question: Certificates) -> Result<ChainFacts, Error> {
        match self.seals.judge(question).await {
            // The library reads it more strictly than we do.
            Err(Error::Cannot(Why::Damaged)) => Ok(nobody()),
            other => other,
        }
    }
}

/// The certificates these places are about: only what was asked about can be meant.
fn chain_of(places: &[Place], asked: &Certificates) -> Vec<Vec<u8>> {
    let all = std::iter::once(&asked.certificate).chain(&asked.others);
    let all: Vec<_> = all.map(|der| (name_of_certificate(der), der)).collect();
    let der = |place: &Place| {
        let its = all.iter().find(|(name, _)| *name == place.certificate)?;
        Some(its.1.clone())
    };
    // Where one is missing nothing is known of any.
    let chain = places.iter().map(der).collect::<Option<Vec<_>>>();
    let chain = chain.unwrap_or_default();
    if chain.first() == Some(&asked.certificate) {
        chain
    } else {
        Vec::new()
    }
}

impl Certified {
    /// What is shown. `from` is who the message says it is from ([`Headers::sender`](crate::Headers::sender)), or who is
    /// written to; `records` is what is kept of the keys of **that address**, by [`key`](Self::key).
    #[must_use]
    pub fn verdict(&self, records: &[Record<Vec<u8>>], from: &Sender) -> Verdict {
        if let Some(verdict) = &self.alone {
            return verdict.clone();
        }
        let Some(read) = &self.read else {
            return Verdict::Untrusted;
        };
        let answers = SmimeAnswers {
            chain: self.facts.chain,
            validity: self.facts.validity,
            withdrawal: self.facts.withdrawal,
            purposes: read.purposes,
            addresses: read.identity.addresses.clone(),
            known: Known::of(&read.identity.key, records),
        };
        certificate(&answers, self.purpose, from)
    }

    /// Its key, by which it is known again: a renewed certificate often has the same.
    #[must_use]
    pub fn key(&self) -> Option<&[u8]> {
        self.read.as_ref().map(|read| &read.identity.key[..])
    }

    /// Every address in it.
    #[must_use]
    pub fn addresses(&self) -> Vec<&str> {
        let all = self.read.iter().flat_map(|read| &read.identity.addresses);
        let is_one = |address: &&str| Address::read(address).is_some();
        all.map(String::as_str).filter(is_one).collect()
    }

    /// Whom it names. **Shown only beside a verdict:** anybody can write any name into a certificate.
    #[must_use]
    pub fn name(&self) -> String {
        self.text(|identity| &identity.name)
    }

    /// Who made it, as it says itself.
    #[must_use]
    pub fn issuer(&self) -> String {
        self.text(|identity| &identity.issuer)
    }

    fn text(&self, what: impl Fn(&Identity) -> &str) -> String {
        let read = self.read.as_ref();
        read.map_or_else(String::new, |read| clean_name(what(&read.identity)))
    }

    /// The last second it is valid, in seconds since 1970.
    #[must_use]
    pub fn until(&self) -> Option<i64> {
        self.read.as_ref().map(|read| read.identity.until)
    }

    /// Where to look whether it was taken back, if the person wants that. Empty if nobody who is trusted made it.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.facts.places
    }

    /// The certificate and those above it (DER) up to whom one trusts, each with whether it was taken back **for good**, by what is
    /// kept: that is to be written down, as a list isn't. Empty if nobody who is trusted made it.
    pub fn chain(&self) -> impl Iterator<Item = (&[u8], Option<Withdrawn>)> {
        let places = self.facts.places.iter().map(|place| place.withdrawn);
        self.chain.iter().map(Vec::as_slice).zip(places)
    }

    /// Whether it is still to be looked up if it, or one above it, was taken back.
    #[must_use]
    pub fn is_unknown(&self) -> bool {
        self.facts.withdrawal == Withdrawal::NotChecked && !self.facts.places.is_empty()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use my_mail_cms_envelope::{Capabilities, Digest};
    use my_mail_seal::facts::{KeyKind, SmimeState};

    use super::*;

    fn signature(certificate: Vec<u8>) -> SmimeSignature {
        SmimeSignature {
            state: SmimeState::Fits,
            certificate: Some(certificate),
            key: Some((KeyKind::Rsa, 4096)),
            digest: Some(Digest::Sha256),
            is_bare: false,
            claimed_time: None,
            capabilities: Capabilities::default(),
        }
    }

    /// Thirty-two signatures with a hundred certificates each would be two hundred megabytes.
    #[tokio::test]
    async fn the_signatures_of_a_message_share_its_certificates() {
        let seals = Seals::at("/nonexistent/my-mail-seal");
        let mut all = crate::certificates(include_bytes!("../roots/mozilla.pem"));
        let one = all.swap_remove(0);
        // Nobody asks the helper about whom the administrator forbade.
        let roots = Roots::forbidding(vec![one.clone()]);
        let judge = Judge {
            seals: &seals,
            roots: &roots,
            kept: &Kept::default(),
            now: 1,
        };
        let others: Arc<[Vec<u8>]> = all.into();
        let signature = signature(one.clone());
        let first = judge.signer(&signature, &others, 1).await.unwrap();
        let second = judge.signer(&signature, &others, 1).await.unwrap();
        let again = judge.again(&second).await.unwrap();
        assert_eq!(Arc::strong_count(&others), 4);
        for judged in [first, second, again] {
            let (certificate, its) = judged.given.unwrap();
            assert!(certificate == one && Arc::ptr_eq(&its, &others));
        }
    }

    /// Here is no helper, so whatever asks it fails.
    #[tokio::test]
    async fn what_is_clear_already_is_asked_nobody() {
        let seals = Seals::at("/nonexistent/my-mail-seal");
        let one = crate::certificates(include_bytes!("../roots/mozilla.pem")).swap_remove(0);
        let forbidden = Roots::forbidding(vec![one.clone()]);
        let roots = Roots::forbidding(vec![]);
        let kept = Kept::default();
        let judge = |roots| Judge {
            seals: &seals,
            roots,
            kept: &kept,
            now: 1,
        };
        let sender = Sender::new(Address::read("mara@example.org").unwrap(), None);
        let verdict = async |roots, signature: &SmimeSignature| {
            let judged = judge(roots).signer(signature, &Arc::from([]), 1).await;
            judged.map(|judged| judged.verdict(&[], &sender))
        };
        let good = signature(one.clone());
        assert!(matches!(
            verdict(&roots, &good).await,
            Err(Error::Unavailable(_))
        ));
        // Whom the administrator forbade.
        assert_eq!(
            verdict(&forbidden, &good).await.unwrap(),
            Verdict::OtherSender(vec![])
        );
        let broken = signature(vec![0x30, 0]);
        assert_eq!(verdict(&roots, &broken).await.unwrap(), Verdict::Untrusted);
        let mut wrong = good;
        wrong.state = SmimeState::Wrong;
        assert_eq!(
            verdict(&roots, &wrong).await.unwrap(),
            Verdict::BytesChanged
        );
        wrong.key = Some((KeyKind::Rsa, 1024));
        assert_eq!(verdict(&roots, &wrong).await.unwrap(), Verdict::TooWeak);
    }
}
