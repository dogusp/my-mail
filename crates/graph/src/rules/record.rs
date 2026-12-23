//! A rule as Graph has it, read without losing anything unseen: what my-mail has no words for is named.

use std::collections::HashSet;
use std::fmt;

use serde_json::{Map, Value};

use crate::calendars::Sensitivity;
use crate::folders::{FolderId, MAX_ID_LEN};
use crate::messages::{self, Importance, Mailbox};
use crate::text;

/// The most entries of a list read.
const MAX_ENTRIES: usize = 1_000;
/// The longest text kept, in characters.
const MAX_TEXT_CHARS: usize = 1_024;

/// A rule's id: opaque.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(String);

impl RuleId {
    /// An id stored earlier with [`Self::as_str`]. `None` unless it is a non-empty id of visible ASCII
    /// characters.
    #[must_use]
    pub fn from_stored(id: &str) -> Option<Self> {
        text::identifier(id, MAX_ID_LEN).map(Self)
    }

    /// The id as text, to store it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How the user is among those a message went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToMe {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum MailKind {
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

/// What a rule looks for in a message. A list means one of these. `Debug` shows no address and no word.
#[derive(Clone, PartialEq, Eq)]
pub enum RuleTest {
    /// It is from one of these.
    From(Vec<Mailbox>),
    /// Its sender's name or address has one of these.
    FromHas(Vec<String>),
    /// It went to one of these.
    SentTo(Vec<Mailbox>),
    /// To or Cc has one of these.
    SentToHas(Vec<String>),
    /// The subject has one of these.
    SubjectHas(Vec<String>),
    /// The text has one of these.
    BodyHas(Vec<String>),
    /// The subject or the text has one of these.
    SubjectOrBodyHas(Vec<String>),
    /// Its headers have one of these.
    HeadersHave(Vec<String>),
    /// It has one of these categories.
    InCategory(Vec<String>),
    /// It has files.
    WithFiles,
    /// How important it is.
    OfImportance(Importance),
    /// How private it is.
    OfSensitivity(Sensitivity),
    /// Whether it went to the user.
    ToMe(ToMe),
    /// It is mail of this kind.
    OfKind(MailKind),
    /// It is flagged for this (`followUp`, `reply`, `any`, …).
    FlaggedFor(String),
    /// Its size in kilobytes: at least, at most.
    Size(Option<u32>, Option<u32>),
}

impl fmt::Debug for RuleTest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::From(people) | Self::SentTo(people) => {
                write!(f, "{}({} people)", self.graph_name(), people.len())
            }
            Self::FromHas(words)
            | Self::SentToHas(words)
            | Self::SubjectHas(words)
            | Self::BodyHas(words)
            | Self::SubjectOrBodyHas(words)
            | Self::HeadersHave(words)
            | Self::InCategory(words) => {
                write!(f, "{}({} words)", self.graph_name(), words.len())
            }
            Self::WithFiles | Self::ToMe(_) | Self::OfKind(_) => f.write_str(self.graph_name()),
            Self::OfImportance(importance) => write!(f, "importance({importance:?})"),
            Self::OfSensitivity(sensitivity) => write!(f, "sensitivity({sensitivity:?})"),
            Self::FlaggedFor(flag) => write!(f, "messageActionFlag({flag:?})"),
            Self::Size(least, most) => write!(f, "withinSizeRange({least:?}, {most:?})"),
        }
    }
}

