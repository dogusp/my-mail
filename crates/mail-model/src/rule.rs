//! Rules for new mail, in the one form my-mail has for them: as they stand in the editor, wherever they run.
//!
//! What names a folder is a parameter ([`Rule`]): a server's id where a provider is spoken to, [`RuleFolder`] where a rule is kept and
//! shown. There is **no action that sends mail on or deletes it for good**, so no such rule can be made here.
//!
//! `Debug` shows no name, no word and no address: a rule says a lot about somebody.

use std::fmt;

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::address::{MAX_ADDRESS_LEN, MAX_LOCAL_PART_LEN};
use crate::text::clean_line;
use crate::{
    ClaimedAddress, EmailAddress, FolderId, FolderName, Importance, StoredError,
    is_default_ignorable, stored,
};

/// The longest name, word or phrase of a rule, in characters.
pub const MAX_RULE_TEXT_CHARS: usize = 255;

/// The largest size a rule can ask for, in kilobytes: the size of a message has 32 bits (IMAP's `RFC822.SIZE`).
const MAX_RULE_KILOBYTES: u32 = u32::MAX / 1024;

/// The form a stored rule has now.
const FORM: u32 = 1;
const WHAT: &str = "rule";

/// Somebody a rule is about.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulePerson {
    /// Their name, as far as it is known. It is only shown.
    pub name: String,
    /// Their address, which is what counts.
    pub address: String,
}

impl RulePerson {
    /// What the address is compared by ([`address_key`](crate::address_key)): a rule about somebody is about nobody who only looks
    /// like them.
    #[must_use]
    pub fn key(&self) -> String {
        ClaimedAddress::new(&self.address).key()
    }

    /// Whether the address is one of Exchange's own ("/o=…/cn=…"), as Microsoft gives for some people of an organisation. Only its
    /// server knows whose it is.
    #[must_use]
    pub fn has_exchange_address(&self) -> bool {
        let start = self.address.get(..3);
        start.is_some_and(|start| start.eq_ignore_ascii_case("/o="))
    }

    /// Whether mail can come from this address. A pattern ("*@example.com") is none: it would be compared letter by letter, and an
    /// exception with it would protect nothing.
    #[must_use]
    pub fn has_address(&self) -> bool {
        self.address.parse::<EmailAddress>().is_ok() && !self.address.contains(['*', '?'])
    }
}

/// How the user is among those a message went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleToMe {
    /// In To.
    To,
    /// In Cc.
    Cc,
    /// In either.
    ToOrCc,
    /// Nobody else.
    Only,
    /// Not at all.
    Not,
}

/// Mail of a kind of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs, reason = "the names say it")]
pub enum RuleMailKind {
    ApprovalRequest,
    AutomaticForward,
    AutomaticReply,
    Encrypted,
    MeetingRequest,
    MeetingResponse,
    NonDeliveryReport,
    PermissionControlled,
    ReadReceipt,
    Signed,
    Voicemail,
}

/// How private the sender says a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs, reason = "the names say it")]
pub enum RulePrivacy {
    Normal,
    Personal,
    Private,
    Confidential,
}

/// What a rule looks for in a message. A list means one of these.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleTest {
    /// It is from one of these.
    From(Vec<RulePerson>),
    /// Its sender's name or address has one of these.
    FromHas(Vec<String>),
    /// It went to one of these.
    SentTo(Vec<RulePerson>),
    /// To or Cc has one of these.
    SentToHas(Vec<String>),
    /// The subject has one of these.
    SubjectHas(Vec<String>),
    /// The text has one of these.
    TextHas(Vec<String>),
    /// The subject or the text has one of these.
    SubjectOrTextHas(Vec<String>),
    /// Its headers have one of these.
    HeadersHave(Vec<String>),
    /// It has one of these categories.
    InCategory(Vec<String>),
    /// It has files.
    WithFiles,
    /// How important it is.
    OfImportance(#[serde(with = "ImportanceForm")] Importance),
    /// How private it is.
    OfPrivacy(RulePrivacy),
    /// Whether it went to the user.
    ToMe(RuleToMe),
    /// It is mail of this kind.
    OfKind(RuleMailKind),
    /// It is flagged for this, in Microsoft's word (`followUp`, `any`, …).
    FlaggedFor(String),
    /// Its size in kilobytes.
    Size {
        /// At least.
        least: Option<u32>,
        /// At most.
        most: Option<u32>,
    },
}

/// What a rule does with a message.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleAction<F> {
    /// Moves it.
    MoveTo(F),
    /// Copies it.
    CopyTo(F),
    /// Moves it to Deleted Items.
    Delete,
    /// Marks it as read.
    MarkRead,
    /// Says how important it is.
    SetImportance(#[serde(with = "ImportanceForm")] Importance),
    /// Gives it these categories.
    Categorise(Vec<String>),
    /// Flags it.
    Flag,
}

