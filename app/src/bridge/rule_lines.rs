//! A line of the rule editor (DESIGN §3.42): one condition, exception or action as its fields show it, and the
//! part of a rule it stands for. Plain Rust, tested without Qt.
//!
//! A line of a rule that was opened stands for what the rule said until the user changes it, and so does each entry of a field that is still
//! there after a change: only what was typed is read anew. A rule that never fitted anything must not begin to act because it was looked at.
//!
//! What is typed is kept as it was typed; the rule is read from it. Several words or addresses in one field have
//! commas between them, and one that has a comma itself stands in quotes. People may have semicolons between them, and
//! "Green Line <green@example.com>" stands for the address.

use my_mail_core::{
    Importance, RuleAction, RuleFolder, RuleMailKind, RulePerson, RulePrivacy, RuleTest, RuleToMe,
    RulesAt,
};

use super::rules_text::phrases;

/// What a condition looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    From,
    To,
    Subject,
    Text,
    SubjectOrText,
    Category,
    Files,
    Importance,
    ToMe,
    Kind,
    Size,
    Headers,
    Privacy,
    /// Only shown: Microsoft's own word stands in it.
    Flagged,
}

/// What the last field of a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Field {
    #[default]
    None,
    Text,
    Choice,
    Folder,
}

impl Field {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Text => "text",
            Self::Choice => "choice",
            Self::Folder => "folder",
        }
    }
}

const IMPORTANCES: [Importance; 3] = [Importance::High, Importance::Normal, Importance::Low];
const WAYS: [RuleToMe; 5] = [
    RuleToMe::To,
    RuleToMe::Cc,
    RuleToMe::ToOrCc,
    RuleToMe::Only,
    RuleToMe::Not,
];
/// The first two are those this computer knows too.
const KINDS: [RuleMailKind; 11] = [
    RuleMailKind::MeetingRequest,
    RuleMailKind::MeetingResponse,
    RuleMailKind::AutomaticReply,
    RuleMailKind::AutomaticForward,
    RuleMailKind::NonDeliveryReport,
    RuleMailKind::ReadReceipt,
    RuleMailKind::ApprovalRequest,
    RuleMailKind::Signed,
    RuleMailKind::Encrypted,
    RuleMailKind::PermissionControlled,
    RuleMailKind::Voicemail,
];
const PRIVACIES: [RulePrivacy; 4] = [
    RulePrivacy::Normal,
    RulePrivacy::Personal,
    RulePrivacy::Private,
    RulePrivacy::Confidential,
];

fn place<T: PartialEq>(all: &[T], one: &T) -> usize {
    all.iter().position(|other| other == one).unwrap_or(0)
}

/// Somebody of a rule that was read, as the field shows them: with the address, except for one of Exchange's own
/// ("/o=…/cn=…"), which says nothing to anybody. Where the name alone could mean somebody else, the address stays.
fn shown(one: &RulePerson, all: &[RulePerson]) -> String {
    let is_other = |other: &RulePerson| other.name == one.name && other.address != one.address;
    if one.name.is_empty() {
        one.address.clone()
    } else if one.has_exchange_address()
        && !one.name.contains(['@', '<'])
        && !all.iter().any(is_other)
    {
        one.name.clone()
    } else {
        format!("{} <{}>", one.name, one.address)
    }
}

/// Several entries of one field: "a, b", with quotes round one that has a comma or quotes itself.
fn joined(entries: impl Iterator<Item = String>, of: Listed) -> String {
    let entry = |entry: String| {
        if entry.contains([',', '"'])
            || (of == Listed::People && entry.contains(';'))
            || entry.starts_with(CURLY)
            || entry.trim() != entry
        {
            format!("\"{}\"", entry.replace('"', "\"\""))
        } else {
            entry
        }
    };
    entries.map(entry).collect::<Vec<_>>().join(", ")
}

/// What the entries of a field are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listed {
    Words,
    /// Names and addresses, as mail programs write them.
    People,
}

impl Listed {
    const fn of(what: What) -> Self {
        match what {
            What::From | What::To => Self::People,
            _ => Self::Words,
        }
    }
}

/// "Green Line <green@example.com>" or "<green@example.com>": the name and the address.
fn form(entry: &str) -> Option<(&str, &str)> {
    let (name, address) = entry.strip_suffix('>')?.rsplit_once('<')?;
    Some((name.trim(), address.trim()))
}

/// How quotes begin that a phone or a word processor writes.
const CURLY: [char; 2] = ['“', '„'];

/// The entries of a field; the empty ones between two commas are none. `None` when nobody can say which they are:
/// quotes that are not closed, or something behind them.
fn entries(text: &str, of: Listed) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut entry = String::new();
    // What stood in quotes keeps its spaces.
    let (mut in_quotes, mut was_quoted) = (false, false);
    let mut letters = text.chars().peekable();
    let mut end = |entry: &mut String, was_quoted: &mut bool| {
        let whole = std::mem::take(entry);
        let whole = if std::mem::take(was_quoted) {
            whole
        } else {
            let whole = whole.trim().to_owned();
            // A comma between “these” is as likely one of the words.
            let inside = whole.strip_prefix(CURLY);
            if inside.is_some_and(|inside| !inside.contains(['”', '“'])) {
                return false;
            }
            whole
        };
        if !whole.is_empty() {
            found.push(whole);
        }
        true
    };
    while let Some(letter) = letters.next() {
        match letter {
            '"' if in_quotes && letters.peek() == Some(&'"') => {
                letters.next();
                entry.push('"');
            }
            '"' if in_quotes => in_quotes = false,
            '"' if entry.trim().is_empty() && !was_quoted => {
                entry.clear();
                (in_quotes, was_quoted) = (true, true);
            }
            ',' | ';' if !in_quotes && (letter == ',' || of == Listed::People) => {
                if !end(&mut entry, &mut was_quoted) {
                    return None;
                }
            }
            // "Line, Green" <green@example.com>
            '<' if was_quoted && !in_quotes && of == Listed::People => {
                entry.push_str(" <");
                was_quoted = false;
            }
            letter if was_quoted && !in_quotes => {
                if !letter.is_whitespace() {
                    return None;
                }
            }
            letter => entry.push(letter),
        }
    }
    (!in_quotes && end(&mut entry, &mut was_quoted)).then_some(found)
}