/// The conditions that are only there or not.
const SWITCHES: [(&str, RuleTest); 17] = [
    ("hasAttachments", RuleTest::WithFiles),
    ("sentToMe", RuleTest::ToMe(ToMe::To)),
    ("sentCcMe", RuleTest::ToMe(ToMe::Cc)),
    ("sentToOrCcMe", RuleTest::ToMe(ToMe::ToOrCc)),
    ("sentOnlyToMe", RuleTest::ToMe(ToMe::Only)),
    ("notSentToMe", RuleTest::ToMe(ToMe::Not)),
    (
        "isApprovalRequest",
        RuleTest::OfKind(MailKind::ApprovalRequest),
    ),
    (
        "isAutomaticForward",
        RuleTest::OfKind(MailKind::AutomaticForward),
    ),
    (
        "isAutomaticReply",
        RuleTest::OfKind(MailKind::AutomaticReply),
    ),
    ("isEncrypted", RuleTest::OfKind(MailKind::Encrypted)),
    (
        "isMeetingRequest",
        RuleTest::OfKind(MailKind::MeetingRequest),
    ),
    (
        "isMeetingResponse",
        RuleTest::OfKind(MailKind::MeetingResponse),
    ),
    (
        "isNonDeliveryReport",
        RuleTest::OfKind(MailKind::NonDeliveryReport),
    ),
    (
        "isPermissionControlled",
        RuleTest::OfKind(MailKind::PermissionControlled),
    ),
    ("isReadReceipt", RuleTest::OfKind(MailKind::ReadReceipt)),
    ("isSigned", RuleTest::OfKind(MailKind::Signed)),
    ("isVoicemail", RuleTest::OfKind(MailKind::Voicemail)),
];

impl RuleTest {
    /// The property that says it.
    pub(super) fn graph_name(&self) -> &'static str {
        match self {
            Self::From(_) => "fromAddresses",
            Self::FromHas(_) => "senderContains",
            Self::SentTo(_) => "sentToAddresses",
            Self::SentToHas(_) => "recipientContains",
            Self::SubjectHas(_) => "subjectContains",
            Self::BodyHas(_) => "bodyContains",
            Self::SubjectOrBodyHas(_) => "bodyOrSubjectContains",
            Self::HeadersHave(_) => "headerContains",
            Self::InCategory(_) => "categories",
            Self::OfImportance(_) => "importance",
            Self::OfSensitivity(_) => "sensitivity",
            Self::FlaggedFor(_) => "messageActionFlag",
            Self::Size(..) => "withinSizeRange",
            Self::WithFiles | Self::ToMe(_) | Self::OfKind(_) => SWITCHES
                .iter()
                .find(|(_, test)| test == self)
                .map_or("", |(name, _)| name),
        }
    }
}

/// What a rule does with a message, as far as my-mail makes such rules. `Debug` shows no category.
#[derive(Clone, PartialEq, Eq)]
pub enum RuleAction {
    /// Moves it.
    MoveTo(FolderId),
    /// Copies it.
    CopyTo(FolderId),
    /// Moves it to Deleted Items.
    Delete,
    /// Marks it as read.
    MarkRead,
    /// Says how important it is.
    SetImportance(Importance),
    /// Gives it these categories.
    Categorise(Vec<String>),
}

impl fmt::Debug for RuleAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MoveTo(folder) => f.debug_tuple("MoveTo").field(folder).finish(),
            Self::CopyTo(folder) => f.debug_tuple("CopyTo").field(folder).finish(),
            Self::Delete => f.write_str("Delete"),
            Self::MarkRead => f.write_str("MarkRead"),
            Self::SetImportance(importance) => {
                f.debug_tuple("SetImportance").field(importance).finish()
            }
            Self::Categorise(names) => write!(f, "Categorise({} names)", names.len()),
        }
    }
}

/// How mail is sent on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ForwardKind {
    /// As a forwarded message.
    Forward,
    /// As a file on a new message.
    AsAttachment,
    /// As it is, as if it had been sent there.
    Redirect,
}

/// Mail sent on to somebody. my-mail shows such rules, so that one can find them, and makes none: a hidden forward is
/// how a stolen mailbox is drained. `Debug` does not show to whom.
#[derive(Clone, PartialEq, Eq)]
pub struct Forward {
    /// How.
    pub kind: ForwardKind,
    /// To whom.
    pub to: Vec<Mailbox>,
}

impl fmt::Debug for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({} people)", self.kind, self.to.len())
    }
}

/// Why what a rule says cannot be changed here. It can be moved, switched and deleted all the same, unless
/// Outlook allows nothing ([`RuleLock::ReadOnly`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleLock {
    /// Outlook lets no other program change or delete it (`isReadOnly`).
    ReadOnly,
    /// It sends mail on.
    Forwards,
    /// It deletes mail for good.
    DeletesForGood,
    /// It has parts my-mail does not know, or not in full: their names at Microsoft, `conditions.somethingNew`.
    Unknown(Vec<String>),
}