/// The words for an importance in what is stored.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Importance", rename_all = "snake_case")]
enum ImportanceForm {
    Low,
    Normal,
    High,
}

/// A rule, each condition, exception and action a line of the editor.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule<F> {
    /// Its name; empty where it has none (Gmail).
    pub name: String,
    /// The conditions. None: every message.
    pub tests: Vec<RuleTest>,
    /// One of the conditions is enough; otherwise all must be met.
    pub one_is_enough: bool,
    /// A message that meets any of these is left alone.
    pub exceptions: Vec<RuleTest>,
    /// What is done.
    pub actions: Vec<RuleAction<F>>,
    /// Then no other rule.
    pub stops: bool,
}

/// Why what a rule at a server says cannot be changed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleLock {
    /// The server lets no other program change, move, switch or delete it.
    ReadOnly,
    /// It sends mail on.
    Forwards,
    /// It deletes mail for good.
    DeletesForGood,
    /// It has parts my-mail has no words for.
    Unknown,
}

/// A line of the editor, counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum RuleLine {
    Test(usize),
    Exception(usize),
    Action(usize),
}

/// The folder of a rule that is kept here: our own folder, so that it is still the same when it gets another name or another id at its
/// server, and the name it had last, to say which one is gone.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleFolder {
    /// Our folder; `None` for one of a server's rule that is not among the folders known here.
    pub id: Option<FolderId>,
    /// The server's id, where `id` is `None`.
    pub server: Option<String>,
    /// Its name when the rule was saved or read last.
    pub name: FolderName,
}

#[derive(Serialize, Deserialize)]
struct FolderForm {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server: Option<String>,
    name: String,
}

impl Serialize for RuleFolder {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FolderForm {
            id: self.id.map(FolderId::raw),
            server: self.server.clone(),
            name: self.name.as_str().to_owned(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RuleFolder {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let form = FolderForm::deserialize(deserializer)?;
        Ok(Self {
            id: form.id.and_then(FolderId::from_raw),
            server: form.server,
            name: FolderName::new(&form.name),
        })
    }
}

impl fmt::Debug for RuleFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleFolder")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for RulePerson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RulePerson(<redacted>)")
    }
}

impl fmt::Debug for RuleTest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let listed = |f: &mut fmt::Formatter<'_>, name: &str, count: usize| {
            write!(f, "{name}({count} redacted)")
        };
        match self {
            Self::From(list) => listed(f, "From", list.len()),
            Self::SentTo(list) => listed(f, "SentTo", list.len()),
            Self::FromHas(list) => listed(f, "FromHas", list.len()),
            Self::SentToHas(list) => listed(f, "SentToHas", list.len()),
            Self::SubjectHas(list) => listed(f, "SubjectHas", list.len()),
            Self::TextHas(list) => listed(f, "TextHas", list.len()),
            Self::SubjectOrTextHas(list) => listed(f, "SubjectOrTextHas", list.len()),
            Self::HeadersHave(list) => listed(f, "HeadersHave", list.len()),
            Self::InCategory(list) => listed(f, "InCategory", list.len()),
            Self::WithFiles => f.write_str("WithFiles"),
            Self::OfImportance(importance) => write!(f, "OfImportance({importance:?})"),
            Self::OfPrivacy(privacy) => write!(f, "OfPrivacy({privacy:?})"),
            Self::ToMe(how) => write!(f, "ToMe({how:?})"),
            Self::OfKind(kind) => write!(f, "OfKind({kind:?})"),
            Self::FlaggedFor(_) => f.write_str("FlaggedFor"),
            Self::Size { least, most } => write!(f, "Size({least:?}, {most:?})"),
        }
    }
}

impl<F: fmt::Debug> fmt::Debug for RuleAction<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MoveTo(folder) => write!(f, "MoveTo({folder:?})"),
            Self::CopyTo(folder) => write!(f, "CopyTo({folder:?})"),
            Self::Delete => f.write_str("Delete"),
            Self::MarkRead => f.write_str("MarkRead"),
            Self::SetImportance(importance) => write!(f, "SetImportance({importance:?})"),
            Self::Categorise(names) => write!(f, "Categorise({} redacted)", names.len()),
            Self::Flag => f.write_str("Flag"),
        }
    }
}

impl<F: fmt::Debug> fmt::Debug for Rule<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rule")
            .field("tests", &self.tests)
            .field("one_is_enough", &self.one_is_enough)
            .field("exceptions", &self.exceptions)
            .field("actions", &self.actions)
            .field("stops", &self.stops)
            .finish_non_exhaustive()
    }
}

