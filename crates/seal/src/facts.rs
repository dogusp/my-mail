//! What the helper found out about signatures and keys: facts, and not yet a verdict.
//!
//! **A helper that a message has taken over can say anything here.** So nothing of it goes further before it was
//! cut to size and cleaned (`Checked`).

use my_mail_cms_envelope::{Capabilities, Digest};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::pgp::{Fingerprint, KeyName, Subkey};

/// The most signatures of one message.
pub(crate) const SIGNATURES: usize = 32;
/// The most certificates in one message.
const CERTIFICATES: usize = 100;
/// The longest certificate.
const CERTIFICATE: usize = 64 * 1024;
/// The most names of one key.
const NAMES: usize = 100;
/// The longest name that is shown, in characters.
const NAME: usize = 200;
/// The most certificates in one chain.
const CHAIN: usize = 8;
/// The most addresses of one certificate.
const ADDRESSES: usize = 10;
/// The longest question about a certificate.
const QUESTION: usize = 4096;
/// The most parts of one key.
const SUBKEYS: usize = 1000;

/// What a signature of S/MIME came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmimeState {
    /// The key made it over this content.
    Fits,
    /// The key made it, over other content.
    OtherContent,
    /// It does not fit the key.
    Wrong,
    /// Made in a way my-mail does not know.
    Unsupported,
    /// The certificate is missing.
    NoCertificate,
}

/// A signature of S/MIME. **Only mathematics so far:** what is still to be found out are the fields of
/// [`SmimeAnswers`](crate::verdict::SmimeAnswers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmimeSignature {
    /// What it came to.
    pub state: SmimeState,
    /// The certificate it was checked with (DER).
    pub certificate: Option<Vec<u8>>,
    /// The kind of its key, and the length in bits.
    pub key: Option<(KeyKind, u32)>,
    /// How the content was hashed, if my-mail knows it.
    pub digest: Option<Digest>,
    /// Nothing but the content was signed, not even that it is mail. Allowed, and unusual.
    pub is_bare: bool,
    /// When it was made, in seconds since 1970, **as the signer says**.
    pub claimed_time: Option<i64>,
    /// What the signer can read, as he says. True only if the signature is in order.
    pub capabilities: Capabilities,
}

/// What a signature of OpenPGP came to. The helper has judged the key too, at the time the signature claims: whether it
/// was for signing, had ended or was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PgpState {
    /// The key made it over this content, and could.
    Fits,
    /// It does not fit the key and this content.
    Wrong,
    /// It fits, but only because it was made over text without regard to how its lines end, and they end in another way
    /// here than when it was signed. A reader of mail sees other lines then: whole paragraphs can be gone.
    OtherLines,
    /// None of the keys that were given made it.
    UnknownKey,
    /// The key was not one that may sign, not then or never: see [`withdrawn`](PgpSignature::withdrawn) and
    /// [`ended`](PgpSignature::ended). Whether it fits was not computed.
    UnfitKey,
    /// The signature itself has a time, and it is over or has not begun.
    OutOfTime,
    /// The hash or the key is too weak to prove anything.
    TooWeak,
    /// It says that it was made for others, and not for us: somebody passed on what was meant for him.
    ForOthers,
    /// It cannot be read, or was made in a way my-mail does not know.
    Unsupported,
}

/// A key that was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Withdrawn {
    /// Since when, in seconds since 1970.
    pub when: Option<i64>,
    /// Why.
    pub why: WhyWithdrawn,
}

/// The kinds of keys in certificates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyKind {
    /// RSA.
    Rsa,
    /// On a curve of NIST's or Brainpool's.
    Curve,
    /// Ed25519 or Ed448.
    Edwards,
    /// Any other, such as DSA. No mail is signed with these any more.
    Other,
}

/// Why a key was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhyWithdrawn {
    /// Somebody else may have it. Then no signature of it counts, however old it says it is. Of a key of OpenPGP also where nobody said
    /// why, and of a certificate only where its issuer says so: then its key is lost in every other certificate with it too.
    Unsafe,
    /// Of a certificate alone: its issuer gave another reason, or none. No signature counts, as with [`Unsafe`](Self::Unsafe), but that
    /// says nothing of another certificate with the same key.
    Other,
    /// Its owner named somebody who may take it back too, and something in his name does so, but his own key is not here
    /// to check it: it may be true or made up by anybody. Until it is checked no signature counts, as with
    /// [`Unsafe`](Self::Unsafe).
    Unchecked,
    /// It was replaced, or is no longer used. What was signed before still counts.
    Retired,
}

