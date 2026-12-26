//! Email addresses (`local-part@domain`).
//!
//! [`EmailAddress`] is an address checked against the grammar of RFC 5321 (SMTP) with the
//! international extension of RFC 6531 (UTF-8 in both parts), so it is an address a server can
//! deliver to. It is for addresses my-mail relies on: an account's own address, and later the
//! recipients of a message being written. What a received message claims in its headers is shown
//! as written and does not have to parse.
//!
//! **What is accepted**
//! - Whitespace around the address is ignored.
//! - The local part (before the last `@`) is a dot-atom (atoms of letters, digits and
//!   ``!#$%&'*+-/=?^_`{|}~``, or any non-ASCII character, separated by single dots) or a quoted
//!   string (`"john smith"@example.com`), at most 64 bytes.
//! - The domain is one or more labels separated by dots, each 1 to 63 bytes of letters, digits and
//!   hyphens (not at either end of a label) or non-ASCII letters (an internationalised domain
//!   written in Unicode), at most 253 bytes, without a trailing dot.
//! - The whole address is at most 254 bytes (RFC 5321's path limit, without the angle brackets).
//! - Address literals (`user@[192.0.2.1]`) are refused: no mail service my-mail supports hands
//!   them out, and accepting them would only widen what untrusted input can put here.
//! - Invisible characters are refused anywhere in the address: every Unicode
//!   `Default_Ignorable_Code_Point` ([`is_default_ignorable`](crate::is_default_ignorable)), which
//!   includes the bidirectional controls that can make an address read as another one and the
//!   zero-width characters that make two addresses look alike.
//!
//! **Logs.** An address names a person, so it never reaches a log: its `Debug` output is
//! redacted. `Display` and [`EmailAddress::as_str`] give the address, for the interface.
//!
//! **Case.** The local part is kept and compared exactly as given: RFC 5321 leaves its meaning to
//! the receiving server, and some servers do tell `John` from `john`. The domain is
//! case-insensitive everywhere (DNS), so it is stored in lower case; two addresses are equal when
//! their local parts are equal byte for byte and their domains are equal ignoring case.
//!
//! **Whether two are the same person's** is asked with [`address_key`], everywhere: no server my-mail talks to gives
//! `John` and `john` to two people, and a domain can be written in two ways (`münchen.example` is sent as
//! `xn--mnchen-3ya.example`).

use std::fmt;
use std::str::FromStr;

use icu_normalizer::ComposingNormalizerBorrowed;

use crate::account::GMAIL_DOMAINS;
use crate::text::is_default_ignorable;

/// The longest local part, in bytes (RFC 5321, 4.5.3.1.1).
pub const MAX_LOCAL_PART_LEN: usize = 64;
/// The longest domain, in bytes (RFC 1035 without the trailing dot).
pub const MAX_DOMAIN_LEN: usize = 253;
/// The longest domain label, in bytes (RFC 1035).
pub const MAX_LABEL_LEN: usize = 63;
/// The longest address, in bytes (RFC 5321's 256-byte path without its angle brackets).
pub const MAX_ADDRESS_LEN: usize = 254;

/// Why a text is not an email address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseAddressError {
    /// The text is empty, or only whitespace.
    #[error("the address is empty")]
    Empty,
    /// There is no `@`.
    #[error("the address has no @")]
    NoAtSign,
    /// The address is longer than [`MAX_ADDRESS_LEN`] bytes.
    #[error("the address is longer than 254 bytes")]
    TooLong,
    /// Nothing comes before the `@`.
    #[error("the address has nothing before the @")]
    EmptyLocalPart,
    /// The part before the `@` is longer than [`MAX_LOCAL_PART_LEN`] bytes.
    #[error("the part before the @ is longer than 64 bytes")]
    LocalPartTooLong,
    /// The part before the `@` has a character or a dot where none may be.
    #[error("the part before the @ is not valid")]
    InvalidLocalPart,
    /// Nothing comes after the `@`.
    #[error("the address has nothing after the @")]
    EmptyDomain,
    /// The domain is longer than [`MAX_DOMAIN_LEN`] bytes, or one of its labels longer than
    /// [`MAX_LABEL_LEN`].
    #[error("the domain is too long")]
    DomainTooLong,
    /// The domain has a character, a hyphen or a dot where none may be.
    #[error("the domain is not valid")]
    InvalidDomain,
    /// The domain is an address literal (`[192.0.2.1]`), which my-mail does not accept.
    #[error("addresses with an IP address instead of a domain are not supported")]
    DomainLiteral,
    /// The address contains an invisible character (a Unicode default-ignorable code point, such
    /// as a bidirectional control or a zero-width space), which could make it look like another.
    #[error("the address contains an invisible character")]
    InvisibleCharacter,
}

