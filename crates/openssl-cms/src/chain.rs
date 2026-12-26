//! Who stands above a certificate, and whether it was taken back.

use std::cell::Cell;
use std::time::SystemTime;

use my_mail_cms_envelope::Purposes;
use openssl::hash::MessageDigest;
use openssl::ocsp::{
    OcspCertId, OcspCertStatus, OcspFlag, OcspRequest, OcspResponse, OcspResponseStatus,
    OcspRevokedStatus,
};
use openssl::stack::Stack;
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::verify::{X509VerifyFlags, X509VerifyParam};
use openssl::x509::{
    CrlStatus, ReasonCode, X509, X509Crl, X509Ref, X509StoreContext, X509VerifyResult,
};

use crate::{Certificate, Error, raw};

/// The longest chain, the root counted.
const DEPTH: usize = 8;
/// OpenSSL's level of 112 bits: RSA from 2048, and no SHA-1.
const LEVEL: i32 = 2;
/// How far the clocks of two computers may be apart, in seconds.
const CLOCK: i64 = 5 * 60;
/// How long an answer about one certificate counts that does not say it, in seconds.
const ANSWER: i64 = 24 * 60 * 60;
/// The reason of a list for a certificate that is only held back, as long as nobody knows more (RFC 5280, 5.3.1).
const HELD: i64 = 6;
/// The most addresses that are read from one certificate.
const ADDRESSES: usize = 10;

/// The most ways up that are judged.
const WAYS: usize = 64;
/// The most signatures that are computed to find them, and the most steps.
const CHECKS: usize = 2000;
const STEPS: usize = 10_000;

/// What a certificate is to be used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// It signed mail.
    Signs,
    /// Mail is encrypted for it.
    Encrypts,
}

/// What is known about a certificate that is to be judged. **Nothing is ever looked up from here.**
#[derive(Debug)]
pub struct Question<'a> {
    /// The certificate.
    pub certificate: &'a Certificate,
    /// Those that may stand between it and a root. Nobody trusts them for being here.
    pub others: &'a [Certificate],
    /// Who is trusted for mail.
    pub roots: &'a [Certificate],
    /// Lists of certificates that were taken back (CRL, DER). What cannot be read is left out.
    pub lists: &'a [Vec<u8>],
    /// Answers about single certificates (OCSP, DER). The same.
    pub answers: &'a [Vec<u8>],
    /// When it was used.
    pub at: SystemTime,
    /// The time now.
    pub now: SystemTime,
    /// What for.
    pub purpose: Use,
}

/// Whether the chain ends at a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It does, and everything in it was valid at the time.
    Trusted,
    /// It does, but something in it was not valid then: over, or not begun.
    OutOfTime,
    /// It does not, or something in it is not allowed to be there.
    Untrusted,
}

/// Whether a certificate was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// No.
    No,
    /// Yes.
    Back {
        /// Since when, in seconds since 1970.
        when: Option<i64>,
        /// Why.
        why: Why,
    },
    /// Nothing that was given says it, or it is too old.
    Unknown,
}

/// Why a certificate was taken back, the worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// Its issuer says that somebody else may have **its key**: that is lost in every other certificate with it too.
    KeyLost,
    /// Its issuer gives another reason, or none. Nothing it signed counts, but that says nothing of another certificate with its key,
    /// such as the one it was renewed with.
    Other,
    /// It was only replaced or is no longer used. What was signed before still counts.
    Retired,
}

/// That a certificate was taken back, whenever it was used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Back {
    /// Since when, in seconds since 1970.
    pub when: Option<i64>,
    /// Why.
    pub why: Why,
}

/// One certificate of a chain, the root left out.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Link {
    /// Which it is: the SHA-256 of the certificate.
    pub name: [u8; 32],
    /// That it was taken back for good, also if that was only after this use of it. `None` too for one that is only held back,
    /// which its issuer can allow again.
    pub back: Option<Back>,
    /// Whether it was taken back, by what was given.
    pub taken: Taken,
    /// Where lists for it are, on the web. They are the issuer's words.
    pub lists: Vec<String>,
    /// Where one can ask about it, and what to send there. Whoever is asked learns which certificate it is.
    pub ask: Option<(String, Vec<u8>)>,
    /// When each of the given lists was made, in seconds since 1970. `None` for one that says nothing of this certificate: it can't
    /// be read, or it isn't by whoever may say it.
    pub by_lists: Vec<Option<i64>>,
    /// The same for the given answers.
    pub by_answers: Vec<Option<i64>>,
}

