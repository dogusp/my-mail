//! The people a message goes to.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::{
    DisplayName, EmailAddress, Mailbox, ParseAddressError, address_key, is_default_ignorable,
};

use crate::address_list;

/// A person or a list a message can be sent to, or the address it is sent from.
///
/// Its `Debug` output shows neither the name nor the address; [`Display`](fmt::Display) writes both
/// the way a header does (`"Weber, Mara" <mara@example.com>`), which reads back as the same
/// recipient.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Recipient {
    name: DisplayName,
    address: EmailAddress,
}

impl Recipient {
    /// A recipient. A name that only repeats the address is no name, and quotes around a name
    /// (`'Mara'`, as Outlook writes them) are not part of it.
    #[must_use]
    pub fn new(name: &str, address: EmailAddress) -> Self {
        let mut name = DisplayName::new(name);
        while let Some(inner) = name
            .as_str()
            .strip_prefix('\'')
            .and_then(|rest| rest.strip_suffix('\''))
        {
            name = DisplayName::new(inner);
        }
        if name.as_str().eq_ignore_ascii_case(address.as_str()) {
            name = DisplayName::default();
        }
        Self { name, address }
    }

    /// The name, possibly empty.
    #[must_use]
    pub const fn name(&self) -> &DisplayName {
        &self.name
    }

    /// The address.
    #[must_use]
    pub const fn address(&self) -> &EmailAddress {
        &self.address
    }

    /// The name, or the address when there is none or when the name looks like another one
    /// (`ceo@example.com <x@evil.example>`): what a chip shows. Whoever sends a message chooses the
    /// name in it, and an answer must not seem to go to somebody it does not go to.
    #[must_use]
    pub fn label(&self) -> &str {
        if self.name.is_empty() || self.name.looks_like_address() {
            self.address.as_str()
        } else {
            self.name.as_str()
        }
    }

    /// What tells two addresses apart: the address without regard to case, its domain in the form
    /// DNS uses (`bücher.example` and `xn--bcher-kva.example` are one). RFC 5321 lets a server tell
    /// `Mara` from `mara`; none that people use does. The part before the `@` is compared as everywhere ([`address_key`]); the
    /// domain is the one the message is sent to.
    #[must_use]
    pub fn key(&self) -> AddressKey {
        AddressKey::of(&self.address)
    }
}

impl From<EmailAddress> for Recipient {
    fn from(address: EmailAddress) -> Self {
        Self::new("", address)
    }
}

impl fmt::Display for Recipient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.name.as_str();
        if name.is_empty() {
            return write!(formatter, "{}", self.address);
        }
        // An RFC 5322 phrase without quotes; anything else is quoted.
        let plain = name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '!' | '&' | '+'));
        if plain {
            return write!(formatter, "{name} <{}>", self.address);
        }
        formatter.write_str("\"")?;
        for c in name.chars() {
            if matches!(c, '"' | '\\') {
                formatter.write_str("\\")?;
            }
            write!(formatter, "{c}")?;
        }
        write!(formatter, "\" <{}>", self.address)
    }
}

/// What tells two addresses apart; see [`Recipient::key`].
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AddressKey(String);

impl AddressKey {
    fn of(address: &EmailAddress) -> Self {
        let mut key = address_key(&format!("{}@", address.local_part()));
        key.push_str(&ascii_domain(address).unwrap_or_else(|| address.domain().to_owned()));
        Self(key)
    }
}

impl fmt::Debug for AddressKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AddressKey(<redacted>)")
    }
}

/// Whether [`DisplayName`] holds all of `name`.
fn fits(name: &str) -> bool {
    let letters = |text: &str| {
        let is_letter =
            |c: &char| !(c.is_whitespace() || c.is_control() || is_default_ignorable(*c));
        text.chars().filter(is_letter).count()
    };
    letters(DisplayName::new(name).as_str()) == letters(name)
}

/// The domain in the form DNS uses, or `None` when no such domain can exist.
fn ascii_domain(address: &EmailAddress) -> Option<String> {
    idna::domain_to_ascii(address.domain())
        .ok()
        .filter(|domain| !domain.is_empty())
}

/// Why a text in a recipient field is no recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RecipientProblem {
    /// It is not an address.
    #[error(transparent)]
    Address(#[from] ParseAddressError),
    /// The internationalised domain has letters or combinations no domain may have (IDNA 2008,
    /// UTS 46).
    #[error("the domain is not a possible internationalised domain")]
    Domain,
}