/// A checked email address; see the [module documentation](self) for the rules.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EmailAddress {
    /// `local@domain`, with the domain in lower case.
    text: String,
    /// The index of the `@` that separates the parts in `text`.
    at: usize,
}

impl EmailAddress {
    /// The address as text, `local@domain`, with the domain in lower case.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The part before the `@`, as given (a quoted local part keeps its quotes).
    #[must_use]
    pub fn local_part(&self) -> &str {
        &self.text[..self.at]
    }

    /// The first letter outside ASCII before the `@`, whole where it was written in pieces. Only a server that takes international addresses
    /// (RFC 6531) can send to such an address.
    #[must_use]
    pub fn letter_outside_ascii(&self) -> Option<char> {
        let whole = ComposingNormalizerBorrowed::new_nfc().normalize(self.local_part());
        whole.chars().find(|letter| !letter.is_ascii())
    }

    /// The part after the `@`, in lower case.
    #[must_use]
    pub fn domain(&self) -> &str {
        &self.text[self.at + 1..]
    }

    /// Whether Google delivers both to one mailbox: capitals never count, and in an address it gives to anybody neither do the dots before the
    /// `@`, nor whether it ends in `gmail.com` or `googlemail.com`. In an organisation's addresses dots do count.
    #[must_use]
    pub fn is_same_at_google(&self, other: &Self) -> bool {
        let is_gmail = |one: &Self| GMAIL_DOMAINS.contains(&one.domain());
        if is_gmail(self) && is_gmail(other) {
            let name = |one: &Self| one.local_part().replace('.', "").to_ascii_lowercase();
            return name(self) == name(other);
        }
        address_key(&self.text) == address_key(&other.text)
    }
}

impl FromStr for EmailAddress {
    type Err = ParseAddressError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ParseAddressError::Empty);
        }
        if text.chars().any(is_default_ignorable) {
            return Err(ParseAddressError::InvisibleCharacter);
        }
        let Some(at) = text.rfind('@') else {
            return Err(ParseAddressError::NoAtSign);
        };
        if text.len() > MAX_ADDRESS_LEN {
            return Err(ParseAddressError::TooLong);
        }
        let (local, domain) = (&text[..at], &text[at + 1..]);
        check_local_part(local)?;
        // The domain is checked in the form it is stored in: Unicode lower-casing can lengthen a
        // string (`İ` becomes `i̇`), and the limits hold for what is kept.
        let domain = domain.to_lowercase();
        check_domain(&domain)?;
        if local.len() + 1 + domain.len() > MAX_ADDRESS_LEN {
            return Err(ParseAddressError::TooLong);
        }
        Ok(Self {
            text: format!("{local}@{domain}"),
            at,
        })
    }
}

impl fmt::Display for EmailAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

impl fmt::Debug for EmailAddress {
    /// Redacted: an address names a person and must not reach a log. Use `Display` to show it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("EmailAddress(<redacted>)")
    }
}

/// What an address is compared by, the only way my-mail compares them: in small letters, with the domain as it is sent
/// (`Jo@MÜNCHEN.example` and `jo@xn--mnchen-3ya.example` are the same).
///
/// Something that only looks the same stays another: a name with a Kelvin sign is not the one with a `k`, `munchen` is
/// not `münchen`, and nothing is left out because it is not seen. Any text has a key, and a key is its own key. It is
/// for comparing, never for showing or sending.
#[must_use]
pub fn address_key(address: &str) -> String {
    let Some((local, domain)) = address.rsplit_once('@') else {
        return small(address);
    };
    let mut key = small(local);
    key.push('@');
    match sent_domain(domain) {
        Some(sent) => key.push_str(&sent),
        None => key.push_str(&small(domain)),
    }
    key
}

/// The other ways an address that has `key` can be written in small ASCII letters: what a program finds that looks for the
/// address among those kept as they were written. Nothing for an address of ASCII letters alone, which is written one way.
///
/// Capitals beyond ASCII are tried one by one in up to [`MOST_CAPITALS`] letters, and all together in more.
#[must_use]
pub fn address_spellings(key: &str) -> Vec<String> {
    let read = match key.rsplit_once('@') {
        Some((local, domain)) if is_encoded(domain) => {
            // Nothing when it is no domain.
            let read = url::quirks::domain_to_unicode(domain);
            if read.is_empty() {
                key.to_owned()
            } else {
                format!("{local}@{read}")
            }
        }
        _ => key.to_owned(),
    };
    let capital = |letter: char| {
        let mut capitals = letter.to_uppercase();
        let first = capitals.next()?;
        let is_one = capitals.next().is_none();
        (is_one && first != letter && !letter.is_ascii() && !first.is_ascii()).then_some(first)
    };
    let places = read
        .chars()
        .filter(|letter| capital(*letter).is_some())
        .count();
    let written = |is_capital: &dyn Fn(usize) -> bool| {
        let mut place = 0;
        let letters = read.chars().map(|letter| {
            let Some(capital) = capital(letter) else {
                return letter;
            };
            place += 1;
            if is_capital(place - 1) {
                capital
            } else {
                letter
            }
        });
        letters.collect::<String>()
    };
    let mut all: Vec<String> = if places <= MOST_CAPITALS {
        (0..1_usize << places)
            .map(|which| written(&|place| which >> place & 1 == 1))
            .collect()
    } else {
        vec![written(&|_| false), written(&|_| true)]
    };
    all.retain(|one| one != key && address_key(one) == key);
    all
}