/// `text` as rules compare it: composed, in small letters, without what is not seen, and with one space where there are several. A small "i" is
/// the same whether it came from the Turkish capital with its dot or not.
#[must_use]
pub fn rule_text(text: &str) -> String {
    // What is not seen goes first: it would keep a letter and its accent apart.
    let seen: String = text
        .chars()
        .filter(|letter| !is_default_ignorable(*letter))
        .collect();
    let composed = ComposingNormalizerBorrowed::new_nfc().normalize(&seen);
    let mut plain = String::with_capacity(composed.len());
    let mut space = false;
    for letter in composed.chars().flat_map(char::to_lowercase) {
        if letter == '\u{307}' {
            continue;
        }
        if letter.is_whitespace() || letter.is_control() {
            space = !plain.is_empty();
            continue;
        }
        if space {
            plain.push(' ');
            space = false;
        }
        plain.push(letter);
    }
    plain
}

/// An address as rules look for words in it: [`rule_text`], with its domain as it is sent ("xn--mnchen-3ya.example" for "münchen.example").
#[must_use]
pub fn rule_address(text: &str) -> String {
    let plain = rule_text(text);
    let sent = plain.rsplit_once('@').and_then(|(local, domain)| {
        let host = url::Host::parse(domain).ok()?;
        match host {
            url::Host::Domain(sent) if !domain.is_ascii() => Some(format!("{local}@{sent}")),
            _ => None,
        }
    });
    sent.unwrap_or(plain)
}

/// The same with the domain as it is read ("münchen.example").
#[must_use]
pub fn rule_address_read(text: &str) -> String {
    let plain = rule_text(text);
    match plain.rsplit_once('@') {
        Some((local, domain)) if domain.contains("xn--") => {
            let read = url::quirks::domain_to_unicode(domain);
            if read.is_empty() {
                plain
            } else {
                rule_text(&format!("{local}@{read}"))
            }
        }
        _ => plain,
    }
}

/// Whether `word` can be in the name or in the address of somebody a message is from or to. The two are looked through one at a time,
/// so nothing that goes over both is ever found ("Green Line <green@example.com>"), nor are two addresses, nor a pattern.
fn is_in_somebody(word: &str) -> bool {
    let word = rule_text(word);
    // Exchange's own address stands in no message as my-mail gets it.
    if word.contains(['<', '>', '*']) || word.starts_with("/o=") {
        return false;
    }
    let is_alone = !word.contains(' ');
    let mut parts = word.split(' ').filter_map(|part| part.split_once('@'));
    parts.all(|(local, domain)| {
        if !is_alone {
            // "Sam @ Work" is a name; an address with something beside it is two things.
            return local.is_empty() || domain.is_empty();
        }
        let is_local = |letter: char| {
            !letter.is_ascii()
                || letter.is_ascii_alphanumeric()
                || ".!#$%&'+-/=^_`{|}~".contains(letter)
        };
        let is_domain = |letter: char| {
            !letter.is_ascii() || letter.is_ascii_alphanumeric() || "-._".contains(letter)
        };
        local.chars().all(is_local)
            && !local.ends_with('.')
            && domain.chars().all(is_domain)
            && !domain.starts_with(['.', '-'])
            && !word.contains("..")
            && local.len() <= MAX_LOCAL_PART_LEN
            && word.len() <= MAX_ADDRESS_LEN
    })
}

impl RuleTest {
    /// The words it looks for; none for a test that has no words of the user's.
    #[must_use]
    pub fn words(&self) -> &[String] {
        match self {
            Self::FromHas(words)
            | Self::SentToHas(words)
            | Self::SubjectHas(words)
            | Self::TextHas(words)
            | Self::SubjectOrTextHas(words)
            | Self::HeadersHave(words)
            | Self::InCategory(words) => words,
            _ => &[],
        }
    }

    /// The people it is about.
    #[must_use]
    pub fn people(&self) -> &[RulePerson] {
        match self {
            Self::From(people) | Self::SentTo(people) => people,
            _ => &[],
        }
    }