/// A rule. `Debug` shows neither its name nor whom or what it is about.
#[derive(Clone, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own, answered yes or no"
)]
pub struct RuleRecord {
    /// Its id.
    pub id: RuleId,
    /// Its name.
    pub name: String,
    /// Its place among the others: lower ones first. The last of all when Outlook did not say it.
    pub order: i32,
    /// Whether it is on. On when Outlook did not say it, so that nobody takes a rule for stopped.
    pub is_on: bool,
    /// Outlook found something wrong with it and does not run it. It does not say what; a folder that is gone is
    /// the usual reason ([`GraphClient::lost_rule_folders`](crate::GraphClient::lost_rule_folders)).
    pub has_error: bool,
    /// Outlook lets nobody else change it.
    pub is_read_only: bool,
    /// A message must meet all of these. None: every message.
    pub tests: Vec<RuleTest>,
    /// A message that meets any of these is left alone.
    pub exceptions: Vec<RuleTest>,
    /// What is done.
    pub actions: Vec<RuleAction>,
    /// Then no other rule.
    pub stops: bool,
    /// Whom mail is sent on to.
    pub forwards: Vec<Forward>,
    /// Mail is deleted for good, past Deleted Items.
    pub deletes_for_good: bool,
    /// Parts that could not be read, or not in full.
    pub unknown: Vec<String>,
}

impl fmt::Debug for RuleRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleRecord")
            .field("id", &self.id)
            .field("order", &self.order)
            .field("is_on", &self.is_on)
            .field("has_error", &self.has_error)
            .field("tests", &self.tests)
            .field("exceptions", &self.exceptions)
            .field("actions", &self.actions)
            .field("stops", &self.stops)
            .field("forwards", &self.forwards)
            .field("lock", &self.lock())
            .finish_non_exhaustive()
    }
}

impl RuleRecord {
    /// Why it cannot be edited here; `None` when it can.
    #[must_use]
    pub fn lock(&self) -> Option<RuleLock> {
        if self.is_read_only {
            Some(RuleLock::ReadOnly)
        } else if !self.forwards.is_empty() {
            Some(RuleLock::Forwards)
        } else if self.deletes_for_good {
            Some(RuleLock::DeletesForGood)
        } else if !self.unknown.is_empty() {
            Some(RuleLock::Unknown(self.unknown.clone()))
        } else {
            None
        }
    }

    /// The folders it moves or copies mail to.
    pub fn folders(&self) -> impl Iterator<Item = &FolderId> {
        self.actions.iter().filter_map(|action| match action {
            RuleAction::MoveTo(folder) | RuleAction::CopyTo(folder) => Some(folder),
            _ => None,
        })
    }

    /// Whether it says something else than in `other`; its place, whether it is on and whether Outlook finds it
    /// wrong do not count.
    #[must_use]
    pub fn says_the_same_as(&self, other: &Self) -> bool {
        let said = |rule: &Self| Self {
            order: 0,
            is_on: true,
            has_error: false,
            ..rule.clone()
        };
        said(self) == said(other)
    }
}

/// Reads the parts of a rule and keeps the names of those it cannot read.
struct Reader {
    unknown: Vec<String>,
}

impl Reader {
    /// A rule's place and whether it is on, with the worst assumed of what is not said.
    fn place_and_switch(&mut self, rule: &Value) -> (i32, bool) {
        let order = rule["sequence"].as_i64();
        let order = order.and_then(|order| i32::try_from(order).ok());
        let is_on = rule["isEnabled"].as_bool();
        if is_on.is_none() {
            self.miss("rule", "isEnabled");
        }
        if order.is_none() {
            self.miss("rule", "sequence");
        }
        (order.unwrap_or(i32::MAX), is_on.unwrap_or(true))
    }

    fn miss(&mut self, part: &str, name: &str) {
        if self.unknown.len() < MAX_ENTRIES {
            self.unknown
                .push(text::one_line(&format!("{part}.{name}"), 128));
        }
    }