/// How many letters [`address_spellings`] tries as capitals one by one.
const MOST_CAPITALS: usize = 5;

/// Whether a label of `domain` is written as it is sent.
fn is_encoded(domain: &str) -> bool {
    domain.split('.').any(|label| {
        label
            .get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case("xn--"))
    })
}

/// A domain as it is sent, where that is not how it is written; `None` where small letters are all there is to do, and for
/// what is no name of a domain.
fn sent_domain(domain: &str) -> Option<String> {
    if domain.is_ascii() && !is_encoded(domain) {
        return None;
    }
    // The rules for domains read wide, raised and circled letters as the plain ones, an ideographic full stop as a dot, and
    // skip what is not seen: a sender written like that only looks like the real one. `%41` is for addresses on the web.
    let is_name = |letter: char| {
        if letter.is_ascii() {
            letter.is_ascii_alphanumeric() || matches!(letter, '.' | '-' | '_')
        } else {
            !is_lookalike(letter) && !is_default_ignorable(letter) && letter != '\u{3002}'
        }
    };
    let plain = ComposingNormalizerBorrowed::new_nfc().normalize(domain);
    if !domain.chars().all(is_name)
        || ComposingNormalizerBorrowed::new_nfkc().normalize(domain) != plain
    {
        return None;
    }
    match url::Host::parse(domain) {
        Ok(url::Host::Domain(sent)) => Some(sent),
        _ => None,
    }
}

/// Whether this becomes another letter for whoever compares with small or composed letters, without being it: the Kelvin sign and `k`, or the
/// theta of formulas (`\u{3f4}`) and the Greek letter. As a small letter it would be one of a domain, which has another key.
fn is_lookalike(letter: char) -> bool {
    if letter.is_ascii() {
        return false;
    }
    let composed = ComposingNormalizerBorrowed::new_nfc();
    let compatible = ComposingNormalizerBorrowed::new_nfkc();
    let is_plain = |text: &str| compatible.normalize(text) == composed.normalize(text);
    let small: String = letter.to_lowercase().collect();
    let mut own = [0; 4];
    let own = &*letter.encode_utf8(&mut own);
    small.is_ascii() || composed.normalize(own).is_ascii() || (is_plain(&small) && !is_plain(own))
}

/// `text` in small letters and composed; what only looks like another letter stays what it is.
fn small(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    let mut key = String::with_capacity(text.len());
    for part in text.split_inclusive(is_lookalike) {
        let lookalike = part.chars().next_back().filter(|last| is_lookalike(*last));
        let plain = &part[..part.len() - lookalike.map_or(0, char::len_utf8)];
        let composed = nfc.normalize(plain);
        let lowered: String = composed.chars().flat_map(char::to_lowercase).collect();
        key.push_str(&nfc.normalize(&lowered));
        key.extend(lookalike);
    }
    key
}

/// `atext` of RFC 5322 plus RFC 6531's non-ASCII characters (but no control or space characters,
/// which are never part of an atom).
fn is_atom_char(character: char) -> bool {
    if character.is_ascii() {
        character.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(character)
    } else {
        !character.is_control() && !character.is_whitespace()
    }
}

/// `qtextSMTP` of RFC 5321 plus RFC 6531's non-ASCII characters.
fn is_quoted_text_char(character: char) -> bool {
    if character.is_ascii() {
        matches!(character, ' '..='~') && character != '"' && character != '\\'
    } else {
        !character.is_control()
    }
}

fn check_local_part(local: &str) -> Result<(), ParseAddressError> {
    if local.is_empty() {
        return Err(ParseAddressError::EmptyLocalPart);
    }
    if local.len() > MAX_LOCAL_PART_LEN {
        return Err(ParseAddressError::LocalPartTooLong);
    }
    if let Some(inner) = local.strip_prefix('"') {
        let Some(inner) = inner.strip_suffix('"') else {
            return Err(ParseAddressError::InvalidLocalPart);
        };
        check_quoted_content(inner)
    } else if local
        .split('.')
        .all(|atom| !atom.is_empty() && atom.chars().all(is_atom_char))
    {
        Ok(())
    } else {
        Err(ParseAddressError::InvalidLocalPart)
    }
}