/// The sizes in a field, in KB: "5000", "5,000 KB" (`separator` is the system's), "5 MB", "100 and 5000 KB". `None` when
/// something of it is not understood for certain: a rule that takes 5 for 5,000 deletes nearly everything.
fn sizes(text: &str, separator: &str) -> Option<Vec<u32>> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return Some(Vec::new());
    }
    let parts: Vec<&str> = match text
        .split_once(" and ")
        .or_else(|| text.split_once(['-', '–']))
    {
        Some((one, other)) => vec![one, other],
        None => vec![&text],
    };
    let one = |part: &&str| {
        let part = part.trim();
        let letters = part.find(char::is_alphabetic).unwrap_or(part.len());
        let (number, unit) = part.split_at(letters);
        let is_large = match unit {
            "" => None,
            "kb" => Some(false),
            "mb" => Some(true),
            _ => return None,
        };
        let number = number_of(number.trim(), separator)?;
        Some((number, is_large))
    };
    let parts: Vec<(u32, Option<bool>)> = parts.iter().map(one).collect::<Option<_>>()?;
    // "5 and 10 MB" can mean either.
    let has_large = parts.iter().any(|(_, is_large)| *is_large == Some(true));
    if has_large && parts.iter().any(|(_, is_large)| is_large.is_none()) {
        return None;
    }
    let in_kb = |(number, is_large): (u32, Option<bool>)| {
        number.checked_mul(if is_large == Some(true) { 1024 } else { 1 })
    };
    parts.into_iter().map(in_kb).collect()
}

/// A whole number, plain or with its thousands apart as the system writes them.
fn number_of(text: &str, separator: &str) -> Option<u32> {
    let is_digits = |text: &str| !text.is_empty() && text.bytes().all(|one| one.is_ascii_digit());
    if is_digits(text) {
        return text.parse().ok();
    }
    // The keyboard has no thin space, and no curly apostrophe.
    let plain = |text: &str| -> String {
        let letter = |letter: char| match letter {
            '’' => '\'',
            letter if letter.is_whitespace() => ' ',
            letter => letter,
        };
        text.chars().map(letter).collect()
    };
    let (text, separator) = (plain(text), plain(separator));
    if separator.is_empty() {
        return None;
    }
    let groups: Vec<&str> = text.split(separator.as_str()).collect();
    let (first, rest) = groups.split_first()?;
    let (last, middle) = rest.split_last()?;
    // In India the groups before the last have two digits.
    let is_apart = |size: usize| {
        (1..=size).contains(&first.len()) && middle.iter().all(|group| group.len() == size)
    };
    let is_number = last.len() == 3
        && (is_apart(3) || is_apart(2))
        && groups.iter().all(|group| is_digits(group));
    is_number.then(|| groups.concat().parse().ok()).flatten()
}

/// What is wrong with what was typed, before the core looks at the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unclear {
    /// "is" with something that is no address.
    NoAddress,
    /// A size that could mean something else than the user thinks, or that no message has.
    Size,
    /// Quotes that are not closed, or that keep spaces apart which would be lost.
    Quotes,
    /// "has" with something that is in nobody's name and in no address.
    Nobody,
}

/// What a line was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    test: RuleTest,
    how: usize,
    text: String,
    choice: usize,
}

/// A condition or an exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TestLine {
    pub(crate) what: What,
    /// Which of the ways to look at it.
    pub(crate) how: usize,
    pub(crate) text: String,
    pub(crate) choice: usize,
    /// What the rule said when it was read, with the fields that show it. Its people go back as they came, and a field shows their names.
    stored: Option<Box<Stored>>,
    /// What the text says for [`What::Size`]; `None`: it isn't understood.
    sizes: Option<Vec<u32>>,
}

impl TestLine {
    pub(crate) fn new(what: What) -> Self {
        Self {
            what,
            how: 0,
            text: String::new(),
            choice: 0,
            stored: None,
            sizes: Some(Vec::new()),
        }
    }

    pub(crate) fn of(test: &RuleTest) -> Self {
        let line = Self::showing(test);
        let stored = Stored {
            test: test.clone(),
            how: line.how,
            text: line.text.clone(),
            choice: line.choice,
        };
        Self {
            stored: Some(Box::new(stored)),
            ..line
        }
    }

    /// Its fields.
    fn showing(test: &RuleTest) -> Self {
        let words = |what, how, words: &[String]| Self {
            how,
            text: joined(words.iter().cloned(), Listed::of(what)),
            ..Self::new(what)
        };
        let people = |what, people: &[RulePerson]| Self {
            text: joined(people.iter().map(|one| shown(one, people)), Listed::People),
            ..Self::new(what)
        };
        let choice = |what, choice| Self {
            choice,
            ..Self::new(what)
        };
        match test {
            RuleTest::From(list) => people(What::From, list),
            RuleTest::FromHas(list) => words(What::From, 1, list),
            RuleTest::SentTo(list) => people(What::To, list),
            RuleTest::SentToHas(list) => words(What::To, 1, list),
            RuleTest::SubjectHas(list) => words(What::Subject, 0, list),
            RuleTest::TextHas(list) => words(What::Text, 0, list),
            RuleTest::SubjectOrTextHas(list) => words(What::SubjectOrText, 0, list),
            RuleTest::HeadersHave(list) => words(What::Headers, 0, list),
            RuleTest::InCategory(list) => words(What::Category, 0, list),
            RuleTest::WithFiles => Self::new(What::Files),
            RuleTest::OfImportance(one) => choice(What::Importance, place(&IMPORTANCES, one)),
            RuleTest::ToMe(one) => choice(What::ToMe, place(&WAYS, one)),
            RuleTest::OfKind(one) => choice(What::Kind, place(&KINDS, one)),
            RuleTest::OfPrivacy(one) => choice(What::Privacy, place(&PRIVACIES, one)),
            RuleTest::FlaggedFor(word) => Self {
                text: word.clone(),
                ..Self::new(What::Flagged)
            },
            RuleTest::Size { least, most } => {
                let (how, sizes) = match (least, most) {
                    (Some(least), Some(most)) => (2, format!("{least} and {most}")),
                    (None, Some(most)) => (1, most.to_string()),
                    (Some(least), None) => (0, least.to_string()),
                    (None, None) => (0, String::new()),
                };
                Self {
                    how,
                    text: sizes,
                    sizes: Some([*least, *most].into_iter().flatten().collect()),
                    ..Self::new(What::Size)
                }
            }
        }
    }