/// What stands in a recipient field: someone the message can go to, or a text that is no address
/// and has to be corrected first.
#[derive(Clone, PartialEq, Eq)]
pub enum RecipientEntry {
    /// A recipient.
    Valid(Recipient),
    /// Not an address. It stays as it was typed, so it can be corrected; it is never sent to and
    /// never dropped without a word.
    Invalid(InvalidRecipient),
}

/// A text that is no address.
#[derive(Clone, PartialEq, Eq)]
pub struct InvalidRecipient {
    text: String,
    problem: RecipientProblem,
}

impl InvalidRecipient {
    /// The text, on one line.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What is wrong with it.
    #[must_use]
    pub const fn problem(&self) -> RecipientProblem {
        self.problem
    }
}

impl RecipientEntry {
    /// The entry for `address` with `name`; `whole` is what stands in the field when it is no
    /// address.
    ///
    /// A name longer than [`DisplayName`] holds is none: cut, it would no longer say what was typed. Then `whole` stays, to be
    /// corrected.
    pub(crate) fn new(name: &str, address: &str, whole: &str) -> Self {
        let (name, address) = if fits(name) {
            (name, address)
        } else {
            ("", whole)
        };
        let problem = match address.parse::<EmailAddress>() {
            Ok(address) if ascii_domain(&address).is_some() => {
                return Self::Valid(Recipient::new(name, address));
            }
            Ok(_) => RecipientProblem::Domain,
            Err(error) => error.into(),
        };
        let words = whole
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>();
        Self::Invalid(InvalidRecipient {
            text: words.join(" "),
            problem,
        })
    }

    /// The recipient, when it is one.
    #[must_use]
    pub const fn recipient(&self) -> Option<&Recipient> {
        match self {
            Self::Valid(recipient) => Some(recipient),
            Self::Invalid(_) => None,
        }
    }

    /// What a chip shows.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Valid(recipient) => recipient.label(),
            Self::Invalid(invalid) => invalid.text(),
        }
    }
}

impl From<Recipient> for RecipientEntry {
    fn from(recipient: Recipient) -> Self {
        Self::Valid(recipient)
    }
}

impl From<&Mailbox> for RecipientEntry {
    /// Someone a received message names. What it claims can be no address (Exchange sends internal
    /// ones such as `/o=…/cn=…`).
    fn from(mailbox: &Mailbox) -> Self {
        let address = mailbox.address.as_str();
        let whole = if address.is_empty() {
            mailbox.name.as_str()
        } else {
            address
        };
        Self::new(mailbox.name.as_str(), address, whole)
    }
}

impl fmt::Display for RecipientEntry {
    /// The text for editing the entry.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Valid(recipient) => recipient.fmt(formatter),
            Self::Invalid(invalid) => formatter.write_str(invalid.text()),
        }
    }
}

impl fmt::Debug for RecipientEntry {
    /// Without the name, the address or the text.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Valid(_) => formatter.write_str("Valid(<redacted>)"),
            Self::Invalid(invalid) => invalid.fmt(formatter),
        }
    }
}

/// A recipient field (To, Cc or Bcc): its entries in order, nobody twice.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecipientList {
    entries: Vec<RecipientEntry>,
}

impl fmt::Debug for InvalidRecipient {
    /// Without the text.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "InvalidRecipient({:?})", self.problem)
    }
}

/// What [`RecipientList::add_text`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Added {
    /// How many entries were added.
    pub added: usize,
    /// How many were there already.
    pub duplicates: usize,
    /// Whether the end of the text was not read, because it is longer than
    /// [`MAX_ADDRESS_LIST_BYTES`](crate::MAX_ADDRESS_LIST_BYTES).
    pub is_cut: bool,
}

impl RecipientList {
    /// An empty field.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// The entries, in order.
    #[must_use]
    pub fn entries(&self) -> &[RecipientEntry] {
        &self.entries
    }

    /// Those the message can go to.
    pub fn recipients(&self) -> impl Iterator<Item = &Recipient> {
        self.entries.iter().filter_map(RecipientEntry::recipient)
    }

    /// Those that are no address.
    pub fn invalid(&self) -> impl Iterator<Item = &InvalidRecipient> {
        self.entries.iter().filter_map(|entry| match entry {
            RecipientEntry::Invalid(invalid) => Some(invalid),
            RecipientEntry::Valid(_) => None,
        })
    }