/// The inside of a quoted local part: quoted text and quoted pairs (`\` and a printable ASCII
/// character or space), at least one character.
fn check_quoted_content(inner: &str) -> Result<(), ParseAddressError> {
    if inner.is_empty() {
        return Err(ParseAddressError::InvalidLocalPart);
    }
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        let valid = if character == '\\' {
            characters
                .next()
                .is_some_and(|escaped| matches!(escaped, ' '..='~'))
        } else {
            is_quoted_text_char(character)
        };
        if !valid {
            return Err(ParseAddressError::InvalidLocalPart);
        }
    }
    Ok(())
}

fn check_domain(domain: &str) -> Result<(), ParseAddressError> {
    if domain.is_empty() {
        return Err(ParseAddressError::EmptyDomain);
    }
    if domain.starts_with('[') {
        return Err(ParseAddressError::DomainLiteral);
    }
    if domain.len() > MAX_DOMAIN_LEN {
        return Err(ParseAddressError::DomainTooLong);
    }
    for label in domain.split('.') {
        if label.len() > MAX_LABEL_LEN {
            return Err(ParseAddressError::DomainTooLong);
        }
        let valid = !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|character| {
                if character.is_ascii() {
                    character.is_ascii_alphanumeric() || character == '-'
                } else {
                    // Letters and the marks that combine with them (scripts such as Devanagari
                    // need the marks); never punctuation, symbols, spaces or controls.
                    character.is_alphanumeric() || is_combining_mark(character)
                }
            });
        if !valid {
            return Err(ParseAddressError::InvalidDomain);
        }
    }
    Ok(())
}