    /// What the rule says there, while the fields are as they were.
    fn untouched(&self) -> Option<&RuleTest> {
        let stored = self.stored.as_ref()?;
        let is_it =
            (stored.how, &stored.text, stored.choice) == (self.how, &self.text, self.choice);
        is_it.then_some(&stored.test)
    }

    /// Who the rule named when it was read.
    fn known(&self) -> &[RulePerson] {
        self.stored
            .as_ref()
            .map_or(&[], |stored| stored.test.people())
    }

    /// The words the rule had there when it was read, while the line looks for words in the same way.
    fn words(&self) -> &[String] {
        let stored = self.stored.as_ref().filter(|stored| stored.how == self.how);
        stored.map_or(&[], |stored| stored.test.words())
    }

    pub(crate) fn test(&self) -> RuleTest {
        if let Some(test) = self.untouched() {
            return test.clone();
        }
        // What isn't understood says nothing.
        let words = || entries(&self.text, Listed::Words).unwrap_or_default();
        let pieces = || self.pieces().unwrap_or_default();
        match (self.what, self.how) {
            (What::From, 0) => RuleTest::From(self.persons()),
            (What::From, _) => RuleTest::FromHas(pieces()),
            (What::To, 0) => RuleTest::SentTo(self.persons()),
            (What::To, _) => RuleTest::SentToHas(pieces()),
            (What::Subject, _) => RuleTest::SubjectHas(words()),
            (What::Text, _) => RuleTest::TextHas(words()),
            (What::SubjectOrText, _) => RuleTest::SubjectOrTextHas(words()),
            (What::Headers, _) => RuleTest::HeadersHave(words()),
            (What::Category, _) => RuleTest::InCategory(words()),
            (What::Files, _) => RuleTest::WithFiles,
            (What::Importance, _) => RuleTest::OfImportance(
                IMPORTANCES
                    .get(self.choice)
                    .copied()
                    .unwrap_or(Importance::High),
            ),
            (What::ToMe, _) => {
                RuleTest::ToMe(WAYS.get(self.choice).copied().unwrap_or(RuleToMe::To))
            }
            (What::Kind, _) => {
                let kind = KINDS.get(self.choice).copied();
                RuleTest::OfKind(kind.unwrap_or(RuleMailKind::MeetingRequest))
            }
            (What::Privacy, _) => {
                let privacy = PRIVACIES.get(self.choice).copied();
                RuleTest::OfPrivacy(privacy.unwrap_or(RulePrivacy::Private))
            }
            (What::Flagged, _) => RuleTest::FlaggedFor(self.text.clone()),
            (What::Size, how) => {
                let (least, most) = match (how, self.sizes.as_deref()) {
                    (0, Some([least])) => (Some(*least), None),
                    (1, Some([most])) => (None, Some(*most)),
                    (2, Some([one, other])) => (Some(*one.min(other)), Some(*one.max(other))),
                    // Half of it is nothing yet.
                    _ => (None, None),
                };
                RuleTest::Size { least, most }
            }
        }
    }

    /// Takes in what is typed. `separator` stands between the thousands of a number.
    pub(crate) fn write(&mut self, text: &str, separator: &str) {
        text.clone_into(&mut self.text);
        if self.what == What::Size {
            self.sizes = sizes(text, separator);
        }
    }

    /// Who is meant: somebody the rule named already, "Green Line Travel <booking@example.com>", or an address alone.
    fn persons(&self) -> Vec<RulePerson> {
        let known = self.known();
        // Two that look the same are taken one after the other.
        let mut left: Vec<&RulePerson> = known.iter().collect();
        let mut person = |entry: String| {
            if let Some(at) = left.iter().position(|one| shown(one, known) == entry) {
                return left.remove(at).clone();
            }
            let (name, address) = match form(&entry) {
                Some((name, address)) => (name.to_owned(), address.to_owned()),
                None => (String::new(), entry),
            };
            if !name.is_empty() {
                return RulePerson { name, address };
            }
            let known = known.iter().find(|one| one.address == address);
            known.cloned().unwrap_or(RulePerson { name, address })
        };
        let entries = entries(&self.text, Listed::People).unwrap_or_default();
        entries.into_iter().map(&mut person).collect()
    }

    /// What a name or an address is to have: words, or the address of somebody written with their name. `None` when one
    /// of them is in no name and in no address, so that it would never be found.
    fn pieces(&self) -> Option<Vec<String>> {
        let entries = entries(&self.text, Listed::People)?;
        let has_form = entries.iter().any(|entry| {
            form(entry).is_some_and(|(name, _)| !name.is_empty()) && !self.words().contains(entry)
        });
        // "Line, Green <green@example.com>" is one person, and "Line" alone is many.
        if has_form && entries.iter().any(|entry| !entry.contains('@')) {
            return None;
        }
        let piece = |entry: String| {
            // The rule had it: whether it ever fits is said, and it is not made to.
            if self.words().contains(&entry) {
                return Some(entry);
            }
            let Some((_, address)) = form(&entry) else {
                let is_found = RuleTest::FromHas(vec![entry.clone()]).can_match();
                return is_found.then_some(entry);
            };
            let person = RulePerson {
                name: String::new(),
                address: address.to_owned(),
            };
            person.has_address().then_some(person.address)
        };
        entries.into_iter().map(piece).collect()
    }

    /// Another way to look at it. What stands there goes along where it can be said that way too; otherwise it is asked
    /// for again.
    pub(crate) fn set_how(&mut self, how: usize) {
        if how == self.how || how >= self.hows().len() {
            return;
        }
        if matches!(self.what, What::From | What::To) {
            let addresses: Vec<String> = if how == 0 {
                self.pieces().unwrap_or_default()
            } else {
                self.persons().into_iter().map(|one| one.address).collect()
            };
            let is_address = |address: &String| {
                let person = RulePerson {
                    name: String::new(),
                    address: address.clone(),
                };
                person.has_address()
            };
            if addresses.iter().all(is_address) && !addresses.is_empty() {
                self.text = joined(addresses.into_iter(), Listed::People);
                self.how = how;
                return;
            }
            self.how = how;
            if self.unclear().is_some() {
                self.text.clear();
            }
        }
        self.how = how;
    }