    /// A list of words. Words that had to be cleaned or cut are shown so, and the part is named: written back they
    /// would be others.
    fn words(&mut self, part: &str, name: &str, value: &Value) -> Vec<String> {
        let Some(raw) = value.as_array() else {
            self.miss(part, name);
            return Vec::new();
        };
        let mut is_whole = raw.len() <= MAX_ENTRIES;
        let mut words = Vec::new();
        for value in raw.iter().take(MAX_ENTRIES) {
            let word = text::one_line(value.as_str().unwrap_or_default(), MAX_TEXT_CHARS);
            is_whole &= value.as_str().is_some_and(|raw| raw == word) && !word.is_empty();
            if !word.is_empty() {
                words.push(word);
            }
        }
        if !is_whole {
            self.miss(part, name);
        }
        words
    }

    /// A list of people. Somebody without an address could not be written back.
    fn people(&mut self, part: &str, name: &str, value: &Value) -> Vec<Mailbox> {
        let Some(raw) = value.as_array() else {
            self.miss(part, name);
            return Vec::new();
        };
        let people: Vec<Mailbox> = raw
            .iter()
            .take(MAX_ENTRIES)
            .filter_map(messages::mailbox)
            .collect();
        if people.len() != raw.len() || people.iter().any(|person| person.address.is_empty()) {
            self.miss(part, name);
        }
        people
    }

    /// Conditions or exceptions.
    fn tests(&mut self, part: &str, value: Option<&Value>) -> Vec<RuleTest> {
        let mut tests = Vec::new();
        for (name, value) in self.parts(part, value) {
            let test = self.test(part, name, value);
            tests.extend(test);
        }
        tests
    }

    fn test(&mut self, part: &str, name: &str, value: &Value) -> Option<RuleTest> {
        if let Some((_, test)) = SWITCHES.iter().find(|(known, _)| *known == name) {
            return match value {
                Value::Bool(true) => Some(test.clone()),
                // "$false: The condition isn't used." (`New-InboxRule`)
                Value::Bool(false) => None,
                _ => {
                    self.miss(part, name);
                    None
                }
            };
        }
        let list = |words: Vec<String>, test: fn(Vec<String>) -> RuleTest| {
            (!words.is_empty()).then(|| test(words))
        };
        let people = |people: Vec<Mailbox>, test: fn(Vec<Mailbox>) -> RuleTest| {
            (!people.is_empty()).then(|| test(people))
        };
        match name {
            "fromAddresses" => people(self.people(part, name, value), RuleTest::From),
            "sentToAddresses" => people(self.people(part, name, value), RuleTest::SentTo),
            "senderContains" => list(self.words(part, name, value), RuleTest::FromHas),
            "recipientContains" => list(self.words(part, name, value), RuleTest::SentToHas),
            "subjectContains" => list(self.words(part, name, value), RuleTest::SubjectHas),
            "bodyContains" => list(self.words(part, name, value), RuleTest::BodyHas),
            "bodyOrSubjectContains" => {
                list(self.words(part, name, value), RuleTest::SubjectOrBodyHas)
            }
            "headerContains" => list(self.words(part, name, value), RuleTest::HeadersHave),
            "categories" => list(self.words(part, name, value), RuleTest::InCategory),
            _ => {
                let test = match name {
                    "importance" => messages::importance(value).map(RuleTest::OfImportance),
                    "sensitivity" => sensitivity(value).map(RuleTest::OfSensitivity),
                    "messageActionFlag" => value
                        .as_str()
                        .and_then(|flag| text::identifier(flag, 64))
                        .map(RuleTest::FlaggedFor),
                    "withinSizeRange" => size(value),
                    _ => None,
                };
                if test.is_none() {
                    self.miss(part, name);
                }
                test
            }
        }
    }

    /// The properties of a part that say something.
    fn parts<'a>(
        &mut self,
        part: &str,
        value: Option<&'a Value>,
    ) -> impl Iterator<Item = (&'a str, &'a Value)> + use<'a> {
        let object = match value {
            None | Some(Value::Null) => None,
            Some(Value::Object(object)) => Some(object),
            Some(_) => {
                self.miss(part, "");
                None
            }
        };
        object
            .into_iter()
            .flat_map(Map::iter)
            .filter(|(name, value)| {
                !value.is_null()
                    && !name.starts_with('@')
                    && value.as_array().is_none_or(|list| !list.is_empty())
            })
            .map(|(name, value)| (name.as_str(), value))
    }
}