    /// Whether nothing was filled in, so that it says nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::From(people) | Self::SentTo(people) => {
                people.is_empty() || people.iter().any(|one| rule_text(&one.address).is_empty())
            }
            Self::Size { least, most } => least.is_none() && most.is_none(),
            Self::FlaggedFor(flag) => flag.is_empty(),
            Self::WithFiles
            | Self::OfImportance(_)
            | Self::OfPrivacy(_)
            | Self::ToMe(_)
            | Self::OfKind(_) => false,
            _ => {
                let words = self.words();
                words.is_empty() || words.iter().any(|word| rule_text(word).is_empty())
            }
        }
    }

    /// Whether a message can meet it by each of its words, people or sizes. One that cannot is not saved: a condition would do nothing, and
    /// an exception would protect nothing while the rule deletes. For what [`Self::is_empty`], the answer means nothing.
    #[must_use]
    pub fn can_match(&self) -> bool {
        match self {
            Self::From(people) | Self::SentTo(people) => people
                .iter()
                .all(|one| one.has_address() || one.has_exchange_address()),
            Self::FromHas(words) | Self::SentToHas(words) => {
                words.iter().all(|word| is_in_somebody(word))
            }
            Self::Size { least, most } => {
                let is_size =
                    |size: &Option<u32>| size.is_none_or(|size| size <= MAX_RULE_KILOBYTES);
                is_size(least)
                    && is_size(most)
                    && *most != Some(0)
                    && least.zip(*most).is_none_or(|(least, most)| least <= most)
            }
            _ => true,
        }
    }

    /// Whether one of its words or addresses is longer than [`MAX_RULE_TEXT_CHARS`]. It is never cut: a shorter word fits more messages.
    #[must_use]
    pub fn is_too_long(&self) -> bool {
        self.words().iter().any(|word| is_long(word))
            || self.people().iter().any(|one| is_long(&one.address))
    }

    /// Without what nobody sees. No word is made shorter by it than a reader takes it for. What stands in `there` already, a line or one of
    /// its words, stays as it is.
    fn cleaned(self, there: &[&Self]) -> Self {
        if there.contains(&&self) {
            return self;
        }
        let words = |words: Vec<String>| -> Vec<String> {
            let mut kept: Vec<String> = Vec::with_capacity(words.len());
            for word in words {
                let word = if there.iter().any(|test| test.words().contains(&word)) {
                    word
                } else {
                    clean_line(&word, usize::MAX)
                };
                if !kept.contains(&word) {
                    kept.push(word);
                }
            }
            kept
        };
        let people = |people: Vec<RulePerson>| {
            let clean = |one: RulePerson| {
                if there.iter().any(|test| test.people().contains(&one)) {
                    return one;
                }
                RulePerson {
                    name: clean_line(&one.name, MAX_RULE_TEXT_CHARS),
                    address: clean_line(&one.address, usize::MAX),
                }
            };
            people.into_iter().map(clean).collect()
        };
        match self {
            Self::From(list) => Self::From(people(list)),
            Self::SentTo(list) => Self::SentTo(people(list)),
            Self::FromHas(list) => Self::FromHas(words(list)),
            Self::SentToHas(list) => Self::SentToHas(words(list)),
            Self::SubjectHas(list) => Self::SubjectHas(words(list)),
            Self::TextHas(list) => Self::TextHas(words(list)),
            Self::SubjectOrTextHas(list) => Self::SubjectOrTextHas(words(list)),
            Self::HeadersHave(list) => Self::HeadersHave(words(list)),
            Self::InCategory(list) => Self::InCategory(words(list)),
            other => other,
        }
    }

    /// What it says without how it is written: small letters, no names of people, lists in order.
    fn plain(&self) -> Self {
        let sorted = |mut words: Vec<String>| {
            words.sort();
            words.dedup();
            words
        };
        let words = |words: &[String]| sorted(words.iter().map(|word| rule_text(word)).collect());
        let parts =
            |words: &[String]| sorted(words.iter().map(|word| rule_address(word)).collect());
        let people = |people: &[RulePerson]| {
            let addresses = people.iter().map(RulePerson::key).collect();
            let alone = |address| RulePerson {
                name: String::new(),
                address,
            };
            sorted(addresses).into_iter().map(alone).collect()
        };
        match self {
            Self::From(list) => Self::From(people(list)),
            Self::SentTo(list) => Self::SentTo(people(list)),
            Self::FromHas(list) => Self::FromHas(parts(list)),
            Self::SentToHas(list) => Self::SentToHas(parts(list)),
            Self::SubjectHas(list) => Self::SubjectHas(words(list)),
            Self::TextHas(list) => Self::TextHas(words(list)),
            Self::SubjectOrTextHas(list) => Self::SubjectOrTextHas(words(list)),
            Self::HeadersHave(list) => Self::HeadersHave(words(list)),
            Self::InCategory(list) => Self::InCategory(words(list)),
            other => other.clone(),
        }
    }

    /// Whether both say the same, however it is written.
    #[must_use]
    pub fn says_the_same_as(&self, other: &Self) -> bool {
        self.plain() == other.plain()
    }
}

fn is_long(word: &str) -> bool {
    clean_line(word, usize::MAX).chars().count() > MAX_RULE_TEXT_CHARS
}

impl<F> RuleAction<F> {
    /// Whether the name of a category in it is longer than [`MAX_RULE_TEXT_CHARS`].
    #[must_use]
    pub fn is_too_long(&self) -> bool {
        matches!(self, Self::Categorise(names) if names.iter().any(|name| is_long(name)))
    }

    /// The categories it gives.
    fn categories(&self) -> Option<&Vec<String>> {
        match self {
            Self::Categorise(names) => Some(names),
            _ => None,
        }
    }

    /// The folder it is about.
    #[must_use]
    pub fn folder(&self) -> Option<&F> {
        match self {
            Self::MoveTo(folder) | Self::CopyTo(folder) => Some(folder),
            _ => None,
        }
    }