/// Whether the chain above a certificate ends at somebody who is trusted for mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Chain {
    /// It does.
    Trusted,
    /// It does not, or breaks off, or somebody in it is not allowed to be there.
    Untrusted,
}

/// Whether the certificates were valid at the time that counts: the earlier of what the signature claims and when the
/// message arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Validity {
    /// They were.
    Valid,
    /// One had ended by then, or had not begun.
    Ended,
    /// Nobody who is trusted is above it, so nobody looked.
    Unknown,
}

/// Whether a certificate or one above it was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Withdrawal {
    /// It was looked up, and was not.
    No,
    /// It was. [`WhyWithdrawn::Retired`] only if that was before the certificate was used.
    Yes(Withdrawn),
    /// It was not looked up, or too long ago. **This is how a message opens**: nobody is asked then.
    NotChecked,
    /// Whoever made it does not say where one could look. Usual for a company's own certificates.
    Nowhere,
}

/// What there is to know of a certificate from those above it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainFacts {
    /// Whether it ends at somebody who is trusted.
    pub chain: Chain,
    /// Whether everything in it was valid.
    pub validity: Validity,
    /// Whether something in it was taken back.
    pub withdrawal: Withdrawal,
    /// Where that can be looked up, for each certificate in it, **the one that was judged first**. Empty if nobody is
    /// trusted: the addresses would be a stranger's then, and asking there would tell him that his message was opened.
    pub places: Vec<Place>,
}

/// One certificate of a chain, and where to look up whether it was taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// Which it is: the SHA-256 of the certificate.
    pub certificate: [u8; 32],
    /// That it was taken back **for good**, by what was given, also if that was only after it was used here. One that is only held
    /// back, which its issuer can allow again, counts in [`ChainFacts::withdrawal`] alone.
    pub withdrawn: Option<Withdrawn>,
    /// Where the issuer has a list. Whoever fetches it says nothing about whom he looks for.
    pub lists: Vec<String>,
    /// Where one can ask about this one certificate, and the bytes to send.
    pub ask: Option<(String, Vec<u8>)>,
    /// When each of the lists that were given was made, in seconds since 1970. `None` for one that says nothing of this
    /// certificate: it isn't by whoever may say it, or is none at all.
    pub by_lists: Vec<Option<i64>>,
    /// The same for the answers that were given.
    pub by_answers: Vec<Option<i64>>,
}

/// A signature of OpenPGP. What is still to be found out are the fields of
/// [`PgpAnswers`](crate::verdict::PgpAnswers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgpSignature {
    /// What it came to.
    pub state: PgpState,
    /// The key as a whole. This is what people compare.
    pub key: Option<Fingerprint>,
    /// Which key the signature names. For [`PgpState::UnknownKey`], to look for it.
    pub named: Option<KeyName>,
    /// How the content was hashed, if my-mail has a name for it.
    pub digest: Option<Digest>,
    /// Whether it was made over text, so that every line end was hashed as CRLF, whatever it is.
    pub is_of_text: bool,
    /// When it was made, in seconds since 1970, **as the signer says**.
    pub claimed_time: Option<i64>,
    /// The addresses that **the key itself** says are its own, and has not taken back. Whether that is true, only
    /// comparing tells.
    pub addresses: Vec<String>,
    /// Whether the key was taken back, by what is known now.
    pub withdrawn: Option<Withdrawn>,
    /// When the key ends or ended, in seconds since 1970.
    pub ended: Option<i64>,
}

/// What is known of a key of OpenPGP by looking at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgpKey {
    /// Its name.
    pub name: Fingerprint,
    /// The names on it that it says are its own: usually `Mara Vogel <mara@example.org>`.
    pub names: Vec<String>,
    /// The addresses in them.
    pub addresses: Vec<String>,
    /// When it was made, in seconds since 1970.
    pub made: i64,
    /// When it ends or ended.
    pub ended: Option<i64>,
    /// Whether it was taken back.
    pub withdrawn: Option<Withdrawn>,
    /// Whether it can sign now.
    pub signs: bool,
    /// Whether a message can be encrypted for it now.
    pub encrypts: bool,
    /// Until when that is or was so: the end of the key, or of its last part for that if it comes sooner. `None` if it has
    /// no end, or no such part.
    pub encrypts_until: Option<i64>,
    /// When the key said so last, by its own signature: when it was made, or renewed.
    pub said: Option<i64>,
    /// Whether it said two things in the same second, one that it is over and one that it is not. Nobody can tell which counts.
    pub is_unclear: bool,
    /// Every part of it that messages may have been encrypted for, also in the past.
    pub subkeys: Vec<Subkey>,
}