fn sensitivity(value: &Value) -> Option<Sensitivity> {
    let all = [
        ("normal", Sensitivity::Normal),
        ("personal", Sensitivity::Personal),
        ("private", Sensitivity::Private),
        ("confidential", Sensitivity::Confidential),
    ];
    let value = value.as_str()?;
    let found = all
        .into_iter()
        .find(|(name, _)| value.eq_ignore_ascii_case(name));
    found.map(|(_, sensitivity)| sensitivity)
}

/// The name of a sensitivity in a rule.
pub(super) fn sensitivity_name(sensitivity: Sensitivity) -> &'static str {
    match sensitivity {
        Sensitivity::Normal => "normal",
        Sensitivity::Personal => "personal",
        Sensitivity::Private => "private",
        Sensitivity::Confidential => "confidential",
    }
}

fn size(value: &Value) -> Option<RuleTest> {
    let object = value.as_object()?;
    let bound = |name: &str| match object.get(name) {
        None | Some(Value::Null) => Some(None),
        Some(bound) => bound
            .as_u64()
            .and_then(|kb| u32::try_from(kb).ok())
            .map(Some),
    };
    let (least, most) = (bound("minimumSize")?, bound("maximumSize")?);
    (least.is_some() || most.is_some()).then_some(RuleTest::Size(least, most))
}

pub(crate) fn parse_rule(rule: &Value) -> Result<RuleRecord, &'static str> {
    let object = rule
        .as_object()
        .ok_or("a rule in the answer is not an object")?;
    let id = rule["id"]
        .as_str()
        .and_then(RuleId::from_stored)
        .ok_or("a rule in the answer has no usable id")?;
    let mut reader = Reader {
        unknown: Vec::new(),
    };
    let known = [
        "actions",
        "conditions",
        "displayName",
        "exceptions",
        "hasError",
        "id",
        "isEnabled",
        "isReadOnly",
        "sequence",
    ];
    for (name, value) in object {
        if !value.is_null() && !name.starts_with('@') && !known.contains(&name.as_str()) {
            reader.miss("rule", name);
        }
    }
    let mut actions = Vec::new();
    let mut forwards = Vec::new();
    let (mut stops, mut deletes_for_good) = (false, false);
    for (name, value) in reader.parts("actions", rule.get("actions")) {
        let mut forward = |reader: &mut Reader, kind| {
            // Shown even when nobody in it can be read: that mail is sent on is what matters.
            let to = reader.people("actions", name, value);
            forwards.push(Forward { kind, to });
        };
        let folder = || value.as_str().and_then(FolderId::from_stored);
        let action = match name {
            "forwardTo" => {
                forward(&mut reader, ForwardKind::Forward);
                continue;
            }
            "forwardAsAttachmentTo" => {
                forward(&mut reader, ForwardKind::AsAttachment);
                continue;
            }
            "redirectTo" => {
                forward(&mut reader, ForwardKind::Redirect);
                continue;
            }
            "assignCategories" => {
                let names = reader.words("actions", name, value);
                if !names.is_empty() {
                    actions.push(RuleAction::Categorise(names));
                }
                continue;
            }
            "delete" | "markAsRead" | "permanentDelete" | "stopProcessingRules" => {
                match (name, value) {
                    // "$false: The action isn't used."
                    (_, Value::Bool(false)) => {}
                    ("delete", Value::Bool(true)) => actions.push(RuleAction::Delete),
                    ("markAsRead", Value::Bool(true)) => actions.push(RuleAction::MarkRead),
                    ("permanentDelete", Value::Bool(true)) => deletes_for_good = true,
                    ("stopProcessingRules", Value::Bool(true)) => stops = true,
                    _ => reader.miss("actions", name),
                }
                continue;
            }
            "moveToFolder" => folder().map(RuleAction::MoveTo),
            "copyToFolder" => folder().map(RuleAction::CopyTo),
            "markImportance" => messages::importance(value).map(RuleAction::SetImportance),
            _ => None,
        };
        match action {
            Some(action) => actions.push(action),
            None => reader.miss("actions", name),
        }
    }
    let tests = reader.tests("conditions", rule.get("conditions"));
    let exceptions = reader.tests("exceptions", rule.get("exceptions"));
    let (order, is_on) = reader.place_and_switch(rule);
    let is = |name: &str| rule[name].as_bool();
    Ok(RuleRecord {
        id,
        name: text::one_line(
            rule["displayName"].as_str().unwrap_or_default(),
            MAX_TEXT_CHARS,
        ),
        order,
        is_on,
        has_error: is("hasError").unwrap_or(false),
        is_read_only: is("isReadOnly").unwrap_or(false),
        tests,
        exceptions,
        actions,
        stops,
        forwards,
        deletes_for_good,
        unknown: reader.unknown,
    })
}