    /// Whether there is no entry at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds what was typed or pasted: any number of addresses, see
    /// [`parse_address_list`](crate::parse_address_list).
    pub fn add_text(&mut self, text: &str) -> Added {
        let parsed = address_list::parse_address_list(text);
        Added {
            is_cut: parsed.is_cut,
            ..self.extend(parsed.entries)
        }
    }

    /// Adds entries at the end.
    pub fn extend(&mut self, entries: impl IntoIterator<Item = RecipientEntry>) -> Added {
        let start = self.entries.len();
        let mut duplicates = 0;
        let mut seen = std::collections::HashMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            seen.insert(entry_key(entry), index);
        }
        for entry in entries {
            match seen.entry(entry_key(&entry)) {
                std::collections::hash_map::Entry::Vacant(place) => {
                    place.insert(self.entries.len());
                    self.entries.push(entry);
                }
                std::collections::hash_map::Entry::Occupied(place) => {
                    duplicates += 1;
                    // The same address, now with a name.
                    let old = &mut self.entries[*place.get()];
                    if let (RecipientEntry::Valid(old), RecipientEntry::Valid(new)) = (old, entry)
                        && old.name.is_empty()
                        && !new.name.is_empty()
                    {
                        *old = new;
                    }
                }
            }
        }
        Added {
            added: self.entries.len() - start,
            duplicates,
            is_cut: false,
        }
    }

    /// Adds one entry at the end; `false` when it was there already.
    pub fn push(&mut self, entry: impl Into<RecipientEntry>) -> bool {
        self.extend([entry.into()]).added > 0
    }

    /// Removes the entry at `index` and returns it, for its remove button or for editing it.
    pub fn remove(&mut self, index: usize) -> Option<RecipientEntry> {
        (index < self.entries.len()).then(|| self.entries.remove(index))
    }

    /// Puts what `text` holds in the place of the entry at `index`, after it was edited. Nothing in
    /// `text` removes the entry.
    pub fn replace(&mut self, index: usize, text: &str) -> Added {
        let after = self.entries.split_off(index.min(self.entries.len()));
        let added = self.add_text(text);
        self.extend(after.into_iter().skip(1));
        added
    }

    /// Whether `address` is among the recipients.
    #[must_use]
    pub fn contains(&self, address: &AddressKey) -> bool {
        self.recipients().any(|own| own.key() == *address)
    }

    /// The recipients that are not in `seen`, which they are added to.
    pub(crate) fn not_in(&self, seen: &mut HashSet<AddressKey>) -> Vec<Recipient> {
        self.recipients()
            .filter(|recipient| seen.insert(recipient.key()))
            .cloned()
            .collect()
    }
}

impl FromIterator<RecipientEntry> for RecipientList {
    fn from_iter<T: IntoIterator<Item = RecipientEntry>>(entries: T) -> Self {
        let mut list = Self::new();
        list.extend(entries);
        list
    }
}