/// A certificate that was judged.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Chain {
    /// Where the chain ends.
    pub end: End,
    /// The certificate and those above it. Empty if nobody is trusted.
    pub links: Vec<Link>,
}

/// What a list or an answer says of one certificate. There is one only if whoever may say it did.
struct Word {
    taken: Taken,
    back: Option<Back>,
    made: i64,
}

/// Judges a certificate: whether a root stands above it, at the time and for the use, and whether it or one above it
/// was taken back.
///
/// # Errors
/// [`Error::Library`] when OpenSSL cannot do it at all. A bad certificate is no error.
pub fn judge(question: &Question<'_>) -> Result<Chain, Error> {
    let judged = Judge::new(question).and_then(|judge| judge.all());
    // What it noted about certificates that did not fit belongs to nobody.
    let _ = Error::library();
    judged.ok_or_else(|| Error::Library("the certificate could not be judged".into()))
}

struct Judge<'a> {
    question: &'a Question<'a>,
    others: Stack<X509>,
    at: i64,
    now: i64,
}

impl<'a> Judge<'a> {
    fn new(question: &'a Question<'a>) -> Option<Self> {
        let mut others = Stack::new().ok()?;
        for one in question.others {
            others.push(one.0.clone()).ok()?;
        }
        Some(Self {
            question,
            others,
            at: since_1970(question.at)?,
            now: since_1970(question.now)?,
        })
    }

    fn all(&self) -> Option<Chain> {
        let leaf = &self.question.certificate.0;
        let (end, chain) = self.best(leaf)?;
        if end == End::Untrusted {
            return Some(Chain {
                end,
                links: Vec::new(),
            });
        }
        let lists = self.question.lists.iter();
        let lists: Vec<_> = lists.map(|one| X509Crl::from_der(one).ok()).collect();
        let mut above = Stack::new().ok()?;
        for one in &chain {
            above.push(one.clone()).ok()?;
        }
        let top = chain.last()?;
        let mut links = Vec::new();
        for (at, pair) in chain.windows(2).enumerate() {
            let (one, issuer) = (&pair[0], &pair[1]);
            let is_authority = at > 0;
            let lists = lists.iter();
            let by_lists: Vec<_> = lists
                .map(|list| self.by_list((one, is_authority), list.as_ref()?, &above, top))
                .collect();
            let answers = self.question.answers.iter();
            let by_answers: Vec<_> = answers
                .map(|answer| self.by_answer((one, is_authority), issuer, answer, &above, top))
                .collect();
            let (mut taken, mut back) = (Taken::Unknown, None);
            for word in by_lists.iter().chain(&by_answers).flatten() {
                taken = taken.or(word.taken);
                back = Back::worse(back, word.back);
            }
            links.push(Link {
                name: name_of(one)?,
                back,
                taken,
                lists: lists_of(one),
                ask: ask(one, issuer),
                by_lists: made(&by_lists),
                by_answers: made(&by_answers),
            });
        }
        Some(Chain { end, links })
    }

    /// The first chain that is good, or else the first that is only out of its time. None is there if nobody is trusted.
    ///
    /// OpenSSL takes the first certificate with the right name and stays with it, whatever is above. A stranger can make
    /// one like that for any authority: its name and its key are public. So every other way is tried too.
    fn best(&self, leaf: &X509Ref) -> Option<(End, Vec<X509>)> {
        let chain = self.chain(leaf, &self.others, true)?;
        if !chain.is_empty() {
            return Some((End::Trusted, chain));
        }
        let mut ways = Vec::new();
        for way in self.ways(leaf) {
            let mut others = Stack::new().ok()?;
            for one in way {
                others.push(one.clone()).ok()?;
            }
            ways.push(others);
        }
        for (end, is_timed) in [(End::Trusted, true), (End::OutOfTime, false)] {
            for others in &ways {
                let chain = self.chain(leaf, others, is_timed)?;
                if !chain.is_empty() {
                    return Some((end, chain));
                }
            }
        }
        Some((End::Untrusted, Vec::new()))
    }

