//! Judges certificates: with whom is trusted, with what is kept, and with what a message says about its sender.

use my_mail_cms_envelope::{Identity, Purposes};
use my_mail_seal::facts::{
    Address, Chain, ChainFacts, Place, SmimeSignature, Validity, Withdrawal, clean_name,
};
use my_mail_seal::protocol::{Certificates, Why};
use my_mail_seal::verdict::{
    Known, Record, Sender, SmimeAnswers, Use, Verdict, certificate, made_at, smime_alone,
};
use my_mail_seal::{Error, Seals};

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
}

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
    /// message, and those from earlier ones that may stand above it.
    ///
    /// # Errors
    /// Any [`Error`] of the helper. A certificate that cannot be read is no error but [`Verdict::Untrusted`].
    pub async fn signer(
        &self,
        signature: &SmimeSignature,
        others: &[Vec<u8>],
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
        self.judge(Some(der), others, Use::Encrypts, self.now).await
    }

    async fn judge(
        &self,
        der: Option<&[u8]>,
        others: &[Vec<u8>],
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
        };
        judged.facts.validity = own;
        let (Some(der), Some(read)) = (der, &judged.read) else {
            return Ok(judged);
        };
        let Some(allowed) = self.roots.allowed([der.to_vec()].into_iter()).pop() else {
            return Ok(judged);
        };
        let question = Certificates {
            certificate: allowed,
            others: self.roots.allowed(others.iter().cloned()),
            roots: self.roots.for_certificate(read.identity.from),
            lists: Vec::new(),
            answers: Vec::new(),
            at,
            now: self.now,
            signs: purpose == Use::Signs,
        };
        let mut facts = self.ask(question.clone()).await?;
        // Where to look is known only now, and it is trusted only now.
        let (lists, answers) = self.kept.of(&facts.places);
        if !lists.is_empty() || !answers.is_empty() {
            facts = self
                .ask(Certificates {
                    lists,
                    answers,
                    ..question
                })
                .await?;
        }
        if facts.validity == Validity::Unknown || own == Validity::Ended {
            facts.validity = own;
        }
        judged.facts = facts;
        Ok(judged)
    }

    async fn ask(&self, question: Certificates) -> Result<ChainFacts, Error> {
        match self.seals.judge(question).await {
            // The library reads it more strictly than we do.
            Err(Error::Cannot(Why::Damaged)) => Ok(nobody()),
            other => other,
        }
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
            let judged = judge(roots).signer(signature, &[], 1).await;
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