/// Facts that were cut to size: no list is longer than it can be, no name holds what is not to be shown.
pub(crate) trait Checked: Sized {
    fn checked(self) -> Option<Self>;
}

impl Checked for Vec<SmimeSignature> {
    fn checked(self) -> Option<Self> {
        let is_good = |one: &SmimeSignature| {
            one.certificate
                .as_ref()
                .is_none_or(|certificate| certificate.len() <= CERTIFICATE)
                // Nothing fits without a certificate and a known hash.
                && (one.state != SmimeState::Fits
                    || (one.certificate.is_some() && one.key.is_some() && one.digest.is_some()))
        };
        (!self.is_empty() && self.len() <= SIGNATURES && self.iter().all(is_good)).then_some(self)
    }
}

impl Checked for ChainFacts {
    fn checked(mut self) -> Option<Self> {
        if self.chain == Chain::Untrusted {
            // Nothing of it counts, and above all nobody is to be asked.
            return Some(Self {
                validity: Validity::Unknown,
                withdrawal: Withdrawal::NotChecked,
                places: Vec::new(),
                ..self
            });
        }
        let is_web = |address: &str| {
            let address = url::Url::parse(address).ok();
            address.is_some_and(|one| matches!(one.scheme(), "http" | "https"))
        };
        // Who says that one was taken back shows who said it, and when: it is written down for good.
        let is_said = |place: &Place| {
            place
                .by_lists
                .iter()
                .chain(&place.by_answers)
                .any(Option::is_some)
        };
        if !(self.places.iter()).all(|place| place.withdrawn.is_none() || is_said(place)) {
            return None;
        }
        for place in &mut self.places {
            place.lists.retain(|one| is_web(one));
            place.lists.truncate(ADDRESSES);
            place.ask = place
                .ask
                .take()
                .filter(|(address, question)| is_web(address) && question.len() <= QUESTION);
        }
        (self.places.len() <= CHAIN).then_some(self)
    }
}

/// What a certificate (DER) is called in [`Place::certificate`].
#[must_use]
pub fn name_of_certificate(der: &[u8]) -> [u8; 32] {
    Sha256::digest(der).into()
}

/// Whether these can be the certificates of one message.
pub(crate) fn are_certificates(list: &[Vec<u8>]) -> bool {
    list.len() <= CERTIFICATES && list.iter().all(|one| one.len() <= CERTIFICATE)
}

impl Checked for Vec<PgpSignature> {
    fn checked(mut self) -> Option<Self> {
        for one in &mut self {
            if one.state == PgpState::Fits && one.key.is_none() {
                return None;
            }
            one.addresses.truncate(NAMES);
            one.addresses
                .retain(|address| Address::read(address).is_some());
        }
        (self.len() <= SIGNATURES).then_some(self)
    }
}

/// Notes which signatures fit other bytes than these. OpenPGP hashes text with every line end as CRLF, also a CR alone,
/// which is no line end for a reader of mail: the hash of what is read has to be the hash of what is there.
pub(crate) fn hold_to(content: &[u8], signatures: &mut [PgpSignature]) {
    let has_mail_lines = || {
        let before = std::iter::once(&0).chain(content);
        let mut ends = before
            .zip(content)
            .filter(|(one, next)| (**one == b'\r') != (**next == b'\n'));
        ends.next().is_none() && content.last() != Some(&b'\r')
    };
    let mut of_text = signatures
        .iter_mut()
        .filter(|one| one.is_of_text && one.state == PgpState::Fits)
        .peekable();
    if of_text.peek().is_some() && !has_mail_lines() {
        of_text.for_each(|one| one.state = PgpState::OtherLines);
    }
}

impl Checked for PgpKey {
    fn checked(mut self) -> Option<Self> {
        self.names.truncate(NAMES);
        for name in &mut self.names {
            *name = clean_name(name);
        }
        self.addresses.truncate(NAMES);
        self.addresses
            .retain(|address| Address::read(address).is_some());
        (self.subkeys.len() <= SUBKEYS).then_some(self)
    }
}