    /// Every way from a certificate up to somebody a root has signed, by names and signatures only.
    fn ways(&self, leaf: &X509Ref) -> Vec<Vec<&'a X509>> {
        let others: Vec<_> = self.question.others.iter().map(|one| &one.0).collect();
        let checks = Cell::new(0);
        let is_by = |one: &X509Ref, above: &X509Ref| {
            if above.issued(one) != X509VerifyResult::OK || checks.get() == CHECKS {
                return false;
            }
            checks.set(checks.get() + 1);
            above
                .public_key()
                .is_ok_and(|key| one.verify(&key).unwrap_or(false))
        };
        let roots = self.question.roots;
        let is_by_root = |one: &X509Ref| roots.iter().any(|root| is_by(one, &root.0));

        // From the roots down, so that whoever hangs on nothing costs nothing.
        let is_top: Vec<_> = others.iter().map(|one| is_by_root(one)).collect();
        let mut is_found = is_top.clone();
        let mut above = vec![Vec::new(); others.len()];
        let mut found: Vec<_> = (0..others.len()).filter(|at| is_top[*at]).collect();
        let mut next = 0;
        while let Some(&upper) = found.get(next) {
            next += 1;
            for (at, one) in others.iter().enumerate() {
                if at != upper && is_by(one, others[upper]) {
                    above[at].push(upper);
                    if !std::mem::replace(&mut is_found[at], true) {
                        found.push(at);
                    }
                }
            }
        }