    /// The same with another name for its folder.
    ///
    /// # Errors
    ///
    /// Whatever `name` gives.
    pub fn with_folder<G, E>(
        self,
        name: &mut impl FnMut(F) -> Result<G, E>,
    ) -> Result<RuleAction<G>, E> {
        Ok(match self {
            Self::MoveTo(folder) => RuleAction::MoveTo(name(folder)?),
            Self::CopyTo(folder) => RuleAction::CopyTo(name(folder)?),
            Self::Delete => RuleAction::Delete,
            Self::MarkRead => RuleAction::MarkRead,
            Self::SetImportance(importance) => RuleAction::SetImportance(importance),
            Self::Categorise(names) => RuleAction::Categorise(names),
            Self::Flag => RuleAction::Flag,
        })
    }

    /// Whether the message leaves the Inbox by it.
    #[must_use]
    pub const fn takes_away(&self) -> bool {
        matches!(self, Self::MoveTo(_) | Self::Delete)
    }
}

impl<F> Rule<F> {
    /// The same with other names for its folders.
    ///
    /// # Errors
    ///
    /// Whatever `name` gives.
    pub fn with_folders<G, E>(self, mut name: impl FnMut(F) -> Result<G, E>) -> Result<Rule<G>, E> {
        let actions = self.actions.into_iter();
        Ok(Rule {
            name: self.name,
            tests: self.tests,
            one_is_enough: self.one_is_enough,
            exceptions: self.exceptions,
            actions: actions
                .map(|action| action.with_folder(&mut name))
                .collect::<Result<_, _>>()?,
            stops: self.stops,
        })
    }

    /// The folders it moves or copies mail to.
    pub fn folders(&self) -> impl Iterator<Item = &F> {
        self.actions.iter().filter_map(RuleAction::folder)
    }

    /// The same, cleaned as it is kept: every text on one line and cut to [`MAX_RULE_TEXT_CHARS`], nothing in a list twice.
    #[must_use]
    pub fn cleaned(self) -> Self {
        self.cleaned_beside(None)
    }

    /// As [`Self::cleaned`], for a rule that is in the place of `old`: what `old` says already is not touched. The user didn't write it now,
    /// and a line that never fitted anything must not begin to.
    #[must_use]
    pub fn cleaned_beside(mut self, old: Option<&Self>) -> Self {
        if old.is_none_or(|old| old.name != self.name) {
            self.name = clean_line(&self.name, MAX_RULE_TEXT_CHARS);
        }
        let there: Vec<&RuleTest> = old
            .iter()
            .flat_map(|old| old.tests.iter().chain(&old.exceptions))
            .collect();
        let clean = |tests: Vec<RuleTest>| -> Vec<RuleTest> {
            tests.into_iter().map(|test| test.cleaned(&there)).collect()
        };
        self.tests = clean(self.tests);
        self.exceptions = clean(self.exceptions);
        let given: Vec<&Vec<String>> = old
            .iter()
            .flat_map(|old| &old.actions)
            .filter_map(RuleAction::categories)
            .collect();
        for action in &mut self.actions {
            if let RuleAction::Categorise(names) = action
                && !given.contains(&&*names)
            {
                for name in &mut *names {
                    if !given.iter().any(|there| there.contains(name)) {
                        *name = clean_line(name, usize::MAX);
                    }
                }
                names.retain(|name| !name.is_empty());
            }
        }
        self
    }

    /// Whether both say the same, whatever they are called and however it is written: words without their case, people by their addresses,
    /// lines in any order. Folders are compared by `is_same`.
    #[must_use]
    pub fn says_the_same_as<G>(&self, other: &Rule<G>, is_same: impl Fn(&F, &G) -> bool) -> bool {
        let categories = |names: &[String]| {
            let mut names: Vec<String> = names.iter().map(|name| rule_text(name)).collect();
            names.sort();
            names
        };
        let action = |one: &RuleAction<F>, other: &RuleAction<G>| match (one, other) {
            (RuleAction::MoveTo(one), RuleAction::MoveTo(other))
            | (RuleAction::CopyTo(one), RuleAction::CopyTo(other)) => is_same(one, other),
            (RuleAction::Delete, RuleAction::Delete)
            | (RuleAction::MarkRead, RuleAction::MarkRead)
            | (RuleAction::Flag, RuleAction::Flag) => true,
            (RuleAction::SetImportance(one), RuleAction::SetImportance(other)) => one == other,
            (RuleAction::Categorise(one), RuleAction::Categorise(other)) => {
                categories(one) == categories(other)
            }
            _ => false,
        };
        // "One of these" means nothing with a single condition.
        let one_is_enough = |tests: &[RuleTest], one: bool| one && tests.len() > 1;
        self.stops == other.stops
            && one_is_enough(&self.tests, self.one_is_enough)
                == one_is_enough(&other.tests, other.one_is_enough)
            && are_same(&self.tests, &other.tests, RuleTest::says_the_same_as)
            && are_same(
                &self.exceptions,
                &other.exceptions,
                RuleTest::says_the_same_as,
            )
            && are_same(&self.actions, &other.actions, action)
    }
}

