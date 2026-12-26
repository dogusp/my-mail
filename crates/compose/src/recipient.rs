//! The people a message goes to.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::{
    ContactGroupId, DisplayName, EmailAddress, Mailbox, ParseAddressError, address_key,
    is_default_ignorable,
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

/// What stands in a recipient field: someone the message can go to, a group of contacts, or a text that is no address
/// and has to be corrected first.
#[derive(Clone, PartialEq, Eq)]
pub enum RecipientEntry {
    /// A recipient.
    Valid(Recipient),
    /// A group of contacts. It stays one entry while the message is written, and is its people for whoever sends it.
    Group(RecipientGroup),
    /// Not an address. It stays as it was typed, so it can be corrected; it is never sent to and
    /// never dropped without a word.
    Invalid(InvalidRecipient),
}

/// A group of contacts in a recipient field: whom the message goes to, and who was left out of it.
#[derive(Clone, PartialEq, Eq)]
pub struct RecipientGroup {
    id: ContactGroupId,
    name: DisplayName,
    people: Vec<Recipient>,
    left_out: Vec<Recipient>,
}

impl RecipientGroup {
    /// The group `id` with these people. Of those in `left_out` nobody gets the message, whether they are among `people` or not.
    /// Everybody is in it once.
    #[must_use]
    pub fn new(
        id: ContactGroupId,
        name: &str,
        people: impl IntoIterator<Item = Recipient>,
        left_out: impl IntoIterator<Item = Recipient>,
    ) -> Self {
        let mut seen = HashSet::new();
        let mut once = |all: &mut dyn Iterator<Item = Recipient>| -> Vec<Recipient> {
            all.filter(|one| seen.insert(one.key())).collect()
        };
        let left_out = once(&mut left_out.into_iter());
        let people = once(&mut people.into_iter());
        Self {
            id,
            name: DisplayName::new(name),
            people,
            left_out,
        }
    }

    /// Which group.
    #[must_use]
    pub const fn id(&self) -> ContactGroupId {
        self.id
    }

    /// Its name.
    #[must_use]
    pub const fn name(&self) -> &DisplayName {
        &self.name
    }

    /// Those the message goes to.
    #[must_use]
    pub fn people(&self) -> &[Recipient] {
        &self.people
    }

    /// Those who are in the group and don't get it.
    #[must_use]
    pub fn left_out(&self) -> &[Recipient] {
        &self.left_out
    }

    /// The same group with the people it has now. Whoever was left out stays so, also while they are not in it: a group that is just
    /// being read again must not bring them back. One that has nobody any more stays as it was, for it may be gone.
    #[must_use]
    pub fn renewed(&self, name: &str, people: Vec<Recipient>) -> Self {
        let renewed = Self::new(self.id, name, people, self.left_out.iter().cloned());
        if renewed.people.is_empty() {
            self.clone()
        } else {
            renewed
        }
    }

    /// Only these get it, and the others are left out.
    #[must_use]
    pub fn without(&self, left_out: &[EmailAddress]) -> Self {
        let keys: HashSet<AddressKey> = left_out.iter().map(AddressKey::of).collect();
        let all = self.people.iter().chain(&self.left_out).cloned();
        let (out, people): (Vec<_>, Vec<_>) = all.partition(|one| keys.contains(&one.key()));
        Self::new(self.id, self.name.as_str(), people, out)
    }
}

impl fmt::Debug for RecipientGroup {
    /// How many: neither the name nor anybody in it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecipientGroup")
            .field("id", &self.id)
            .field("people", &self.people.len())
            .field("left_out", &self.left_out.len())
            .finish_non_exhaustive()
    }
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
            Self::Group(_) | Self::Invalid(_) => None,
        }
    }

    /// Everybody the message goes to by it: one, those of a group, or nobody.
    #[must_use]
    pub fn people(&self) -> &[Recipient] {
        match self {
            Self::Valid(recipient) => std::slice::from_ref(recipient),
            Self::Group(group) => group.people(),
            Self::Invalid(_) => &[],
        }
    }

    /// What a chip shows.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Valid(recipient) => recipient.label(),
            Self::Group(group) => group.name.as_str(),
            Self::Invalid(invalid) => invalid.text(),
        }
    }
}

impl From<Recipient> for RecipientEntry {
    fn from(recipient: Recipient) -> Self {
        Self::Valid(recipient)
    }
}