        let mut ways = Vec::new();
        if is_by_root(leaf) {
            ways.push(Vec::new());
        }
        let first = found.iter().filter(|at| is_by(leaf, others[**at]));
        let mut open: Vec<Vec<usize>> = first.map(|at| vec![*at]).collect();
        for _ in 0..STEPS {
            let Some(way) = open.pop() else { break };
            let last = way[way.len() - 1];
            if is_top[last] {
                ways.push(way.iter().map(|at| others[*at]).collect());
                if ways.len() == WAYS {
                    break;
                }
            }
            // The certificate and the root count too.
            if way.len() + 2 < DEPTH {
                let more = above[last].iter().filter(|at| !way.contains(at));
                open.extend(more.map(|at| [&way[..], &[*at]].concat()));
            }
        }
        ways
    }

    /// The certificate and those above it up to a root, or none if there is no root. Without `timed` it does not matter when.
    fn chain(&self, leaf: &X509Ref, others: &Stack<X509>, timed: bool) -> Option<Vec<X509>> {
        let mut param = X509VerifyParam::new().ok()?;
        // A root is who the person or the system calls one, also if somebody else signed it.
        let mut flags = X509VerifyFlags::PARTIAL_CHAIN;
        if timed {
            param.set_time(self.at);
        } else {
            flags |= X509VerifyFlags::NO_CHECK_TIME;
        }
        param.set_flags(flags).ok()?;
        param.set_depth(i32::try_from(DEPTH).ok()?);
        param.set_auth_level(LEVEL);
        let mut store = X509StoreBuilder::new().ok()?;
        for root in self.question.roots {
            store.add_cert(root.0.clone()).ok()?;
        }
        store.set_param(&param).ok()?;
        let mut context = X509StoreContext::new().ok()?;
        let found = context.init(&store.build(), leaf, others, |context| {
            if !context.verify_cert()? {
                return Ok(Vec::new());
            }
            let chain = context.chain();
            let chain = chain.iter().flat_map(|chain| chain.iter());
            Ok(chain.map(ToOwned::to_owned).collect::<Vec<_>>())
        });
        // OpenSSL counts only those between.
        let mut found = found.ok()?;
        if found.len() > DEPTH || !self.is_for_mail(&found) {
            found.clear();
        }
        Some(found)
    }

    /// Whether everybody below the root may be there for mail. Not OpenSSL's own rule for that: it refuses to encrypt for
    /// keys on curves.
    fn is_for_mail(&self, chain: &[X509]) -> bool {
        let purposes = |one: &X509| Purposes::of_certificate(&one.to_der().ok()?).ok();
        // The certificate itself may be a root.
        let below = &chain[..chain.len().saturating_sub(1).max(1).min(chain.len())];
        let is_used_well = |one: Purposes| match self.question.purpose {
            Use::Signs => one.signs(),
            Use::Encrypts => one.wraps_keys() || one.agrees_on_keys(),
        };
        below.first().and_then(purposes).is_some_and(is_used_well)
            && below
                .iter()
                .all(|one| purposes(one).is_some_and(Purposes::for_mail))
    }

    /// What a list says of a certificate. OpenSSL judges whether it is one for it: from the same issuer, signed by it,
    /// and not only for some of its certificates or reasons. `None` if it isn't.
    ///
    /// One that has only what is new since another (a delta list) says nothing: who isn't in it may be in that one. OpenSSL lets
    /// it pass unless it is asked to put the two together.
    fn by_list(
        &self,
        (one, is_authority): (&X509, bool),
        list: &X509Crl,
        above: &Stack<X509>,
        top: &X509,
    ) -> Option<Word> {
        /// `X509_V_ERR_CERT_REVOKED`.
        const REVOKED: i32 = 23;

        let is_of_issuer = one.issuer_name().try_cmp(list.issuer_name());
        if !is_of_issuer.is_ok_and(std::cmp::Ordering::is_eq) || raw::is_only_new(list) {
            return None;
        }
        let judged = || {
            let mut store = X509StoreBuilder::new().ok()?;
            // Which times count is decided below.
            let flags = X509VerifyFlags::PARTIAL_CHAIN
                | X509VerifyFlags::CRL_CHECK
                | X509VerifyFlags::NO_CHECK_TIME;
            store.set_flags(flags).ok()?;
            store.add_cert(top.clone()).ok()?;
            raw::add_list(&mut store, list)?;
            let mut context = X509StoreContext::new().ok()?;
            let found = context.init(&store.build(), one, above, |context| {
                Ok((context.verify_cert()?, context.error().as_raw()))
            });
            found.ok()
        };
        let made = raw::seconds(list.last_update())?;
        let covers = self.covers(one, made, list.next_update().and_then(raw::seconds));
        let word = |(taken, back)| Some(Word { taken, back, made });
        match judged()? {
            (true, _) => word((covers, None)),
            (false, REVOKED) => {
                let CrlStatus::Revoked(entry) = list.get_by_cert(one) else {
                    return word((Taken::Unknown, None));
                };
                let reason = entry.extension::<ReasonCode>().ok().flatten();
                let reason = reason.and_then(|(_, reason)| reason.get_i64().ok());
                let why = match reason {
                    Some(1) => Why::KeyLost,
                    // That of an authority. Of anybody else it only says that whoever stands above is not to be trusted.
                    Some(2) if is_authority => Why::KeyLost,
                    // Its owner has another place, it was replaced, or it is no longer needed.
                    Some(3..=5) => Why::Retired,
                    _ => Why::Other,
                };
                let back = Back {
                    when: raw::seconds(entry.revocation_date()),
                    why,
                };
                word(self.back(back, reason == Some(HELD), covers))
            }
            _ => None,
        }
    }

    /// The same for an answer about one certificate. It has to be from the issuer, or from somebody the issuer chose
    /// for that.
    fn by_answer(
        &self,
        (one, is_authority): (&X509, bool),
        issuer: &X509,
        answer: &[u8],
        above: &Stack<X509>,
        top: &X509,
    ) -> Option<Word> {
        let answer = OcspResponse::from_der(answer).ok()?;
        if answer.status() != OcspResponseStatus::SUCCESSFUL {
            return None;
        }
        let answer = answer.basic().ok()?;
        let store = {
            let mut param = X509VerifyParam::new().ok()?;
            param.set_time(self.now);
            param.set_flags(X509VerifyFlags::PARTIAL_CHAIN).ok()?;
            let mut store = X509StoreBuilder::new().ok()?;
            store.add_cert(top.clone()).ok()?;
            store.set_param(&param).ok()?;
            store.build()
        };
        answer.verify(above, &store, OcspFlag::empty()).ok()?;
        let status = answer.find_status(&*name(one, issuer)?)?;
        let made = raw::general_seconds(status.this_update)?;
        let next = match status.next_update() {
            Some(next) => raw::general_seconds(next)?,
            None => made + ANSWER,
        };
        let covers = self.covers(one, made, Some(next));
        let (taken, back) = match status.status {
            OcspCertStatus::GOOD => (covers, None),
            OcspCertStatus::REVOKED => {
                // As in a list.
                let why = match status.reason {
                    OcspRevokedStatus::KEY_COMPROMISE => Why::KeyLost,
                    OcspRevokedStatus::CA_COMPROMISE if is_authority => Why::KeyLost,
                    OcspRevokedStatus::AFFILIATION_CHANGED
                    | OcspRevokedStatus::STATUS_SUPERSEDED
                    | OcspRevokedStatus::STATUS_CESSATION_OF_OPERATION => Why::Retired,
                    _ => Why::Other,
                };
                let back = Back {
                    when: status.revocation_time.and_then(raw::general_seconds),
                    why,
                };
                let is_held = status.reason == OcspRevokedStatus::STATUS_CERTIFICATE_HOLD;
                self.back(back, is_held, covers)
            }
            _ => (Taken::Unknown, None),
        };
        Some(Word { taken, back, made })
    }

    /// What it is worth that a certificate is not among those taken back, by the times of whoever says so. It has to
    /// be new; and as certificates are left out once they have ended, for one that has, the last word before that.
    fn covers(&self, one: &X509Ref, made: i64, next: Option<i64>) -> Taken {
        let Some(end) = raw::seconds(one.not_after()) else {
            return Taken::Unknown;
        };
        let is_new = next.is_some_and(|next| next + CLOCK >= self.now.min(end));
        if made <= end && made <= self.now + CLOCK && is_new {
            Taken::No
        } else {
            Taken::Unknown
        }
    }

    /// What it is for this use, and what of it is for good. One that was only retired after it was used is as good as any other for
    /// this.
    fn back(&self, back: Back, is_held: bool, otherwise: Taken) -> (Taken, Option<Back>) {
        let Back { when, why } = back;
        let taken = if why == Why::Retired && when.is_some_and(|when| when > self.at) {
            otherwise
        } else {
            Taken::Back { when, why }
        };
        (taken, (!is_held).then_some(back))
    }
}