/// Every folder the rules name, once.
pub(super) fn folders_of(rules: &[RuleRecord]) -> HashSet<&FolderId> {
    rules.iter().flat_map(RuleRecord::folders).collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn rule(changes: &Value) -> Value {
        let mut rule = json!({
            "id": "FAKErule1=", "displayName": "Travel", "sequence": 1, "isEnabled": true,
            "hasError": false, "isReadOnly": false
        });
        for (name, value) in changes.as_object().unwrap() {
            rule[name] = value.clone();
        }
        rule
    }

    fn read(changes: &Value) -> RuleRecord {
        parse_rule(&rule(changes)).unwrap()
    }

    #[test]
    fn every_condition_microsoft_has_is_known() {
        let person = json!([{"emailAddress": {"name": "Priya", "address": "priya@example.com"}}]);
        let mut all = json!({
            "bodyContains": ["a"], "bodyOrSubjectContains": ["a"], "categories": ["a"],
            "fromAddresses": person, "headerContains": ["a"], "importance": "high",
            "messageActionFlag": "followUp", "recipientContains": ["a"], "senderContains": ["a"],
            "sensitivity": "private", "sentToAddresses": person, "subjectContains": ["a"],
            "withinSizeRange": {"minimumSize": 1, "maximumSize": null}
        });
        for (name, _) in &SWITCHES {
            all[name] = json!(true);
        }
        // The resource type has 30 properties.
        assert_eq!(all.as_object().unwrap().len(), 30);
        let read = read(&json!({"conditions": all, "exceptions": all}));
        assert_eq!(read.lock(), None);
        assert_eq!((read.tests.len(), read.exceptions.len()), (30, 30));
        for test in &read.tests {
            assert!(all.get(test.graph_name()).is_some(), "{test:?}");
        }
    }

    #[test]
    fn what_is_not_used_says_nothing() {
        let read = read(&json!({
            "conditions": {"sentToMe": false, "hasAttachments": false, "subjectContains": [],
                "importance": null, "@odata.type": "x"},
            "actions": {"delete": false, "permanentDelete": false, "stopProcessingRules": false,
                "forwardTo": [], "markAsRead": false},
            "exceptions": null
        }));
        assert_eq!(read.lock(), None);
        assert!(read.tests.is_empty() && read.actions.is_empty() && !read.stops);
    }

    #[test]
    fn what_is_not_known_is_named_and_locks_the_rule() {
        let read = read(&json!({
            "conditions": {"somethingNew": ["x"], "sentToMe": "yes", "importance": "huge",
                "withinSizeRange": {}, "subjectContains": "x", "bodyContains": ["a\nb"],
                "senderContains": ["fine", 5], "sensitivity": 3, "messageActionFlag": "",
                "fromAddresses": [{"emailAddress": {"name": "Only a name"}}]},
            "exceptions": [1],
            "actions": {"playSound": true, "delete": 1, "moveToFolder": 7, "copyToFolder": "",
                "markImportance": "x", "assignCategories": ["a", ""], "markAsRead": true},
            "newProperty": 1
        }));
        let Some(RuleLock::Unknown(mut names)) = read.lock() else {
            panic!("{read:?}")
        };
        names.sort();
        assert_eq!(
            names,
            [
                "actions.assignCategories",
                "actions.copyToFolder",
                "actions.delete",
                "actions.markImportance",
                "actions.moveToFolder",
                "actions.playSound",
                "conditions.bodyContains",
                "conditions.fromAddresses",
                "conditions.importance",
                "conditions.messageActionFlag",
                "conditions.senderContains",
                "conditions.sensitivity",
                "conditions.sentToMe",
                "conditions.somethingNew",
                "conditions.subjectContains",
                "conditions.withinSizeRange",
                "exceptions.",
                "rule.newProperty",
            ]
        );
        // What could be read is shown all the same.
        assert!(
            read.tests
                .contains(&RuleTest::FromHas(vec!["fine".to_owned()]))
        );
        assert!(
            read.tests
                .contains(&RuleTest::BodyHas(vec!["a b".to_owned()]))
        );
        assert!(read.actions.contains(&RuleAction::MarkRead));
    }

    #[test]
    fn mail_that_is_sent_on_or_lost_is_seen() {
        for (name, kind) in [
            ("forwardTo", ForwardKind::Forward),
            ("forwardAsAttachmentTo", ForwardKind::AsAttachment),
            ("redirectTo", ForwardKind::Redirect),
        ] {
            let read =
                read(&json!({"actions": {name: [{"emailAddress": {"address": "x@example.com"}}]}}));
            assert_eq!(read.lock(), Some(RuleLock::Forwards));
            assert_eq!(
                (read.forwards[0].kind, read.forwards[0].to.len()),
                (kind, 1)
            );
            // Even when nobody can say to whom.
            let mut hidden = self::rule(&json!({}));
            hidden["actions"] = json!({name: "somebody"});
            assert_eq!(
                parse_rule(&hidden).unwrap().lock(),
                Some(RuleLock::Forwards)
            );
        }
        let read = read(&json!({"actions": {"permanentDelete": true}}));
        assert_eq!(read.lock(), Some(RuleLock::DeletesForGood));
        let read = self::read(&json!({"isReadOnly": true, "hasError": true}));
        assert_eq!(read.lock(), Some(RuleLock::ReadOnly));
        assert!(read.has_error);
    }

    #[test]
    fn a_rule_without_its_place_or_switch_is_locked_and_the_others_still_read() {
        let mut odd = rule(&json!({}));
        odd["sequence"] = Value::Null;
        odd["isEnabled"] = Value::Null;
        let read = parse_rule(&odd).unwrap();
        assert!(read.is_on && read.order == i32::MAX);
        let missing = ["rule.isEnabled", "rule.sequence"].map(str::to_owned);
        assert_eq!(read.lock(), Some(RuleLock::Unknown(missing.to_vec())));
        odd["id"] = Value::Null;
        assert!(parse_rule(&odd).is_err());
        assert!(parse_rule(&json!([])).is_err());
    }

    #[test]
    fn debug_shows_nobody_and_no_word() {
        let person = json!([{"emailAddress": {"name": "Priya", "address": "priya@example.com"}}]);
        let read = read(&json!({
            "conditions": {"fromAddresses": person, "subjectContains": ["booking"], "importance": "low",
                "sentToMe": true, "sensitivity": "normal", "withinSizeRange": {"maximumSize": 5}},
            "actions": {"forwardTo": person, "assignCategories": ["Planning"], "moveToFolder": "FAKEf",
                "copyToFolder": "FAKEg", "delete": true, "markAsRead": true, "markImportance": "low"}
        }));
        let shown = format!("{read:?}");
        for secret in ["Priya", "priya", "booking", "Planning", "Travel"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        assert!(shown.contains("fromAddresses(1 people)") && shown.contains("FAKEf"));
        assert_eq!(read.folders().count(), 2);
    }

    proptest! {
        /// Whatever stands in a part Microsoft adds one day: the rule is locked, or it says nothing.
        #[test]
        fn nothing_is_lost_unseen(name in "[a-z]{1,12}[A-Z][a-z]{1,8}X", word in ".{1,20}") {
            for part in ["conditions", "exceptions", "actions"] {
                let read = read(&json!({part: {&name: [&word]}}));
                prop_assert_eq!(read.lock(), Some(RuleLock::Unknown(vec![format!("{part}.{name}")])));
            }
        }
    }
}