/// The combining-mark blocks of the scripts in common use in internationalised domains. The
/// standard library has no general-category lookup; these blocks hold the marks (`Mn`, `Mc`) that
/// IDNA allows and that `char::is_alphanumeric` does not count.
fn is_combining_mark(character: char) -> bool {
    matches!(character,
        '\u{0300}'..='\u{036F}'   // Combining Diacritical Marks
        | '\u{0483}'..='\u{0487}' // Cyrillic
        | '\u{0591}'..='\u{05C7}' // Hebrew
        | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06ED}' // Arabic
        | '\u{0900}'..='\u{0903}' | '\u{093A}'..='\u{094F}' | '\u{0951}'..='\u{0957}' | '\u{0962}'..='\u{0963}' // Devanagari
        | '\u{0981}'..='\u{0983}' | '\u{09BC}'..='\u{09D7}' // Bengali
        | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' // Thai
        | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' // Combining Diacritical Marks Extended and Supplement
        | '\u{3099}'..='\u{309A}' // Japanese kana voicing marks
    )
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn google_has_one_mailbox_for_several_spellings() {
        let is_same = |one: &str, other: &str| {
            let read = |text: &str| text.parse::<EmailAddress>().unwrap();
            assert_eq!(
                read(one).is_same_at_google(&read(other)),
                read(other).is_same_at_google(&read(one))
            );
            read(one).is_same_at_google(&read(other))
        };
        assert!(is_same("ann.lee@gmail.com", "AnnLee@googlemail.com"));
        assert!(is_same("ann.lee@example.com", "Ann.Lee@Example.com"));
        assert!(is_same(
            "ann@m\u{fc}nchen.example",
            "Ann@xn--mnchen-3ya.example"
        ));
        assert!(!is_same("ann@m\u{fc}nchen.example", "ann@munchen.example"));
        assert!(!is_same("ann.lee@example.com", "annlee@example.com"));
        assert!(!is_same("ann.lee@gmail.com", "ann.lea@gmail.com"));
        assert!(!is_same("ann.lee@gmail.com", "ann.lee@example.com"));
    }

    fn parse(text: &str) -> Result<EmailAddress, ParseAddressError> {
        text.parse()
    }

    #[test]
    fn plain_addresses_parse_into_their_parts() {
        let address = parse("someone@example.com").unwrap();
        assert_eq!(address.local_part(), "someone");
        assert_eq!(address.domain(), "example.com");
        assert_eq!(address.as_str(), "someone@example.com");
        assert_eq!(address.to_string(), "someone@example.com");
    }

    #[test]
    fn debug_output_never_shows_the_address() {
        let address = parse("someone.private@example.com").unwrap();
        let shown = format!("{address:?} {address:#?}");
        assert!(!shown.contains("someone"), "{shown}");
        assert!(!shown.contains("example"), "{shown}");
        assert_eq!(format!("{address:?}"), "EmailAddress(<redacted>)");
        // Display is for the interface and keeps it.
        assert_eq!(address.to_string(), "someone.private@example.com");
    }

    #[test]
    fn invisible_characters_are_refused_anywhere() {
        for invisible in [
            '\u{202E}',
            '\u{202A}',
            '\u{2066}',
            '\u{2069}',
            '\u{200B}',
            '\u{200C}',
            '\u{200D}',
            '\u{2060}',
            '\u{FEFF}',
            '\u{061C}',
            '\u{200E}',
            '\u{200F}',
            '\u{00AD}',
            '\u{3164}',
            '\u{FE0F}',
            '\u{E0041}',
        ] {
            for text in [
                format!("some{invisible}one@example.com"),
                format!("someone@exam{invisible}ple.com"),
                format!("\"quoted{invisible}\"@example.com"),
                format!("{invisible}someone@example.com"),
                format!("someone@example.com{invisible}"),
            ] {
                assert_eq!(
                    parse(&text),
                    Err(ParseAddressError::InvisibleCharacter),
                    "U+{:04X} in {text:?}",
                    u32::from(invisible)
                );
            }
        }
    }

    #[test]
    fn the_addresses_microsoft_hands_out_parse() {
        for text in [
            // The shapes only; every domain is a reserved example (RFC 2606).
            "first.last@tenant.example.com",
            "first.last+tag@example.com",
            // A guest's user principal name.
            "guest_example.org#EXT#@tenant.example.com",
            "o'brien@example.org",
            "a@b",
        ] {
            assert_eq!(parse(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn whitespace_around_the_address_is_ignored() {
        assert_eq!(
            parse("  someone@example.com\n").unwrap().as_str(),
            "someone@example.com"
        );
    }

    #[test]
    fn the_domain_is_lower_cased_and_the_local_part_kept() {
        let address = parse("John.Smith@Example.COM").unwrap();
        assert_eq!(address.local_part(), "John.Smith");
        assert_eq!(address.domain(), "example.com");
        assert_eq!(address, parse("John.Smith@example.com").unwrap());
        assert_ne!(address, parse("john.smith@example.com").unwrap());
    }

    #[test]
    fn international_addresses_parse() {
        let address = parse("用户@例子.测试").unwrap();
        assert_eq!(address.domain(), "例子.测试");
        let address = parse("José@BÜCHER.example").unwrap();
        assert_eq!(address.local_part(), "José");
        assert_eq!(address.domain(), "bücher.example");
        // A Devanagari domain needs its combining vowel signs.
        assert!(parse("user@उदाहरण.परीक्षा").is_ok());
        assert!(parse("user@xn--bcher-kva.example").is_ok());
    }

    #[test]
    fn the_letter_a_server_may_not_take_is_named() {
        let letter = |text: &str| parse(text).unwrap().letter_outside_ascii();
        assert_eq!(letter("jörg@example.net"), Some('ö'));
        assert_eq!(letter("jo\u{308}rg@example.net"), Some('ö'));
        assert_eq!(letter("jorg@example.net"), None);
        // The domain has a spelling that every server takes.
        assert_eq!(letter("jorg@bücher.example"), None);
    }

    #[test]
    fn quoted_local_parts_parse() {
        for text in [
            "\"john smith\"@example.com",
            "\"a@b\"@example.com",
            "\"quote\\\"inside\"@example.com",
            "\"back\\\\slash\"@example.com",
            "\"ünïcode\"@example.com",
        ] {
            let address = parse(text).unwrap();
            assert_eq!(address.as_str(), text);
        }
        assert_eq!(
            parse("\"a@b\"@example.com").unwrap().local_part(),
            "\"a@b\""
        );
    }

    #[test]
    fn each_kind_of_mistake_has_its_error() {
        let cases: &[(&str, ParseAddressError)] = &[
            ("", ParseAddressError::Empty),
            ("   ", ParseAddressError::Empty),
            ("someone.example.com", ParseAddressError::NoAtSign),
            ("@example.com", ParseAddressError::EmptyLocalPart),
            ("someone@", ParseAddressError::EmptyDomain),
            (".someone@example.com", ParseAddressError::InvalidLocalPart),
            ("someone.@example.com", ParseAddressError::InvalidLocalPart),
            ("some..one@example.com", ParseAddressError::InvalidLocalPart),
            ("some one@example.com", ParseAddressError::InvalidLocalPart),
            ("some(one)@example.com", ParseAddressError::InvalidLocalPart),
            (
                "some\u{7}one@example.com",
                ParseAddressError::InvalidLocalPart,
            ),
            (
                "some\u{85}one@example.com",
                ParseAddressError::InvalidLocalPart,
            ),
            ("a@b@example.com", ParseAddressError::InvalidLocalPart),
            ("\"\"@example.com", ParseAddressError::InvalidLocalPart),
            ("\"open@example.com", ParseAddressError::InvalidLocalPart),
            (
                "\"bad\"quote\"@example.com",
                ParseAddressError::InvalidLocalPart,
            ),
            (
                "\"trailing\\\"@example.com",
                ParseAddressError::InvalidLocalPart,
            ),
            (
                "\"tab\\\t\"@example.com",
                ParseAddressError::InvalidLocalPart,
            ),
            (
                "\"bell\u{7}\"@example.com",
                ParseAddressError::InvalidLocalPart,
            ),
            ("someone@[192.0.2.1]", ParseAddressError::DomainLiteral),
            (
                "someone@[IPv6:2001:db8::1]",
                ParseAddressError::DomainLiteral,
            ),
            ("someone@example..com", ParseAddressError::InvalidDomain),
            ("someone@.example.com", ParseAddressError::InvalidDomain),
            ("someone@example.com.", ParseAddressError::InvalidDomain),
            ("someone@-example.com", ParseAddressError::InvalidDomain),
            ("someone@example-.com", ParseAddressError::InvalidDomain),
            ("someone@exa_mple.com", ParseAddressError::InvalidDomain),
            ("someone@exa mple.com", ParseAddressError::InvalidDomain),
            ("someone@example.com>", ParseAddressError::InvalidDomain),
            (
                "someone@exa\u{2603}mple.com",
                ParseAddressError::InvalidDomain,
            ),
            (
                "someone@exam\u{200b}ple.com",
                ParseAddressError::InvisibleCharacter,
            ),
        ];
        for (text, error) in cases {
            assert_eq!(parse(text), Err(*error), "{text:?}");
        }
    }

    #[test]
    fn length_limits_are_enforced_at_their_boundaries() {
        let local_64 = "a".repeat(MAX_LOCAL_PART_LEN);
        assert!(parse(&format!("{local_64}@example.com")).is_ok());
        assert_eq!(
            parse(&format!("{local_64}a@example.com")),
            Err(ParseAddressError::LocalPartTooLong)
        );

        let label_63 = "b".repeat(MAX_LABEL_LEN);
        assert!(parse(&format!("a@{label_63}.com")).is_ok());
        assert_eq!(
            parse(&format!("a@{label_63}b.com")),
            Err(ParseAddressError::DomainTooLong)
        );

        // Four labels of 63 and one of 1: 4 * 63 + 1 + 4 dots = 257 bytes, over 253.
        let long_domain = format!("{label_63}.{label_63}.{label_63}.{label_63}.c");
        assert_eq!(
            parse(&format!("a@{long_domain}")),
            Err(ParseAddressError::TooLong)
        );
        // A domain of exactly 253 bytes, with a one-byte local part: 255 bytes in all.
        let domain_253 = format!("{label_63}.{label_63}.{label_63}.{}", "c".repeat(61));
        assert_eq!(domain_253.len(), MAX_DOMAIN_LEN);
        assert_eq!(
            parse(&format!("a@{domain_253}")),
            Err(ParseAddressError::TooLong)
        );
        // 254 bytes in all is the longest address.
        let domain_252 = format!("{label_63}.{label_63}.{label_63}.{}", "c".repeat(60));
        let longest = format!("a@{domain_252}");
        assert_eq!(longest.len(), MAX_ADDRESS_LEN);
        assert!(parse(&longest).is_ok());
    }

    #[test]
    fn a_domain_over_253_bytes_is_too_long_even_in_a_short_address() {
        assert_eq!(
            check_domain(&"a.".repeat(127)[..253]),
            Ok(()),
            "253 bytes are allowed"
        );
        assert_eq!(
            check_domain(&format!("{}a", "a.".repeat(127))),
            Err(ParseAddressError::DomainTooLong)
        );
    }

    #[test]
    fn the_limits_hold_for_the_lower_cased_domain() {
        // U+0130 (İ, 2 bytes) lower-cases to "i̇" (3 bytes).
        assert!(parse(&format!("a@{}", "\u{130}".repeat(21))).is_ok());
        assert_eq!(
            parse(&format!("a@{}", "\u{130}".repeat(22))),
            Err(ParseAddressError::DomainTooLong),
            "44 bytes as written, 66 in lower case"
        );
        let label = "\u{130}".repeat(20);
        let address = format!("{}@{label}.{label}.{label}.{label}", "a".repeat(60));
        assert!(address.len() <= MAX_ADDRESS_LEN, "224 bytes as written");
        assert_eq!(
            parse(&address),
            Err(ParseAddressError::TooLong),
            "304 in lower case"
        );
    }

    #[test]
    fn errors_say_what_is_wrong() {
        let all = [
            (ParseAddressError::Empty, "the address is empty"),
            (ParseAddressError::NoAtSign, "the address has no @"),
            (
                ParseAddressError::TooLong,
                "the address is longer than 254 bytes",
            ),
            (
                ParseAddressError::EmptyLocalPart,
                "the address has nothing before the @",
            ),
            (
                ParseAddressError::LocalPartTooLong,
                "the part before the @ is longer than 64 bytes",
            ),
            (
                ParseAddressError::InvalidLocalPart,
                "the part before the @ is not valid",
            ),
            (
                ParseAddressError::EmptyDomain,
                "the address has nothing after the @",
            ),
            (ParseAddressError::DomainTooLong, "the domain is too long"),
            (ParseAddressError::InvalidDomain, "the domain is not valid"),
            (
                ParseAddressError::DomainLiteral,
                "addresses with an IP address instead of a domain are not supported",
            ),
            (
                ParseAddressError::InvisibleCharacter,
                "the address contains an invisible character",
            ),
        ];
        for (error, text) in all {
            assert_eq!(error.to_string(), text);
        }
    }

    proptest! {
        #[test]
        fn parsing_never_panics_and_keeps_its_promises(text in any::<String>()) {
            if let Ok(address) = parse(&text) {
                prop_assert!(address.as_str().len() <= MAX_ADDRESS_LEN);
                prop_assert!(address.local_part().len() <= MAX_LOCAL_PART_LEN);
                prop_assert!(address.domain().len() <= MAX_DOMAIN_LEN);
                prop_assert_eq!(address.domain(), address.domain().to_lowercase());
                prop_assert_eq!(parse(address.as_str()), Ok(address.clone()));
                prop_assert!(!address.as_str().chars().any(is_default_ignorable));
            }
        }

        #[test]
        fn address_like_text_never_panics(
            local in "[a-zA-Z0-9.\"\\\\ @!#~é]{0,70}",
            domain in "[a-zA-Z0-9.\\-\\[\\]_é]{0,70}",
        ) {
            let _ = parse(&format!("{local}@{domain}"));
        }

        #[test]
        fn dot_atom_addresses_round_trip_with_a_lower_case_domain(
            local in "[a-zA-Z0-9!#$%&'*+/=?^_`{|}~-]{1,20}(\\.[a-zA-Z0-9_-]{1,10}){0,3}",
            labels in proptest::collection::vec("[a-zA-Z0-9]([a-zA-Z0-9-]{0,20}[a-zA-Z0-9])?", 1..5),
        ) {
            let domain = labels.join(".");
            let address = parse(&format!("{local}@{domain}")).unwrap();
            prop_assert_eq!(address.local_part(), local.as_str());
            prop_assert_eq!(address.domain(), domain.to_lowercase());
            let shouted = parse(&format!("{local}@{}", domain.to_uppercase())).unwrap();
            prop_assert_eq!(shouted, address);
        }
    }

    #[test]
    fn an_address_is_the_same_however_it_is_written() {
        for (one, other) in [
            ("Jo@Example.COM", "jo@example.com"),
            ("jo@m\u{fc}nchen.example", "jo@xn--mnchen-3ya.example"),
            ("JO@M\u{dc}NCHEN.Example", "jo@XN--MNCHEN-3YA.example"),
            // With the accent as a letter of its own.
            ("jo@mu\u{308}nchen.example", "jo@m\u{fc}nchen.example"),
            ("j\u{f6}rg@example.com", "J\u{d6}RG@example.com"),
            ("ju\u{308}rg@example.com", "J\u{dc}RG@example.com"),
        ] {
            assert_eq!(address_key(one), address_key(other), "{one} {other}");
        }
        assert_eq!(
            address_key("Jo@M\u{fc}nchen.example"),
            "jo@xn--mnchen-3ya.example"
        );
        assert_eq!(address_key(""), "");
        assert_eq!(address_key("No Address"), "no address");
    }

    #[test]
    fn what_only_looks_the_same_is_another_address() {
        for (one, other) in [
            ("jo@munchen.example", "jo@m\u{fc}nchen.example"),
            ("jo@munchen.example", "jo@xn--mnchen-3ya.example"),
            // The Kelvin sign, a Cyrillic "a", dotted and dotless i, wide and circled letters, another full stop.
            ("kim@example.com", "\u{212a}im@example.com"),
            ("kim@example.com", "kim@\u{212a}.example.com"),
            ("kim@k.example", "kim@\u{212a}.example"),
            // The theta of formulas, whose small letter is the Greek one.
            ("jo@\u{3b8}.example", "jo@\u{3f4}.example"),
            ("jo@\u{398}.example", "jo@\u{3f4}.example"),
            ("\u{3b8}@example.com", "\u{3f4}@example.com"),
            ("ada@example.com", "\u{430}da@example.com"),
            ("ada@example.com", "ada@ex\u{430}mple.com"),
            ("ali@example.com", "al\u{131}@example.com"),
            ("ali@example.com", "AL\u{130}@example.com"),
            ("ali@site.example", "ali@S\u{130}TE.example"),
            ("ada@example.com", "ada@\u{ff45}xample.com"),
            ("ada@example.com", "ada@\u{24d4}xample.com"),
            ("ada@example.com", "ada@example\u{3002}com"),
            ("ada@example.com", "ada@example\u{ff0e}com"),
            ("ada@example.com", "ada@exam\u{200b}ple.com"),
            ("ada@example.com", "ada@%65xample.com"),
            ("ada@stra\u{df}e.example", "ada@strasse.example"),
            ("ada@example.com", "ada@example.com.example"),
            ("ada@example.com", "ada @example.com"),
        ] {
            assert_ne!(address_key(one), address_key(other), "{one} {other}");
        }
    }

    #[test]
    fn an_address_kept_as_it_was_written_is_found_by_its_key() {
        assert_eq!(address_spellings("jo@example.com"), Vec::<String>::new());
        for (key, written) in [
            ("jo@xn--mnchen-3ya.example", "jo@m\u{fc}nchen.example"),
            ("jo@xn--mnchen-3ya.example", "jo@m\u{dc}nchen.example"),
            ("j\u{f6}rg@example.com", "j\u{d6}rg@example.com"),
            (
                "j\u{f6}rg@xn--mnchen-3ya.example",
                "j\u{f6}rg@m\u{dc}nchen.example",
            ),
        ] {
            assert!(
                address_spellings(key).contains(&written.to_owned()),
                "{written}"
            );
        }
        // Too many letters to try each: all of them small, and all of them capitals.
        let many = "\u{e4}".repeat(MOST_CAPITALS + 1);
        let key = address_key(&format!("{many}@xn--mnchen-3ya.example"));
        assert_eq!(address_spellings(&key).len(), 2);
        // No domain behind it.
        assert_eq!(address_spellings("jo@xn--a"), Vec::<String>::new());
    }

    #[test]
    fn the_key_of_a_key_is_the_key_for_every_letter() {
        // Greek capital theta and what looks like it: found in review, as a choice for such a sender was tried for ever.
        assert_eq!(
            address_key("jo@\u{398}.example"),
            address_key("jo@\u{3b8}.example")
        );
        assert_eq!(address_key("Jo@\u{3f4}.Example"), "jo@\u{3f4}.example");
        // A letter that is what it is in every form can only be in trouble beside others, which the next test looks for.
        let changes = |letter: &char| {
            let mut own = [0; 4];
            let own = &*letter.encode_utf8(&mut own);
            !letter.to_lowercase().eq([*letter])
                || ComposingNormalizerBorrowed::new_nfkc().normalize(own) != own
        };
        let mut seen = 0;
        for letter in ('\u{80}'..=char::MAX).filter(changes) {
            seen += 1;
            for address in [
                format!("jo@{letter}.example"),
                format!("jo@a{letter}\u{fc}.example"),
                format!("{letter}\u{308}@example.com"),
            ] {
                let key = address_key(&address);
                assert_eq!(address_key(&key), key, "U+{:04X}", u32::from(letter));
            }
        }
        assert!(seen > 1_000, "{seen}");
    }

    proptest! {
        #[test]
        fn the_key_of_a_domains_key_is_the_key(
            labels in proptest::collection::vec(
                "(xn--)?([A-Za-z0-9-]|\\p{L}|\\p{M}|[\u{3f4}\u{398}\u{3b8}\u{212a}\u{212b}\u{2126}\u{130}\u{1e9e}\u{3002}]){1,8}",
                1..4,
            ),
        ) {
            let key = address_key(&format!("jo@{}", labels.join(".")));
            prop_assert_eq!(&address_key(&key), &key);
        }

        #[test]
        fn a_key_is_its_own_key_and_its_spellings_are_the_same_address(text in "\\PC{0,20}(@(xn--)?\\PC{0,20})?") {
            let key = address_key(&text);
            prop_assert_eq!(&address_key(&key), &key);
            for spelling in address_spellings(&key) {
                prop_assert_eq!(&address_key(&spelling), &key);
            }
        }

        #[test]
        fn what_was_kept_the_old_way_is_found(
            local in "[a-zA-Z\u{e4}\u{f6}\u{c4}\u{434}]{1,3}", domain in "[a-z\u{e4}\u{f6}\u{fc}]{1,8}", capital in any::<bool>(),
        ) {
            let domain = if capital { domain.to_uppercase() } else { domain };
            let written = format!("{local}@{domain}.example").to_ascii_lowercase();
            let key = address_key(&written);
            let count = written.chars().filter(|letter| !letter.is_ascii()).count();
            prop_assert!(count > MOST_CAPITALS || key == written || address_spellings(&key).contains(&written));
        }
    }
}