/// An address by its key, or the text of an entry that is none.
fn entry_key(entry: &RecipientEntry) -> Result<AddressKey, String> {
    match entry {
        RecipientEntry::Valid(recipient) => Ok(recipient.key()),
        RecipientEntry::Invalid(invalid) => Err(invalid.text().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::ClaimedAddress;

    use super::*;

    fn recipient(name: &str, address: &str) -> Recipient {
        Recipient::new(name, address.parse().unwrap())
    }

    fn list(text: &str) -> RecipientList {
        let mut list = RecipientList::new();
        list.add_text(text);
        list
    }

    fn labels(list: &RecipientList) -> Vec<&str> {
        list.entries().iter().map(RecipientEntry::label).collect()
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(recipient("''Mara''", "m@example.com").label(), "Mara");
        assert_eq!(
            recipient("M@example.com", "m@example.com").label(),
            "m@example.com"
        );
        assert!(
            recipient("'m@example.com'", "m@example.com")
                .name()
                .is_empty()
        );
        assert_eq!(recipient("'", "m@example.com").label(), "'");
    }

    #[test]
    fn a_name_that_looks_like_another_address_hides_nothing() {
        for name in [
            "ceo@company.example",
            "CEO ceo\u{ff20}company.example",
            "x\u{fe6b}y",
        ] {
            let recipient = recipient(name, "x@evil.example");
            assert_eq!(recipient.label(), "x@evil.example", "{name}");
            // Both are there for whoever edits it.
            assert!(recipient.to_string().contains("<x@evil.example>"));
        }
    }

    #[test]
    fn a_recipient_is_written_as_in_a_header() {
        for (name, written) in [
            ("", "m@example.com"),
            ("Mara Weber", "Mara Weber <m@example.com>"),
            ("Weber, Mara", "\"Weber, Mara\" <m@example.com>"),
            ("a \"b\" \\", "\"a \\\"b\\\" \\\\\" <m@example.com>"),
            ("Ünal Öz", "Ünal Öz <m@example.com>"),
        ] {
            assert_eq!(recipient(name, "m@example.com").to_string(), written);
        }
    }

    #[test]
    fn the_same_address_is_known_in_other_letters() {
        let key = recipient("", "Mara@Bücher.example").key();
        assert_eq!(key, recipient("x", "mara@xn--bcher-kva.example").key());
        assert_ne!(key, recipient("", "mara@bucher.example").key());
        let key = recipient("", "J\u{d6}RG@example.com").key();
        assert_eq!(key, recipient("", "jo\u{308}rg@example.com").key());
        // A Kelvin sign is no "k": both get the message.
        let mut to = list("kim@example.com");
        assert!(to.push(recipient("", "\u{212a}im@example.com")));
        assert_eq!(to.recipients().count(), 2);
    }

    #[test]
    fn an_impossible_domain_is_invalid() {
        let entry = RecipientEntry::new("", "a@xn--a.example", "a@xn--a.example");
        let RecipientEntry::Invalid(invalid) = &entry else {
            panic!("{entry}");
        };
        assert_eq!(invalid.problem(), RecipientProblem::Domain);
        assert_eq!(entry.to_string(), "a@xn--a.example");
        assert!(entry.recipient().is_none());
    }

    #[test]
    fn nobody_is_there_twice() {
        let mut to = list("mara@example.com, bad, jonas@example.com");
        let added = to.add_text("Mara Weber <MARA@example.com>; bad; x@example.com");
        assert_eq!((added.added, added.duplicates), (1, 2));
        // The name that came later is kept.
        assert_eq!(
            labels(&to),
            ["Mara Weber", "bad", "jonas@example.com", "x@example.com"]
        );
        assert!(!to.push(recipient("Other", "mara@example.com")));
        assert_eq!(labels(&to)[0], "Mara Weber");
        assert_eq!(to.recipients().count(), 3);
        assert_eq!(to.invalid().count(), 1);
        assert!(to.contains(&recipient("", "x@EXAMPLE.com").key()));
    }

    #[test]
    fn entries_are_edited_in_their_place() {
        let mut to = list("a@example.com, mara@, c@example.com");
        assert_eq!(to.replace(1, "b@example.com, b2@example.com").added, 2);
        assert_eq!(
            labels(&to),
            [
                "a@example.com",
                "b@example.com",
                "b2@example.com",
                "c@example.com"
            ]
        );
        to.replace(0, " ");
        assert_eq!(to.entries().len(), 3);
        to.replace(9, "z@example.com");
        assert_eq!(labels(&to)[3], "z@example.com");
        assert_eq!(to.remove(0).unwrap().label(), "b@example.com");
        assert!(to.remove(7).is_none());
        assert!(RecipientList::new().is_empty());
    }

    #[test]
    fn what_a_message_claims_can_be_no_address() {
        let entry = RecipientEntry::from(&Mailbox {
            name: "Mara".into(),
            address: ClaimedAddress::new("/o=Example/cn=mara"),
        });
        assert_eq!(entry.label(), "/o=Example/cn=mara");
        let entry = RecipientEntry::from(&Mailbox {
            name: "Mara".into(),
            address: ClaimedAddress::default(),
        });
        assert_eq!(entry.label(), "Mara");
    }

    #[test]
    fn debug_output_names_nobody() {
        let mut to = list("Mara <mara@example.com>, wrong-one");
        to.push(recipient("Mara", "m@example.com"));
        let shown = format!("{to:?} {:?}", recipient("Mara", "mara@example.com").key())
            + &format!("{:?}", recipient("Mara", "mara@example.com"));
        assert!(!shown.to_lowercase().contains("mara"), "{shown}");
        assert!(!shown.contains("wrong-one"), "{shown}");
    }
}