/// Whether the lists have the same things in any order.
fn are_same<A, B>(one: &[A], other: &[B], is_same: impl Fn(&A, &B) -> bool) -> bool {
    let mut left: Vec<&B> = other.iter().collect();
    one.len() == other.len()
        && one.iter().all(
            |item| match left.iter().position(|there| is_same(item, there)) {
                Some(at) => {
                    left.swap_remove(at);
                    true
                }
                None => false,
            },
        )
}

impl Rule<RuleFolder> {
    /// The rule as text, to be stored.
    ///
    /// # Errors
    ///
    /// [`StoredError::Unreadable`], which a rule never gives.
    pub fn to_stored(&self) -> Result<String, StoredError> {
        stored::write(WHAT, FORM, self)
    }

    /// A rule [`Self::to_stored`] wrote.
    ///
    /// # Errors
    ///
    /// Any [`StoredError`].
    pub fn from_stored(text: &str) -> Result<Self, StoredError> {
        stored::read(WHAT, FORM, text)
    }

    /// Whether both are the same to the last letter; only a folder may have another name meanwhile.
    #[must_use]
    pub fn is_unchanged_from(&self, other: &Self) -> bool {
        let action =
            |one: &RuleAction<RuleFolder>, other: &RuleAction<RuleFolder>| match (one, other) {
                (RuleAction::MoveTo(one), RuleAction::MoveTo(other))
                | (RuleAction::CopyTo(one), RuleAction::CopyTo(other)) => {
                    (one.id, &one.server) == (other.id, &other.server)
                }
                _ => one == other,
            };
        self.name == other.name
            && self.tests == other.tests
            && self.one_is_enough == other.one_is_enough
            && self.exceptions == other.exceptions
            && self.stops == other.stops
            && self.actions.len() == other.actions.len()
            && self
                .actions
                .iter()
                .zip(&other.actions)
                .all(|(one, other)| action(one, other))
    }