fn made(words: &[Option<Word>]) -> Vec<Option<i64>> {
    let made = words.iter().map(|word| Some(word.as_ref()?.made));
    made.collect()
}

impl Back {
    /// The worse of two, and of two that are alike the first.
    fn worse(one: Option<Self>, other: Option<Self>) -> Option<Self> {
        match (one, other) {
            (Some(one), Some(other)) if other.why < one.why => Some(other),
            (one, other) => one.or(other),
        }
    }
}

impl Taken {
    /// The worse of two that are known.
    fn or(self, other: Self) -> Self {
        let worth = |one: &Self| match one {
            Self::Unknown => 0,
            Self::No => 1,
            Self::Back { why, .. } => match why {
                Why::Retired => 2,
                Why::Other => 3,
                Why::KeyLost => 4,
            },
        };
        if worth(&other) > worth(&self) {
            other
        } else {
            self
        }
    }
}

fn since_1970(time: SystemTime) -> Option<i64> {
    let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    since.as_secs().try_into().ok()
}

fn is_web(address: &str) -> bool {
    let is_web = |start: &str| {
        let head = address.get(..start.len());
        head.is_some_and(|head| head.eq_ignore_ascii_case(start))
    };
    is_web("http://") || is_web("https://")
}

fn lists_of(one: &X509Ref) -> Vec<String> {
    let mut found = Vec::new();
    for place in one.crl_distribution_points().iter().flatten() {
        let names = place.distpoint().and_then(|name| name.fullname());
        found.extend(
            names
                .iter()
                .flat_map(|names| names.iter())
                .filter_map(|name| {
                    let address = name.uri().filter(|address| is_web(address))?;
                    Some(address.to_owned())
                }),
        );
    }
    found.truncate(ADDRESSES);
    found
}

fn name_of(one: &X509Ref) -> Option<[u8; 32]> {
    let digest = one.digest(MessageDigest::sha256()).ok()?;
    <[u8; 32]>::try_from(&*digest).ok()
}

/// How a certificate is named in a question about it. SHA-1 stands there as a name only, and is what everybody
/// understands.
fn name(one: &X509Ref, issuer: &X509Ref) -> Option<OcspCertId> {
    OcspCertId::from_cert(MessageDigest::sha1(), one, issuer).ok()
}

fn ask(one: &X509Ref, issuer: &X509Ref) -> Option<(String, Vec<u8>)> {
    let addresses = one.ocsp_responders().ok()?;
    let address = addresses.iter().find(|address| is_web(address))?;
    let mut request = OcspRequest::new().ok()?;
    request.add_id(name(one, issuer)?).ok()?;
    Some((address.to_string(), request.to_der().ok()?))
}