    /// Why this line can't be saved as it is typed.
    pub(crate) fn unclear(&self) -> Option<Unclear> {
        if self.untouched().is_some() {
            return None;
        }
        // Spaces that stood in quotes would be lost, and a shorter word is in more names. What the rule had stays as it is.
        let is_whole = |words: Vec<String>| {
            let mut words = words.iter();
            words.all(|one| one.trim() == one || self.words().contains(one))
        };
        match self.field() {
            Field::Text if self.text.trim().is_empty() => None,
            Field::Text if self.what == What::Size => {
                let test = self.test();
                (test.is_empty() || !test.can_match()).then_some(Unclear::Size)
            }
            Field::Text if matches!(self.what, What::From | What::To) => {
                if entries(&self.text, Listed::People).is_none() {
                    return Some(Unclear::Quotes);
                }
                if self.how > 0 {
                    return match self.pieces() {
                        None => Some(Unclear::Nobody),
                        Some(pieces) => (!is_whole(pieces)).then_some(Unclear::Quotes),
                    };
                }
                // Who was there already may have an address of Exchange's own, which only its server knows.
                let is_address = |one: &RulePerson| {
                    one.has_address()
                        || (one.has_exchange_address()
                            && self
                                .known()
                                .iter()
                                .any(|known| known.address == one.address))
                        || self.known().contains(one)
                };
                (!self.persons().iter().all(is_address)).then_some(Unclear::NoAddress)
            }
            Field::Text => {
                let words = entries(&self.text, Listed::Words);
                (!words.is_some_and(is_whole)).then_some(Unclear::Quotes)
            }
            _ => None,
        }
    }

    pub(crate) const fn field(&self) -> Field {
        match self.what {
            What::Files | What::Flagged => Field::None,
            What::Category | What::Importance | What::ToMe | What::Kind | What::Privacy => {
                Field::Choice
            }
            _ => Field::Text,
        }
    }

    pub(crate) const fn placeholder(&self) -> &'static str {
        match (self.what, self.how) {
            (What::From | What::To, 0) => phrases::ADDRESSES,
            (What::Size, 2) => phrases::TWO_SIZES,
            (What::Size, _) => phrases::KILOBYTES,
            (What::Category, _) => phrases::CHOOSE_CATEGORY,
            _ => phrases::WORDS,
        }
    }

    /// The ways to look at it; empty where there is nothing to say between the first field and the last.
    pub(crate) const fn hows(&self) -> &'static [&'static str] {
        match self.what {
            What::From | What::To => &[phrases::IS, phrases::HAS],
            What::Subject | What::Text | What::SubjectOrText => &[phrases::HAS],
            What::Headers => &[phrases::HAVE],
            What::Category | What::Importance | What::Privacy | What::Kind => &[phrases::IS],
            What::Size => &[phrases::AT_LEAST, phrases::AT_MOST, phrases::BETWEEN],
            What::Files | What::ToMe | What::Flagged => &[],
        }
    }

    /// What can be chosen in the last field, for an account whose rules can run `at` a server. Categories are the
    /// account's own.
    pub(crate) fn choices(&self, at: Option<RulesAt>) -> Vec<&'static str> {
        match self.what {
            What::Importance => phrases::IMPORTANCES.to_vec(),
            What::ToMe => phrases::TO_ME_WAYS.to_vec(),
            What::Privacy => phrases::PRIVACIES.to_vec(),
            // This computer knows the first two; one that is chosen already stays.
            What::Kind if at == Some(RulesAt::Microsoft) || self.choice > 1 => {
                phrases::KINDS.to_vec()
            }
            What::Kind => phrases::KINDS[..2].to_vec(),
            _ => Vec::new(),
        }
    }

    /// The categories it names.
    pub(crate) fn names(&self) -> Vec<String> {
        if let Some(test) = self.untouched() {
            return test.words().to_vec();
        }
        entries(&self.text, Listed::Words).unwrap_or_default()
    }

    pub(crate) fn set_name(&mut self, name: &str) {
        self.text = joined(std::iter::once(name.to_owned()), Listed::Words);
    }

    /// Another thing to look at. Words stay where they still are words.
    pub(crate) fn set_what(&mut self, what: What) {
        if what == self.what {
            return;
        }
        let kept = |what| {
            matches!(
                what,
                What::Subject | What::Text | What::SubjectOrText | What::Headers
            )
        };
        let text = if kept(what) && kept(self.what) {
            std::mem::take(&mut self.text)
        } else {
            String::new()
        };
        *self = Self {
            text,
            ..Self::new(what)
        };
    }
}

/// What a condition can look at, for an account whose rules can run `at` a server; with what `line` looks at.
pub(crate) fn whats(at: Option<RulesAt>, line: What) -> Vec<What> {
    let mut whats = vec![
        What::From,
        What::To,
        What::Subject,
        What::Text,
        What::SubjectOrText,
        What::Files,
        What::ToMe,
        What::Importance,
        What::Category,
        What::Kind,
        What::Size,
    ];
    if at == Some(RulesAt::Microsoft) {
        whats.extend([What::Headers, What::Privacy]);
    }
    if !whats.contains(&line) {
        whats.push(line);
    }
    whats
}

pub(crate) const fn what_word(what: What, has_labels: bool) -> &'static str {
    match what {
        What::From => phrases::FROM,
        What::To => phrases::TO,
        What::Subject => phrases::SUBJECT,
        What::Text => phrases::TEXT,
        What::SubjectOrText => phrases::SUBJECT_OR_TEXT,
        What::Category if has_labels => phrases::LABEL,
        What::Category => phrases::CATEGORY,
        What::Files => phrases::FILES,
        What::Importance => phrases::IMPORTANCE,
        What::ToMe => phrases::TO_ME,
        What::Kind => phrases::KIND,
        What::Size => phrases::SIZE,
        What::Headers => phrases::HEADERS,
        What::Privacy => phrases::PRIVACY,
        What::Flagged => phrases::FLAGGED,
    }
}

/// What an action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deed {
    Move,
    Copy,
    Categorise,
    Flag,
    Read,
    Importance(Importance),
    Delete,
}

/// An action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionLine {
    pub(crate) deed: Deed,
    pub(crate) folder: Option<RuleFolder>,
    pub(crate) names: Vec<String>,
    /// Which action of the rule that was opened it is a part of, where one has several lines.
    part_of: Option<usize>,
}