impl From<RecipientGroup> for RecipientEntry {
    fn from(group: RecipientGroup) -> Self {
        Self::Group(group)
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
    /// The text for editing the entry; of a group, its people.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Valid(recipient) => recipient.fmt(formatter),
            Self::Group(group) => {
                for (at, one) in group.people.iter().enumerate() {
                    let gap = if at == 0 { "" } else { ", " };
                    write!(formatter, "{gap}{one}")?;
                }
                Ok(())
            }
            Self::Invalid(invalid) => formatter.write_str(invalid.text()),
        }
    }
}

impl fmt::Debug for RecipientEntry {
    /// Without the name, the address or the text.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Valid(_) => formatter.write_str("Valid(<redacted>)"),
            Self::Group(group) => group.fmt(formatter),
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

    /// Those the message can go to, the people of its groups among them. Somebody in two groups is there twice.
    pub fn recipients(&self) -> impl Iterator<Item = &Recipient> {
        self.entries.iter().flat_map(RecipientEntry::people)
    }

    /// The groups in it, each with its place.
    pub fn groups(&self) -> impl Iterator<Item = (usize, &RecipientGroup)> {
        let entries = self.entries.iter().enumerate();
        entries.filter_map(|(at, entry)| match entry {
            RecipientEntry::Group(group) => Some((at, group)),
            RecipientEntry::Valid(_) | RecipientEntry::Invalid(_) => None,
        })
    }

    /// The first person to whom a server without international addresses (RFC 6531) can't send, with the place of the entry: a chip, or a
    /// group they are in.
    #[must_use]
    pub fn international(&self) -> Option<(usize, &Recipient)> {
        let mut entries = self.entries.iter().enumerate();
        entries.find_map(|(at, entry)| {
            let mut people = entry.people().iter();
            let one = people.find(|one| one.address().letter_outside_ascii().is_some())?;
            Some((at, one))
        })
    }

    /// Puts what is known of a group now in its place, where it stands. Whether anything was different.
    pub fn renew(&mut self, group: &RecipientGroup) -> bool {
        let old = self.entries.iter_mut().find_map(|entry| match entry {
            RecipientEntry::Group(old) if old.id == group.id => Some(old),
            _ => None,
        });
        let Some(old) = old.filter(|old| *old != group) else {
            return false;
        };
        *old = group.clone();
        true
    }

    /// Leaves only these out of the group `id`. Whether anything changed: nothing does when nobody would be left.
    pub fn leave_out(&mut self, id: ContactGroupId, left_out: &[EmailAddress]) -> bool {
        let group = self.groups().find(|(_, group)| group.id == id);
        let left = group.map(|(_, group)| group.without(left_out));
        left.is_some_and(|left| !left.people.is_empty() && self.renew(&left))
    }