/// A name from a key or a certificate as it may be shown: without line ends and anything that changes how the text
/// around it looks, and at most 200 characters.
#[must_use]
pub fn clean_name(name: &str) -> String {
    let is_shown = |c: &char| {
        !c.is_control()
            && !matches!(c,
                // Direction, invisible characters, and those that belong to nothing.
                '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    // Any kind of space is one plain space, also where something invisible stood between two.
    let plain = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c });
    let plain: String = plain.filter(is_shown).collect();
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    words.chars().take(NAME).collect()
}

/// An address of one person, in a form in which two can be compared.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    local: String,
    domain: String,
}

impl Address {
    /// Reads `mara@example.org`, the address alone. `None` for anything else.
    ///
    /// Domains are the same whatever their case and whether they are written with letters of their language or as the
    /// network has them; so is the part before the `@` in capital letters or not, as nobody tells two people
    /// apart by that.
    #[must_use]
    pub fn read(address: &str) -> Option<Self> {
        let (local, domain) = address.rsplit_once('@')?;
        let is_plain =
            |c: char| !c.is_whitespace() && !c.is_control() && !"<>()[],;:\\\"@".contains(c);
        let fits = !local.is_empty() && address.len() <= 320 && local.chars().all(is_plain);
        if !fits || clean_name(local) != local {
            return None;
        }
        let url::Host::Domain(read) = url::Host::parse(domain).ok()? else {
            return None;
        };
        // An address has one way to be written, but for capital letters and the letters of a language. What the web allows
        // besides (`example%2eorg`, wide letters, invisible ones) could be read as another by whoever checked it.
        let is_same = |(own, read): (&str, &str)| {
            if own.is_ascii() {
                own.eq_ignore_ascii_case(read)
            } else {
                read.starts_with("xn--") && clean_name(own) == own
            }
        };
        let (own, parts) = (domain.split('.'), read.split('.'));
        if own.clone().count() != parts.clone().count() || !own.zip(parts).all(is_same) {
            return None;
        }
        // Lowered here, `JÖRG` would stay another than `jörg`.
        let key = my_mail_model::address_key(address);
        let (local, _) = key.rsplit_once('@')?;
        Some(Self {
            local: local.to_owned(),
            domain: read,
        })
    }
}

impl Address {
    /// What stands before the `@`, in small letters.
    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    /// The domain as the network has it.
    #[must_use]
    pub fn domain(&self) -> &str {
        &self.domain
    }
}