    /// As [`Self::says_the_same_as`], of two rules that are kept here.
    #[must_use]
    pub fn is_like(&self, other: &Self) -> bool {
        self.says_the_same_as(other, |one, other| match (one.id, other.id) {
            (Some(one), Some(other)) => one == other,
            (None, None) => one.server == other.server,
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn folder(id: i64) -> RuleFolder {
        RuleFolder {
            id: FolderId::from_raw(id),
            server: None,
            name: FolderName::new("Travel"),
        }
    }

    fn person(name: &str, address: &str) -> RulePerson {
        RulePerson {
            name: name.to_owned(),
            address: address.to_owned(),
        }
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    /// One of everything.
    fn every() -> Rule<RuleFolder> {
        Rule {
            name: "Travel".to_owned(),
            tests: vec![
                RuleTest::From(vec![person("Green Line", "news@example.com")]),
                RuleTest::FromHas(words(&["line"])),
                RuleTest::SentTo(vec![person("", "team@example.com")]),
                RuleTest::SentToHas(words(&["team"])),
                RuleTest::SubjectHas(words(&["booking", "ticket"])),
                RuleTest::TextHas(words(&["seat"])),
                RuleTest::SubjectOrTextHas(words(&["gate"])),
                RuleTest::HeadersHave(words(&["list-id"])),
                RuleTest::InCategory(words(&["Trips"])),
                RuleTest::WithFiles,
                RuleTest::OfImportance(Importance::High),
                RuleTest::OfPrivacy(RulePrivacy::Private),
                RuleTest::ToMe(RuleToMe::Only),
                RuleTest::OfKind(RuleMailKind::MeetingRequest),
                RuleTest::FlaggedFor("followUp".to_owned()),
                RuleTest::Size {
                    least: Some(1),
                    most: None,
                },
            ],
            one_is_enough: true,
            exceptions: vec![RuleTest::WithFiles],
            actions: vec![
                RuleAction::MoveTo(folder(3)),
                RuleAction::CopyTo(RuleFolder {
                    id: None,
                    server: Some("elsewhere".to_owned()),
                    name: FolderName::new(""),
                }),
                RuleAction::Delete,
                RuleAction::MarkRead,
                RuleAction::SetImportance(Importance::Low),
                RuleAction::Categorise(words(&["Trips"])),
                RuleAction::Flag,
            ],
            stops: true,
        }
    }

    #[test]
    fn a_rule_comes_back_as_it_was_stored_and_its_words_stay() {
        let text = every().to_stored().unwrap();
        assert_eq!(Rule::from_stored(&text).unwrap(), every());
        // Renaming one of these in the code would lose what is stored.
        for word in [
            "\"form\":1",
            "\"rule\"",
            "from_has",
            "sent_to_has",
            "subject_or_text_has",
            "headers_have",
            "\"of_importance\":\"high\"",
            "\"to_me\":\"only\"",
            "meeting_request",
            "\"with_files\"",
            "\"move_to\":{\"id\":3,\"name\":\"Travel\"}",
            "\"set_importance\":\"low\"",
            "\"flag\"",
            "one_is_enough",
        ] {
            assert!(text.contains(word), "{word} in {text}");
        }
        assert!(Rule::from_stored("{}").is_err());
        assert!(Rule::from_stored(&text.replace("\"form\":1", "\"form\":2")).is_err());
    }

    #[test]
    fn debug_shows_no_word() {
        let shown = format!("{:?}", every());
        for secret in [
            "Travel", "Green", "example", "booking", "Trips", "team", "gate",
        ] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
    }

    #[test]
    fn text_is_compared_as_people_read_it() {
        assert_eq!(rule_text("  İSTANBUL \u{200b}\n Trip "), "istanbul trip");
        assert_eq!(rule_text("U\u{308}ber"), rule_text("ÜBER"));
        assert_eq!(rule_text("-50%"), "-50%");
        assert_eq!(rule_text(" \u{200b}"), "");
    }

    /// A word that is made shorter fits more messages than the user asked for.
    #[test]
    fn no_condition_is_ever_cut() {
        let long = format!("{} only this one", "a".repeat(MAX_RULE_TEXT_CHARS));
        let most = "a".repeat(MAX_RULE_TEXT_CHARS);
        let tests = |word: &str| {
            let words = || vec!["b".to_owned(), word.to_owned()];
            let people = || vec![person("Ada", word)];
            [
                RuleTest::From(people()),
                RuleTest::SentTo(people()),
                RuleTest::FromHas(words()),
                RuleTest::SentToHas(words()),
                RuleTest::SubjectHas(words()),
                RuleTest::TextHas(words()),
                RuleTest::SubjectOrTextHas(words()),
                RuleTest::HeadersHave(words()),
                RuleTest::InCategory(words()),
            ]
        };
        for (test, fits) in tests(&long).into_iter().zip(tests(&most)) {
            assert!(test.is_too_long() && !fits.is_too_long(), "{test:?}");
            assert!(test.clone().cleaned(&[]) == test, "{test:?}");
        }
        // What nobody sees does not count.
        assert!(!RuleTest::SubjectHas(vec![format!(" {most}\u{200b} ")]).is_too_long());
        let give = |name: &str| RuleAction::<RuleFolder>::Categorise(words(&[name]));
        assert!(give(&long).is_too_long() && !give(&most).is_too_long());
        assert!(!RuleAction::<RuleFolder>::Flag.is_too_long());
        let mut rule = every();
        rule.actions = vec![give(&long)];
        assert_eq!(rule.clone().cleaned().actions, rule.actions);
    }

    proptest! {
        /// Tidying a word up does not change which texts have it.
        #[test]
        fn a_tidied_word_finds_the_same(word in "(\\PC{0,3}|[\\x00-\\x20]|\u{200b}|\u{301}|\u{ad}|e|İ){0,8}") {
            prop_assert_eq!(rule_text(&clean_line(&word, usize::MAX)), rule_text(&word));
        }
    }

    #[test]
    fn what_is_said_counts_and_not_how() {
        let one = every();
        let mut other = every();
        other.name = "Other".to_owned();
        other.tests.reverse();
        other.actions.reverse();
        for test in &mut other.tests {
            match test {
                RuleTest::SubjectHas(list) => *list = words(&["TICKET", "Booking"]),
                RuleTest::From(people) => people[0].name = "Somebody".to_owned(),
                _ => {}
            }
        }
        assert!(one.is_like(&other));
        let changes: [fn(&mut Rule<RuleFolder>); 7] = [
            |rule| rule.stops = false,
            |rule| rule.one_is_enough = false,
            |rule| rule.exceptions.clear(),
            |rule| rule.tests[4] = RuleTest::SubjectHas(vec!["booking".to_owned()]),
            |rule| rule.actions[0] = RuleAction::MoveTo(folder(4)),
            |rule| rule.actions[5] = RuleAction::Categorise(vec!["Other".to_owned()]),
            |rule| rule.actions[6] = RuleAction::MarkRead,
        ];
        for (at, change) in changes.into_iter().enumerate() {
            let mut other = every();
            change(&mut other);
            assert!(!one.is_like(&other), "{at}");
        }
        // With one condition, "one of these" and "all of these" are the same.
        let mut single = every();
        single.tests.truncate(1);
        let mut all = single.clone();
        all.one_is_enough = false;
        assert!(single.is_like(&all));
    }

    #[test]
    fn an_empty_line_is_known_and_what_is_kept_is_clean() {
        for empty in [
            RuleTest::SubjectHas(vec![]),
            RuleTest::SubjectHas(words(&["a", " "])),
            RuleTest::From(vec![]),
            RuleTest::SentTo(vec![person("Ada", " ")]),
            RuleTest::FlaggedFor(String::new()),
            RuleTest::Size {
                least: None,
                most: None,
            },
        ] {
            assert!(empty.is_empty(), "{empty:?}");
        }
        assert!(every().tests.iter().all(|test| !test.is_empty()));
        let mut rule = every();
        rule.name = " a\nb ".to_owned();
        rule.tests = vec![RuleTest::SubjectHas(vec![
            "x\u{202e}\ty".to_owned(),
            "x y".to_owned(),
            "z".repeat(300),
        ])];
        rule.actions = vec![RuleAction::Categorise(words(&[" c ", ""]))];
        let rule = rule.cleaned();
        assert_eq!(rule.name, "a b");
        assert_eq!(
            rule.tests,
            [RuleTest::SubjectHas(vec![
                "x y".to_owned(),
                "z".repeat(300)
            ])]
        );
        assert_eq!(rule.actions, [RuleAction::Categorise(words(&["c"]))]);
    }

    #[test]
    fn what_stands_there_already_is_not_tidied_up() {
        let odd = || words(&["x  y", "x  y", "\u{200b}", " Zoë\u{200b} "]);
        let mut old = every();
        old.name = " Travel  mail ".to_owned();
        old.tests = vec![
            RuleTest::SubjectHas(odd()),
            RuleTest::From(vec![person(" Green\tLine", " news@example.com")]),
        ];
        old.exceptions = vec![RuleTest::FromHas(odd())];
        old.actions = vec![RuleAction::Categorise(words(&["", " Trips "]))];
        assert_eq!(old.clone().cleaned_beside(Some(&old)), old);
        assert_ne!(old.clone().cleaned(), old);

        // One line says something else: what is new in it is tidied up, and nothing but that.
        let mut new = old.clone();
        new.tests[0] = RuleTest::SubjectHas(words(&["x  y", "a  b"]));
        new.tests[1] = RuleTest::From(vec![
            person(" Green\tLine", " news@example.com"),
            person(" Blue ", " blue@example.com "),
        ]);
        new.actions = vec![RuleAction::Categorise(words(&[" Trips ", " c "]))];
        let kept = new.cleaned_beside(Some(&old));
        let subject = RuleTest::SubjectHas(words(&["x  y", "a b"]));
        let from = RuleTest::From(vec![
            person(" Green\tLine", " news@example.com"),
            person("Blue", "blue@example.com"),
        ]);
        assert_eq!(kept.tests, [subject, from]);
        assert_eq!(kept.exceptions, old.exceptions);
        assert_eq!(
            kept.actions,
            [RuleAction::Categorise(words(&[" Trips ", "c"]))]
        );
        assert_eq!(kept.name, old.name);
    }

    #[test]
    fn a_change_is_known_to_the_last_letter() {
        let one = every();
        let mut other = every();
        other.actions[0] = RuleAction::MoveTo(RuleFolder {
            name: FolderName::new("Journeys"),
            ..folder(3)
        });
        assert!(one.is_unchanged_from(&other));
        let changes: [fn(&mut Rule<RuleFolder>); 8] = [
            |rule| rule.name.push(' '),
            |rule| rule.stops = false,
            |rule| rule.one_is_enough = false,
            |rule| rule.exceptions.clear(),
            |rule| rule.tests[1] = RuleTest::FromHas(vec!["Line".to_owned()]),
            |rule| rule.actions[0] = RuleAction::MoveTo(folder(4)),
            |rule| rule.actions[5] = RuleAction::Categorise(vec!["trips".to_owned()]),
            |rule| rule.actions.truncate(6),
        ];
        for (at, change) in changes.into_iter().enumerate() {
            let mut other = every();
            change(&mut other);
            assert!(!one.is_unchanged_from(&other), "{at}");
        }
    }

    #[test]
    fn a_domain_is_the_same_as_it_is_read_and_as_it_is_sent() {
        for (read, sent) in [
            ("Ann@MÜNCHEN.example", "ann@xn--mnchen-3ya.example"),
            ("@bu\u{308}cher.example", "@XN--BCHER-KVA.example"),
        ] {
            assert_eq!(rule_address(read), rule_address(sent));
            let has = |word: &str| RuleTest::FromHas(words(&[word]));
            assert!(has(read).says_the_same_as(&has(sent)));
            let is = |address: &str| RuleTest::SentTo(vec![person("", address)]);
            assert!(is(read).says_the_same_as(&is(sent)));
            // The Kelvin sign: somebody else.
            assert!(!is("kim@example.com").says_the_same_as(&is("\u{212a}im@example.com")));
        }
        assert_ne!(
            rule_address("a@münchen.example"),
            rule_address("a@munchen.example")
        );
    }

    proptest! {
        #[test]
        fn comparing_text_twice_changes_nothing(text in ".{0,40}") {
            let once = rule_text(&text);
            prop_assert_eq!(rule_text(&once), once);
        }
    }
}