    /// Those that are no address.
    pub fn invalid(&self) -> impl Iterator<Item = &InvalidRecipient> {
        self.entries.iter().filter_map(|entry| match entry {
            RecipientEntry::Invalid(invalid) => Some(invalid),
            RecipientEntry::Valid(_) | RecipientEntry::Group(_) => None,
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

/// What tells two entries apart.
#[derive(PartialEq, Eq, Hash)]
enum EntryKey {
    Address(AddressKey),
    Group(ContactGroupId),
    /// Of an entry that is no address.
    Text(String),
}

fn entry_key(entry: &RecipientEntry) -> EntryKey {
    match entry {
        RecipientEntry::Valid(recipient) => EntryKey::Address(recipient.key()),
        RecipientEntry::Group(group) => EntryKey::Group(group.id),
        RecipientEntry::Invalid(invalid) => EntryKey::Text(invalid.text().to_owned()),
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

    fn group(id: i64, people: &[&str], left_out: &[&str]) -> RecipientGroup {
        let list = |all: &[&str]| -> Vec<Recipient> {
            all.iter()
                .map(|name| recipient(name, &format!("{name}@example.com")))
                .collect()
        };
        let id = ContactGroupId::from_raw(id).unwrap();
        RecipientGroup::new(id, "Platform team", list(people), list(left_out))
    }

    fn names(people: &[Recipient]) -> Vec<&str> {
        people.iter().map(Recipient::label).collect()
    }

    #[test]
    fn a_group_is_one_entry_and_all_of_its_people() {
        let mut to = list("ann@example.com");
        assert!(to.push(group(1, &["Ann", "Ben", "Cem"], &["Cem"])));
        assert!(!to.push(group(1, &["Dora"], &[])), "it is there already");
        assert!(to.push(group(2, &["Ben"], &[])));
        assert_eq!(
            labels(&to),
            ["ann@example.com", "Platform team", "Platform team"]
        );
        // Ann is written to herself too, and Ben is in both: whoever sends it counts them once.
        assert_eq!(to.recipients().count(), 4);
        assert_eq!(to.not_in(&mut HashSet::new()).len(), 2);
        assert_eq!(to.invalid().count(), 0);
        assert!(to.contains(&recipient("", "ben@example.com").key()));
        assert!(!to.contains(&recipient("", "cem@example.com").key()));
        assert_eq!(
            to.entries()[1].to_string(),
            "Ann <Ann@example.com>, Ben <Ben@example.com>"
        );
        assert!(to.entries()[1].recipient().is_none());
        assert_eq!(to.groups().map(|(at, _)| at).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn whoever_was_left_out_of_a_group_stays_out() {
        let team = group(1, &["Ann", "Ben", "Ann"], &["Ben"]);
        assert_eq!(names(team.people()), ["Ann"]);
        let new = |all: &[&str]| group(1, all, &[]).people().to_vec();
        // Cem joined, and Ben isn't read at the moment.
        let now = team.renewed("Platform", new(&["Ann", "Cem"]));
        assert_eq!(now.name().as_str(), "Platform");
        assert_eq!(names(now.people()), ["Ann", "Cem"]);
        let now = now.renewed("Platform", new(&["Ann", "Ben", "Cem"]));
        assert_eq!(names(now.people()), ["Ann", "Cem"]);
        assert_eq!(names(now.left_out()), ["Ben"]);
        // Nobody is in it: it goes to those who were.
        assert_eq!(now.renewed("Platform", Vec::new()), now);
        assert_eq!(now.renewed("Platform", new(&["Ben"])), now);
        let all = now.without(&[]);
        assert_eq!(names(all.people()), ["Ann", "Cem", "Ben"]);
        let one = all.without(&["ANN@example.com".parse().unwrap()]);
        assert_eq!(
            (names(one.people()), names(one.left_out())),
            (vec!["Cem", "Ben"], vec!["Ann"])
        );
    }

    #[test]
    fn a_group_is_renewed_where_it_stands() {
        let mut to = list("x@example.com");
        to.push(group(1, &["Ann"], &[]));
        assert!(!to.renew(&group(1, &["Ann"], &[])), "nothing is new");
        assert!(!to.renew(&group(2, &["Ann"], &[])), "it isn't there");
        assert!(to.renew(&group(1, &["Ann", "Ben"], &[])));
        assert_eq!(to.recipients().count(), 3);
        assert_eq!(labels(&to), ["x@example.com", "Platform team"]);
        let of = |name: &str| format!("{name}@example.com").parse().unwrap();
        let id = |id| ContactGroupId::from_raw(id).unwrap();
        assert!(to.leave_out(id(1), &[of("ben")]));
        assert!(!to.leave_out(id(1), &[of("ben")]), "he is already");
        assert!(!to.leave_out(id(2), &[of("ann")]));
        assert!(!to.leave_out(id(1), &[of("ann"), of("ben")]));
        assert_eq!(to.recipients().count(), 2);
        assert!(to.leave_out(id(1), &[]));
        assert_eq!(to.recipients().count(), 3);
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
        to.push(group(1, &["Mara"], &["Mara2"]));
        let shown = format!("{to:?} {:?}", recipient("Mara", "mara@example.com").key())
            + &format!("{:?}", recipient("Mara", "mara@example.com"));
        assert!(!shown.to_lowercase().contains("mara"), "{shown}");
        assert!(!shown.contains("wrong-one"), "{shown}");
        assert!(!shown.contains("Platform"), "{shown}");
    }

    #[test]
    fn an_international_address_is_found_in_a_group_too() {
        let mut list = RecipientList::new();
        list.add_text("ann@example.com, nobody, ben@bücher.example");
        assert!(list.international().is_none());
        let jörg = Recipient::new("", "jörg@example.net".parse().unwrap());
        let id = ContactGroupId::from_raw(3).unwrap();
        let people = vec![
            Recipient::new("", "cem@example.com".parse().unwrap()),
            jörg.clone(),
        ];
        list.push(RecipientGroup::new(id, "Team", people, Vec::new()));
        assert_eq!(list.international(), Some((3, &jörg)));
    }
}