impl std::fmt::Display for Address {
    /// As it is compared: in small letters, the domain as the network has it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}@{}", self.local, self.domain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_change_what_stands_around_it() {
        assert_eq!(clean_name("Mara Vogel"), "Mara Vogel");
        assert_eq!(clean_name(" Mara\r\n\u{2028} Vogel\t"), "Mara Vogel");
        assert_eq!(
            clean_name("Mara\u{202e}legoV\u{0}\u{7}\u{200b}"),
            "MaralegoV"
        );
        assert_eq!(clean_name("Mara \u{202e} \u{200b}"), "Mara");
        assert_eq!(clean_name("Zoë 李"), "Zoë 李");
        assert_eq!(clean_name(&"ä".repeat(300)), "ä".repeat(200));
    }

    #[test]
    fn addresses_are_compared_as_mail_does() {
        let read = |text| Address::read(text).unwrap();
        assert_eq!(read("Mara@Example.org"), read("mara@example.ORG"));
        assert_eq!(read("a@bücher.example"), read("a@xn--bcher-kva.example"));
        assert_eq!(
            read("J\u{d6}RG@example.org"),
            read("jo\u{308}rg@example.org")
        );
        assert_ne!(read("mara@example.org"), read("mara@example.com"));
        // Letters that only look the same are others.
        assert_ne!(read("mara@example.org"), read("m\u{430}ra@example.org"));
        assert_ne!(read("kim@example.org"), read("\u{212a}im@example.org"));
        for bad in [
            "",
            "mara",
            "@example.org",
            "mara@",
            "mara@a b",
            "a b@example.org",
            "Mara <mara@example.org>",
            "a@b@example.org",
            "mara@1.2.3.4",
            // Another way to write an address is another address: whoever made the certificate checked what stands there.
            "mara@example%2eorg",
            "mara@%65xample.org",
            "mara@\u{ff45}xample.org",
            "mara@example\u{3002}org",
            "mara@bücher\u{3002}example",
            "mara@exa\u{ad}mple.org",
            "ma\u{202e}ra@example.org",
            &format!("{}@example.org", "a".repeat(320)),
        ] {
            assert_eq!(Address::read(bad), None, "{bad}");
        }
    }

    fn pgp() -> PgpSignature {
        PgpSignature {
            state: PgpState::Fits,
            key: Some(Fingerprint::V4([1; 20])),
            named: None,
            digest: None,
            is_of_text: false,
            claimed_time: None,
            addresses: vec!["mara@example.org".into(), "x\ny@example.org".into()],
            withdrawn: None,
            ended: None,
        }
    }

    #[test]
    fn what_a_helper_says_is_cut_to_size() {
        let checked = vec![pgp()].checked().unwrap();
        assert_eq!(checked[0].addresses, ["mara@example.org"]);
        let mut nobodys = pgp();
        nobodys.key = None;
        assert_eq!(vec![nobodys].checked(), None);
        assert!(vec![pgp(); SIGNATURES].checked().is_some());
        assert_eq!(vec![pgp(); SIGNATURES + 1].checked(), None);
        let many = vec!["a@example.org".to_owned(); NAMES + 1];
        let mut key = PgpKey {
            name: Fingerprint::V4([1; 20]),
            names: vec!["a\u{202e}b".into(); NAMES + 1],
            addresses: many,
            made: 0,
            ended: None,
            withdrawn: None,
            signs: true,
            encrypts: true,
            encrypts_until: None,
            said: None,
            is_unclear: false,
            subkeys: vec![],
        };
        let read = key.clone().checked().unwrap();
        assert_eq!((read.names.len(), read.addresses.len()), (NAMES, NAMES));
        assert_eq!(read.names[0], "ab");
        let part = Subkey {
            name: Fingerprint::V4([1; 20]),
            algorithm: 1,
        };
        key.subkeys = vec![part; SUBKEYS + 1];
        assert_eq!(key.checked(), None);
    }

    #[test]
    fn a_signature_of_text_fits_only_lines_as_mail_has_them() {
        let after = |content: &[u8], is_of_text, state| {
            let mut one = [PgpSignature {
                state,
                is_of_text,
                ..pgp()
            }];
            hold_to(content, &mut one);
            one[0].state
        };
        for good in [&b""[..], b"a", b"a\r\nb", b"\r\n\r\na\r\n"] {
            assert_eq!(
                after(good, true, PgpState::Fits),
                PgpState::Fits,
                "{good:?}"
            );
        }
        for bad in [
            &b"\n"[..],
            b"\r",
            b"\na",
            b"\ra",
            b"a\rb",
            b"a\nb",
            b"a\r\r\nb",
            b"a\r\n\nb",
            b"a\r\n\r",
        ] {
            assert_eq!(
                after(bad, true, PgpState::Fits),
                PgpState::OtherLines,
                "{bad:?}"
            );
            // Every byte counted there.
            assert_eq!(after(bad, false, PgpState::Fits), PgpState::Fits);
            assert_eq!(after(bad, true, PgpState::Wrong), PgpState::Wrong);
        }
    }

    #[test]
    fn nothing_fits_without_a_certificate_and_a_hash() {
        let good = SmimeSignature {
            state: SmimeState::Fits,
            certificate: Some(vec![1]),
            key: Some((KeyKind::Rsa, 2048)),
            digest: Some(Digest::Sha256),
            is_bare: false,
            claimed_time: None,
            capabilities: Capabilities::default(),
        };
        assert!(vec![good.clone()].checked().is_some());
        let without = |change: fn(&mut SmimeSignature)| {
            let mut one = good.clone();
            change(&mut one);
            vec![one].checked()
        };
        assert_eq!(without(|one| one.certificate = None), None);
        assert_eq!(without(|one| one.key = None), None);
        assert_eq!(without(|one| one.digest = None), None);
        assert_eq!(
            without(|one| one.certificate = Some(vec![0; CERTIFICATE + 1])),
            None
        );
        assert_eq!(Vec::<SmimeSignature>::new().checked(), None);
        assert_eq!(vec![good; SIGNATURES + 1].checked(), None);
        assert!(are_certificates(&vec![vec![1]; CERTIFICATES]));
        assert!(!are_certificates(&vec![vec![1]; CERTIFICATES + 1]));
    }
}