impl ActionLine {
    pub(crate) fn new(deed: Deed) -> Self {
        Self {
            deed,
            folder: None,
            names: Vec::new(),
            part_of: None,
        }
    }

    /// The lines of `actions`.
    pub(crate) fn all(actions: &[RuleAction<RuleFolder>]) -> Vec<Self> {
        let lines = actions.iter().enumerate().flat_map(|(at, action)| {
            let mut lines = Self::of(action);
            for line in &mut lines {
                line.part_of = Some(at);
            }
            lines
        });
        lines.collect()
    }

    /// The lines of each action: those that were one are one again.
    pub(crate) fn by_action(lines: &[Self]) -> impl Iterator<Item = &[Self]> {
        lines.chunk_by(|one, other| {
            one.deed == Deed::Categorise
                && other.deed == Deed::Categorise
                && one.part_of.is_some()
                && one.part_of == other.part_of
        })
    }

    /// The actions of `lines`.
    pub(crate) fn actions(lines: &[Self]) -> Vec<RuleAction<RuleFolder>> {
        let action = |lines: &[Self]| match lines {
            [line] => line.action(),
            lines => {
                let names = lines.iter().flat_map(|line| line.names.iter().cloned());
                RuleAction::Categorise(names.collect())
            }
        };
        Self::by_action(lines).map(action).collect()
    }

    fn of(action: &RuleAction<RuleFolder>) -> Vec<Self> {
        let folder = |deed, folder: &RuleFolder| Self {
            folder: Some(folder.clone()),
            ..Self::new(deed)
        };
        vec![match action {
            RuleAction::MoveTo(one) => folder(Deed::Move, one),
            RuleAction::CopyTo(one) => folder(Deed::Copy, one),
            RuleAction::Delete => Self::new(Deed::Delete),
            RuleAction::MarkRead => Self::new(Deed::Read),
            RuleAction::Flag => Self::new(Deed::Flag),
            RuleAction::SetImportance(importance) => Self::new(Deed::Importance(*importance)),
            RuleAction::Categorise(names) if names.is_empty() => Self::new(Deed::Categorise),
            // A line for each, so that one can be taken away.
            RuleAction::Categorise(names) => {
                let line = |name: &String| Self {
                    names: vec![name.clone()],
                    ..Self::new(Deed::Categorise)
                };
                return names.iter().map(line).collect();
            }
        }]
    }

    fn action(&self) -> RuleAction<RuleFolder> {
        let folder = || {
            self.folder.clone().unwrap_or_else(|| RuleFolder {
                id: None,
                server: None,
                name: my_mail_core::FolderName::new(""),
            })
        };
        match self.deed {
            Deed::Move => RuleAction::MoveTo(folder()),
            Deed::Copy => RuleAction::CopyTo(folder()),
            Deed::Categorise => RuleAction::Categorise(self.names.clone()),
            Deed::Flag => RuleAction::Flag,
            Deed::Read => RuleAction::MarkRead,
            Deed::Importance(importance) => RuleAction::SetImportance(importance),
            Deed::Delete => RuleAction::Delete,
        }
    }

    pub(crate) const fn field(&self) -> Field {
        match self.deed {
            Deed::Move | Deed::Copy => Field::Folder,
            Deed::Categorise => Field::Choice,
            _ => Field::None,
        }
    }

    /// Something else is done; the folder stays where one is wanted again.
    pub(crate) fn set_deed(&mut self, deed: Deed) {
        if deed == self.deed {
            return;
        }
        let folder = self.folder.take();
        *self = Self::new(deed);
        if self.field() == Field::Folder {
            self.folder = folder;
        }
    }
}

/// What can be done, for an account whose rules can run `at` a server: nothing that neither the server nor this
/// computer does. With what `line` does already.
pub(crate) fn deeds(at: Option<RulesAt>, line: Deed) -> Vec<Deed> {
    let mut deeds = vec![Deed::Move];
    if at == Some(RulesAt::Microsoft) {
        deeds.push(Deed::Copy);
    }
    deeds.extend([Deed::Categorise, Deed::Flag, Deed::Read]);
    if at.is_some() {
        deeds.push(Deed::Importance(Importance::High));
    }
    deeds.push(Deed::Delete);
    if !deeds.contains(&line) {
        deeds.push(line);
    }
    deeds
}

pub(crate) const fn deed_word(deed: Deed, has_labels: bool) -> &'static str {
    match deed {
        Deed::Move => "Move to",
        Deed::Copy => "Copy to",
        Deed::Categorise if has_labels => "Label",
        Deed::Categorise => "Category",
        Deed::Flag => "Flag",
        Deed::Read => "Mark as read",
        Deed::Importance(Importance::High) => "Mark as important",
        Deed::Importance(Importance::Normal) => phrases::IMPORTANCE_NORMAL,
        Deed::Importance(Importance::Low) => phrases::IMPORTANCE_LOW,
        Deed::Delete => "Delete",
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::bridge::rules_text::tests::folder;

    /// Every test the lines have to give back as it was.
    fn tests() -> Vec<RuleTest> {
        let words = || {
            vec![
                "booking".to_owned(),
                "a, b".to_owned(),
                "say \"x\"".to_owned(),
            ]
        };
        let people = || {
            vec![
                RulePerson {
                    name: "Line, Green".to_owned(),
                    address: "green@example.com".to_owned(),
                },
                RulePerson {
                    name: String::new(),
                    address: "blue@example.com".to_owned(),
                },
            ]
        };
        let mut all = vec![
            RuleTest::From(people()),
            RuleTest::FromHas(words()),
            RuleTest::SentTo(people()),
            RuleTest::SentToHas(words()),
            RuleTest::SubjectHas(words()),
            RuleTest::TextHas(words()),
            RuleTest::SubjectOrTextHas(words()),
            RuleTest::HeadersHave(words()),
            RuleTest::InCategory(words()),
            RuleTest::WithFiles,
            RuleTest::FlaggedFor("followUp".to_owned()),
        ];
        all.extend(IMPORTANCES.map(RuleTest::OfImportance));
        all.extend(WAYS.map(RuleTest::ToMe));
        all.extend(KINDS.map(RuleTest::OfKind));
        all.extend(PRIVACIES.map(RuleTest::OfPrivacy));
        for (least, most) in [(Some(5), None), (None, Some(9)), (Some(5), Some(9))] {
            all.push(RuleTest::Size { least, most });
        }
        all
    }

    #[test]
    fn every_condition_comes_back_as_it_was() {
        for test in tests() {
            let line = TestLine::of(&test);
            assert!(line.test() == test, "{test:?}");
            assert_eq!(line.unclear(), None);
            assert!(whats(None, line.what).contains(&line.what));
            assert!(line.hows().is_empty() || line.how < line.hows().len());
            if line.field() == Field::Choice && line.what != What::Category {
                assert!(line.choice < line.choices(None).len(), "{test:?}");
            }
        }
    }

    /// Rules that were made before my-mail looked so closely, or elsewhere: they never fitted anything, and say so.
    #[test]
    fn a_line_that_never_fitted_does_not_begin_to() {
        let person = |name: &str, address: &str| RulePerson {
            name: name.to_owned(),
            address: address.to_owned(),
        };
        let dead = "Green Line <green@example.com>".to_owned();
        for (test, more, both) in [
            (
                RuleTest::FromHas(vec![dead.clone()]),
                "@example.com",
                RuleTest::FromHas(vec![dead.clone(), "@example.com".to_owned()]),
            ),
            (
                RuleTest::SentTo(vec![person("", "Green Line")]),
                "Blue <blue@example.com>",
                RuleTest::SentTo(vec![
                    person("", "Green Line"),
                    person("Blue", "blue@example.com"),
                ]),
            ),
            (
                RuleTest::SubjectHas(vec![" sale ".to_owned()]),
                "offer",
                RuleTest::SubjectHas(vec![" sale ".to_owned(), "offer".to_owned()]),
            ),
        ] {
            let mut line = TestLine::of(&test);
            assert!(line.test() == test && line.unclear().is_none(), "{test:?}");
            let text = line.text.clone();
            // Something is written beside it, and taken away again.
            line.write(&format!("{text}, {more}"), ",");
            assert!(line.test() == both, "{test:?}");
            line.write(&text, ",");
            assert!(line.test() == test, "{test:?}");
        }
        let test = RuleTest::Size {
            least: Some(9),
            most: Some(5),
        };
        let mut line = TestLine::of(&test);
        assert!(line.test() == test && !line.test().can_match());
        line.write("9 and 5", ",");
        assert!(line.test() == test, "that is what stood there");
        // What is typed now is understood as before.
        line.write("8 and 5", ",");
        let typed = RuleTest::Size {
            least: Some(5),
            most: Some(8),
        };
        assert_eq!(line.test(), typed);
        // Another way is another question.
        let mut line = TestLine::of(&RuleTest::FromHas(vec![dead]));
        line.set_how(0);
        assert_eq!(line.text, "Green Line <green@example.com>");
        assert_eq!(
            line.test(),
            RuleTest::From(vec![person("Green Line", "green@example.com")])
        );
    }

    #[test]
    fn the_words_and_the_values_go_together() {
        let word = |test| {
            let line = TestLine::of(&test);
            line.choices(None)[line.choice]
        };
        assert_eq!(
            word(RuleTest::OfImportance(Importance::Low)),
            "Not important"
        );
        assert_eq!(word(RuleTest::ToMe(RuleToMe::Only)), "Only to me");
        assert_eq!(word(RuleTest::OfKind(RuleMailKind::Signed)), "Signed mail");
        assert_eq!(
            word(RuleTest::OfKind(RuleMailKind::ReadReceipt)),
            "Read receipts"
        );
        assert_eq!(
            word(RuleTest::OfKind(RuleMailKind::AutomaticReply)),
            "Automatic replies"
        );
        assert_eq!(
            word(RuleTest::OfPrivacy(RulePrivacy::Confidential)),
            "Confidential"
        );
        // What this computer cannot tell is offered only where a server can.
        let kind = TestLine::new(What::Kind);
        assert_eq!(kind.choices(Some(RulesAt::Google)).len(), 2);
        assert_eq!(kind.choices(Some(RulesAt::Microsoft)).len(), 11);
    }

    #[test]
    fn a_half_written_line_says_nothing() {
        for what in [
            What::From,
            What::To,
            What::Subject,
            What::Text,
            What::SubjectOrText,
            What::Headers,
            What::Category,
            What::Size,
        ] {
            let mut line = TestLine::new(what);
            assert!(line.test().is_empty(), "{what:?}");
            line.text = " , ,".to_owned();
            assert!(line.test().is_empty(), "{what:?}");
        }
        let mut size = TestLine::new(What::Size);
        size.how = 2;
        size.write("100 and", ",");
        assert!(size.test().is_empty());
        assert_eq!(size.unclear(), Some(Unclear::Size));
    }

    fn sized(how: usize, text: &str, separator: &str) -> (RuleTest, Option<Unclear>) {
        let mut line = TestLine::new(What::Size);
        line.how = how;
        line.write(text, separator);
        (line.test(), line.unclear())
    }

    #[test]
    fn a_size_is_what_was_typed() {
        for (text, separator, size) in [
            ("5000", ",", 5000),
            (" 5,000 ", ",", 5000),
            ("5,000 KB", ",", 5000),
            ("5.000kb", ".", 5000),
            ("5 000", "\u{202f}", 5000),
            ("5'000", "’", 5000),
            ("1,234,567", ",", 1_234_567),
            ("12,34,567", ",", 1_234_567),
            ("5 MB", ",", 5120),
            ("5mb", "", 5120),
            ("1,000 MB", ",", 1_024_000),
        ] {
            let least = RuleTest::Size {
                least: Some(size),
                most: None,
            };
            assert_eq!(sized(0, text, separator), (least, None), "{text}");
            let most = RuleTest::Size {
                least: None,
                most: Some(size),
            };
            assert_eq!(sized(1, text, separator), (most, None), "{text}");
        }
        for text in [
            "100 and 5,000 KB",
            "5,000 and 100",
            "100-5000",
            "100 KB – 5000 KB",
        ] {
            let between = RuleTest::Size {
                least: Some(100),
                most: Some(5000),
            };
            assert_eq!(sized(2, text, ","), (between, None), "{text}");
        }
        let large = RuleTest::Size {
            least: Some(5120),
            most: Some(10240),
        };
        assert_eq!(sized(2, "5 MB and 10 MB", ","), (large, None));
    }

    #[test]
    fn a_size_that_is_not_certain_is_none() {
        let nothing = (
            RuleTest::Size {
                least: None,
                most: None,
            },
            Some(Unclear::Size),
        );
        for (how, text, separator) in [
            (0, "5,000", "."),
            (0, "5.000", ","),
            (0, "5,000", ""),
            (0, "5 000", ","),
            (0, "5,00", ","),
            (0, "5,0000", ","),
            (0, ",500", ","),
            (0, "1234,567", ","),
            (0, "1.5 MB", ","),
            (0, "5 GB", ","),
            (0, "5 M", ","),
            (0, "about 5", ","),
            (0, "-5", ","),
            (0, "٥٠٠", ","),
            (0, "99999999999", ","),
            (0, "9999999 MB", ","),
            (0, "100 and 500", ","),
            (1, "100, 500", ","),
            (2, "100", ","),
            (2, "100 and 200 and 300", ","),
            (2, "5 and 10 MB", ","),
            (2, "5 MB and 10", ","),
        ] {
            assert_eq!(sized(how, text, separator), nothing, "{text}");
        }
        assert_eq!(sized(0, " ", ",").1, None, "an empty field is only empty");
    }

    #[test]
    fn quotes_that_are_not_closed_are_not_guessed() {
        for text in [
            "\"booking, trip",
            "\"a\" b",
            "\"a\"b, c",
            "“booking, trip”",
            "a, „b",
        ] {
            let mut line = TestLine::new(What::Subject);
            line.write(text, ",");
            assert!(line.test().is_empty(), "{text}");
            assert_eq!(line.unclear(), Some(Unclear::Quotes), "{text}");
        }
        for text in ["5\" screen", "“booking”", "\"a, b\" , c", "„so“"] {
            let mut line = TestLine::new(What::Subject);
            line.write(text, ",");
            assert!(!line.test().is_empty(), "{text}");
            assert_eq!(line.unclear(), None, "{text}");
        }
    }

    const EXCHANGE: &str =
        "/O=EXAMPLE/OU=EXCHANGE ADMINISTRATIVE GROUP (FYDIBOHF23SPDLT)/CN=RECIPIENTS/CN=0A1B-BOSS";

    #[test]
    fn exchange_s_own_address_goes_back_as_it_came() {
        let person = |name: &str, address: &str| RulePerson {
            name: name.to_owned(),
            address: address.to_owned(),
        };
        let boss = person("Falk, Oskar", EXCHANGE);
        let green = person("Green Line", "green@example.com");
        for test in [
            RuleTest::From(vec![boss.clone(), green.clone()]),
            RuleTest::SentTo(vec![boss.clone()]),
            RuleTest::From(vec![person("", EXCHANGE)]),
        ] {
            let line = TestLine::of(&test);
            assert!(line.test() == test && line.unclear().is_none());
        }
        let mut line = TestLine::of(&RuleTest::From(vec![boss.clone(), green]));
        assert_eq!(line.text, "\"Falk, Oskar\", Green Line <green@example.com>");
        line.write("\"Falk, Oskar\", blue@example.com", ",");
        let people = vec![boss.clone(), person("", "blue@example.com")];
        assert!(line.test() == RuleTest::From(people) && line.unclear().is_none());
        // Somebody new has to have an address.
        line.write("Oskar", ",");
        assert_eq!(line.unclear(), Some(Unclear::NoAddress));
        // Two of one name, or a name that looks like somebody's address, are told apart.
        let other = person("Falk, Oskar", &format!("{EXCHANGE}2"));
        let line = TestLine::of(&RuleTest::From(vec![boss, other]));
        assert_eq!(line.text.matches("RECIPIENTS").count(), 2);
        let line = TestLine::of(&RuleTest::From(vec![person("boss@example.com", EXCHANGE)]));
        assert!(line.text.contains("RECIPIENTS"));
    }

    #[test]
    fn a_name_is_no_address() {
        let mut line = TestLine::new(What::From);
        for text in [
            "Green Line",
            "green@example.com, @example.com",
            "*@example.com",
            "green@example.com blue@example.com",
            "<green@example.com",
        ] {
            line.write(text, ",");
            assert_eq!(line.unclear(), Some(Unclear::NoAddress), "{text}");
        }
        line.write("Green Line <green@example.com>, blue@example.com", ",");
        assert_eq!(line.unclear(), None);
        line.write("Green Line", ",");
        line.set_how(1);
        assert_eq!(line.text, "Green Line");
        assert_eq!(line.unclear(), None, "“has” takes any words");
        // A name that is known stays with its address.
        let green = RulePerson {
            name: "Green Line".to_owned(),
            address: "green@example.com".to_owned(),
        };
        let mut line = TestLine::of(&RuleTest::From(vec![green.clone()]));
        line.text = "green@example.com".to_owned();
        assert_eq!(line.test(), RuleTest::From(vec![green]));
    }

    fn written(what: What, how: usize, text: &str) -> TestLine {
        let mut line = TestLine::new(what);
        line.how = how;
        line.write(text, ",");
        line
    }

    fn addresses(line: &TestLine) -> Vec<String> {
        let test = line.test();
        let people = test.people().iter().map(|one| one.address.clone());
        people.chain(test.words().iter().cloned()).collect()
    }

    #[test]
    fn several_people_are_several_values() {
        let both = ["green@example.com", "blue@example.com"];
        for text in [
            "green@example.com; blue@example.com",
            "green@example.com;blue@example.com;",
            "green@example.com, blue@example.com",
            "Green Line <green@example.com>; <blue@example.com>",
            "\"Line, Green\" <green@example.com>, blue@example.com",
        ] {
            for (what, how) in [
                (What::From, 0),
                (What::From, 1),
                (What::To, 0),
                (What::To, 1),
            ] {
                let line = written(what, how, text);
                assert_eq!(line.unclear(), None, "{text} {how}");
                assert_eq!(addresses(&line), both, "{text} {how}");
            }
        }
        // A subject may have a semicolon.
        let line = written(What::Subject, 0, "a; b");
        assert_eq!(line.test().words(), ["a; b"]);
    }

    #[test]
    fn what_nobody_is_called_is_not_looked_for() {
        for text in [
            "*@example.com",
            "Line, Green <green@example.com>",
            "Green Line <green@>",
            "green@example.com blue@example.com",
            "\"green@example.com; blue@example.com\"",
            "mailto:green@example.com",
        ] {
            let line = written(What::From, 1, text);
            assert_eq!(line.unclear(), Some(Unclear::Nobody), "{text}");
        }
        for (what, how, text) in [
            (What::From, 1, "\" line\""),
            (What::From, 1, "\"Green\" Line"),
            (What::To, 0, "\"a@example.com"),
            (What::Subject, 0, "\" sale \""),
        ] {
            assert_eq!(
                written(what, how, text).unclear(),
                Some(Unclear::Quotes),
                "{text}"
            );
        }
        for text in [
            "Green Line",
            "@example.com",
            "green@",
            "Sam @ Work",
            "\"Line; Green\"",
        ] {
            assert_eq!(written(What::To, 1, text).unclear(), None, "{text}");
        }
        for (how, text) in [(1, "0"), (0, "5000 MB")] {
            assert_eq!(
                written(What::Size, how, text).unclear(),
                Some(Unclear::Size)
            );
        }
    }

    #[test]
    fn another_way_never_keeps_what_belongs_to_the_first() {
        let switched = |text: &str, from: usize| {
            let mut line = written(What::From, from, text);
            line.set_how(1 - from);
            line.text
        };
        assert_eq!(
            switched("Green Line <green@example.com>; b@example.com", 0),
            "green@example.com, b@example.com"
        );
        assert_eq!(switched("*@example.com", 0), "", "asked for again");
        assert_eq!(switched("Green Line", 0), "Green Line");
        assert_eq!(switched("green@example.com", 1), "green@example.com");
        assert_eq!(switched("Green Line", 1), "");
        assert_eq!(switched("@example.com, a@example.com", 1), "");
        // Exchange's own address is in no mail.
        let boss = RulePerson {
            name: String::new(),
            address: EXCHANGE.to_owned(),
        };
        let mut line = TestLine::of(&RuleTest::From(vec![boss]));
        line.set_how(1);
        assert_eq!(line.text, "");
        let mut size = written(What::Size, 0, "100");
        size.set_how(2);
        assert_eq!(
            (size.text.as_str(), size.unclear()),
            ("100", Some(Unclear::Size))
        );
    }

    #[test]
    fn words_stay_when_something_else_is_looked_at() {
        let mut line = TestLine::new(What::Subject);
        line.text = "booking".to_owned();
        line.set_what(What::Text);
        assert_eq!(line.test(), RuleTest::TextHas(vec!["booking".to_owned()]));
        line.set_what(What::From);
        assert_eq!(line.text, "");
    }

    #[test]
    fn every_action_comes_back_as_it_was() {
        let all = [
            RuleAction::MoveTo(folder(3, "Travel")),
            RuleAction::CopyTo(folder(3, "Travel")),
            RuleAction::Delete,
            RuleAction::MarkRead,
            RuleAction::Flag,
            RuleAction::SetImportance(Importance::High),
            RuleAction::SetImportance(Importance::Normal),
            RuleAction::SetImportance(Importance::Low),
            RuleAction::Categorise(vec!["Trips".to_owned()]),
        ];
        for action in all {
            let lines = ActionLine::of(&action);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].action() == action, "{action:?}");
            assert!(deeds(None, lines[0].deed).contains(&lines[0].deed));
            assert_ne!(deed_word(lines[0].deed, false), "");
        }
        let two = RuleAction::Categorise(vec!["A".to_owned(), "B".to_owned()]);
        assert_eq!(ActionLine::of(&two).len(), 2);
        let mut line = ActionLine::of(&RuleAction::MoveTo(folder(3, "Travel"))).remove(0);
        line.set_deed(Deed::Copy);
        assert!(line.folder.is_some());
        line.set_deed(Deed::Flag);
        assert!(line.folder.is_none());
    }

    #[test]
    fn nothing_is_offered_that_nobody_can_do() {
        assert!(!deeds(None, Deed::Move).contains(&Deed::Copy));
        assert!(!deeds(None, Deed::Move).contains(&Deed::Importance(Importance::High)));
        assert!(!deeds(Some(RulesAt::Google), Deed::Move).contains(&Deed::Copy));
        assert!(deeds(Some(RulesAt::Microsoft), Deed::Move).contains(&Deed::Copy));
        assert!(!whats(None, What::From).contains(&What::Headers));
        assert!(whats(Some(RulesAt::Microsoft), What::From).contains(&What::Headers));
    }

    proptest! {
        #[test]
        fn what_is_in_a_field_comes_back(words in proptest::collection::vec("[a-z ,;\"<>@]{1,8}", 0..4)) {
            let words: Vec<String> = words.into_iter().filter(|word| !word.is_empty()).collect();
            for of in [Listed::Words, Listed::People] {
                prop_assert_eq!(entries(&joined(words.iter().cloned(), of), of), Some(words.clone()));
            }
        }

        /// What the fields accept can be found (`every_value_that_is_saved_finds_a_message` of the core has the message for it), and
        /// after a switch it still can, or the field is empty.
        #[test]
        fn what_is_accepted_can_be_found(
            text in prop_oneof![
                "[a-z<>*?;:@,. \"]{0,16}",
                "([A-Z][a-z]{1,4} )?<?[a-z*]{1,4}@[a-z]{1,4}[.]com>?([;,] ?<?[a-z]{1,4}@[a-z]{1,4}[.]com>?){0,2}",
                "[0-9]{1,7}( (kb|mb))?( and [0-9]{1,7}( (kb|mb))?)?",
                ".{0,20}",
            ],
            what in prop::sample::select(vec![
                What::From, What::To, What::Subject, What::Text, What::SubjectOrText, What::Headers, What::Size,
            ]),
            how in 0..3_usize,
            other in 0..3_usize,
        ) {
            let mut line = written(what, how.min(TestLine::new(what).hows().len() - 1), &text);
            let is_found = |line: &TestLine| {
                let test = line.test();
                line.unclear().is_some() || test.is_empty() || test.can_match()
            };
            prop_assert!(is_found(&line), "{line:?}");
            let was_clear = line.unclear().is_none();
            line.set_how(other);
            prop_assert!(is_found(&line), "{line:?}");
            if what != What::Size && was_clear {
                prop_assert!(line.unclear().is_none(), "{line:?}");
            }
        }

        #[test]
        fn whatever_is_typed_is_read(text in ".{0,40}") {
            for word in entries(&text, Listed::Words).unwrap_or_default() {
                prop_assert!(!word.is_empty());
            }
        }
    }
}
