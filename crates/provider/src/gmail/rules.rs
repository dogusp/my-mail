//! Rules at Gmail: its filters, read and written as the rules of the editor (DESIGN §3.42).
//!
//! - **Whether a rule can run at Google** is [`criteria_of`] and [`action_of`]: the filter, or every obstacle with its line. Gmail
//!   has no order and no "then no other rule", one label of the user's for each filter, and no word for "only in the text", for a
//!   header or for a kind of mail. What it has no word for is never written as something wider: a rule that catches more than it
//!   says would move mail nobody asked it to.
//! - **"To" means To and Cc**, and in Gmail's own field for one recipient Bcc too.
//! - **What a filter says** is read from the few forms that are written here. Then it is written again, and only one that comes
//!   out the same is shown as a rule. Every other one is locked, as is one that sends mail on.
//! - **Gmail looks for whole words**, where Microsoft finds parts of them.
//! - **A filter cannot be changed**: the new one is made, then the old one is deleted. In between both are there, which does
//!   nothing twice that counts. Each step looks first, so asking again after any error goes on where it ended.
//! - **A filter has no name and cannot be switched off.** Both are for whoever keeps rules on this computer.

use std::hash::{DefaultHasher, Hash, Hasher};

use my_mail_gmail::{
    Filter, FilterAction, FilterCriteria, FilterId, FilterSize, GmailError, LabelId, SystemLabel,
};
use my_mail_graph::{
    FolderId, Importance, Mailbox, RuleAction, RuleLine, RuleTest, RuleWish, ToMe, WishedAction,
};
use my_mail_model::{CategoryName, EmailAddress};
use my_mail_search::fold;

use super::GmailMailbox;
use super::labels::{ALL_MAIL, Labels};
use crate::error::ProviderError;

/// The longest search a filter may have here, in characters. Nobody says how long one may be.
const MAX_QUERY_CHARS: usize = 1_500;
/// The bytes of a kilobyte, in which rules say sizes.
const KILOBYTE: u32 = 1_024;

/// The largest size a filter can name, in bytes (`int32`), with room for the one that is added.
const MAX_SIZE: u32 = i32::MAX.unsigned_abs() - 1;

/// What keeps a rule from running at Google. Each names its lines, so that the editor can say how to get it there: take
/// that line away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterObstacle {
    /// Google cannot look for this.
    NoSuchTest(RuleLine),
    /// Google cannot do this.
    NoSuchAction(RuleLine),
    /// A filter gives one label, and these are more.
    OneLabel(Vec<RuleLine>),
    /// It moves the mail to a second place, or moves what it deletes.
    SecondPlace(RuleLine),
    /// The label is not there (any more).
    LabelIsGone(RuleLine),
    /// Filters have no order, so none can end the others.
    NoOrder,
    /// Google makes no filter for every message.
    EveryMessage,
    /// It does nothing.
    NothingToDo,
    /// All conditions together are too long.
    TooLong,
}

/// Why a filter cannot be edited here. It can be deleted all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterLock {
    /// It sends mail on.
    Forwards,
    /// It says something my-mail has no words for.
    Unknown,
}

/// A filter as a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterRule {
    filter: Filter,
    /// What it says, without a name; `None` when it is locked.
    pub wish: Option<RuleWish>,
    /// Why it is locked.
    pub lock: Option<FilterLock>,
    /// The label it puts on is gone: mail stays where it is.
    pub label_is_gone: bool,
}

impl FilterRule {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> &FilterId {
        &self.filter.id
    }

    /// Everything the filter says, as a text to compare it with later. Nothing in it is for anybody to read.
    #[must_use]
    pub fn said(&self) -> String {
        let (criteria, action) = (&self.filter.criteria, &self.filter.action);
        let labels = |labels: &[LabelId]| {
            let mut labels: Vec<&str> = labels.iter().map(LabelId::as_str).collect();
            labels.sort_unstable();
            labels.join(" ")
        };
        let size = match criteria.size {
            None => String::new(),
            Some(FilterSize::Larger(bytes)) => format!(">{bytes}"),
            Some(FilterSize::Smaller(bytes)) => format!("<{bytes}"),
        };
        let parts = [
            criteria.from.as_str(),
            &criteria.to,
            &criteria.subject,
            &criteria.query,
            &criteria.negated_query,
            if criteria.has_attachment { "files" } else { "" },
            &size,
            &labels(&action.add),
            &labels(&action.remove),
            action.forward.as_deref().unwrap_or_default(),
        ];
        // No part can have a line's end in it that makes two filters look the same: it is written as one of JSON's.
        serde_json::Value::from(parts.to_vec()).to_string()
    }
}

/// What became of a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterOutcome {
    /// Done; the rule as it is now. After a change it has another id.
    Done(Box<FilterRule>),
    /// Not done: the filter is not there any more.
    Gone,
}

/// A word or phrase as Gmail takes it, in quotation marks unless nothing in it can be more than text; `None` when nothing in it can
/// be found.
fn said(word: &str) -> Option<String> {
    let is_bare = |word: &str| word.chars().all(char::is_alphanumeric);
    let word = word.split_whitespace().collect::<Vec<_>>().join(" ");
    // There is no way to write a quotation mark in a phrase, and nobody says which others count as one.
    if word.contains([
        '"', '\u{201c}', '\u{201d}', '\u{201e}', '\u{201f}', '\u{ff02}',
    ]) || word.chars().any(char::is_control)
        || !word.chars().any(char::is_alphanumeric)
    {
        return None;
    }
    // "me" is the user to Gmail. Wide letters may mean the same as the narrow ones.
    let means_more = ["and", "or", "around", "me"].contains(&fold(&word).trim());
    // "-ada@example.com" would be everybody but her, and "+" asks for a word as it is.
    let is_plain_address = is_address(&word) && word.starts_with(char::is_alphanumeric);
    Some(if is_bare(&word) && !means_more || is_plain_address {
        word
    } else {
        format!("\"{word}\"")
    })
}

/// Whether Gmail finds all of `word`, and not something shorter. Its search passes over brackets, signs of money, stars and their like, as its
/// help says: "[urgent]" finds every "urgent", and "$100" every "100". Marks inside a word only part it in two that stand side by side.
fn is_found_whole(word: &str) -> bool {
    let letters: Vec<char> = word.trim().chars().collect();
    let is_text = |at: Option<usize>| {
        at.and_then(|at| letters.get(at))
            .is_some_and(|letter| letter.is_alphanumeric())
    };
    letters.iter().enumerate().all(|(at, letter)| {
        letter.is_alphanumeric()
            || letter.is_whitespace()
            || *letter == '@'
            || (is_text(at.checked_sub(1)) && is_text(Some(at + 1)))
    })
}

/// The conditions Gmail would take for wider ones.
fn too_wide(wish: &RuleWish) -> Vec<FilterObstacle> {
    let is_wide = |test: &RuleTest| match test {
        RuleTest::FromHas(words) | RuleTest::SentToHas(words) | RuleTest::SubjectHas(words) => {
            !words.iter().all(|word| is_found_whole(word))
        }
        _ => false,
    };
    let lines = |tests: &[RuleTest], line: fn(usize) -> RuleLine| -> Vec<FilterObstacle> {
        // One that Gmail has no words for is named already.
        let wide = tests
            .iter()
            .enumerate()
            .filter(|(_, test)| is_wide(test) && ways(test).is_some());
        wide.map(|(at, _)| FilterObstacle::NoSuchTest(line(at)))
            .collect()
    };
    let mut wide = lines(&wish.tests, RuleLine::Test);
    wide.extend(lines(&wish.exceptions, RuleLine::Exception));
    wide
}

/// Whether it is an address of plain letters and marks, as it can be written with or without quotation marks.
fn is_address(word: &str) -> bool {
    word.parse::<EmailAddress>().is_ok()
        && word
            .chars()
            .all(|letter| letter.is_alphanumeric() || "@.-_+".contains(letter))
}

/// Each way a condition can be met, in Gmail's words; `None` when it has none for it.
fn ways(test: &RuleTest) -> Option<Vec<String>> {
    let list = |fields: &[&str], words: &[String]| {
        let mut ways = Vec::new();
        for word in words {
            let word = said(word)?;
            ways.extend(fields.iter().map(|field| format!("{field}:{word}")));
        }
        (!ways.is_empty()).then_some(ways)
    };
    let addresses = |people: &[Mailbox]| -> Option<Vec<String>> {
        let good = people.iter().all(|person| is_address(&person.address));
        good.then(|| people.iter().map(|person| person.address.clone()).collect())
    };
    let one = |text: &str| Some(vec![text.to_owned()]);
    match test {
        RuleTest::From(people) => list(&["from"], &addresses(people)?),
        RuleTest::FromHas(has) => list(&["from"], has),
        RuleTest::SentTo(people) => list(&["to", "cc"], &addresses(people)?),
        RuleTest::SentToHas(has) => list(&["to", "cc"], has),
        RuleTest::SubjectHas(has) => list(&["subject"], has),
        RuleTest::WithFiles => one("has:attachment"),
        RuleTest::ToMe(ToMe::To) => one("to:me"),
        RuleTest::ToMe(ToMe::Cc) => one("cc:me"),
        RuleTest::ToMe(ToMe::ToOrCc) => Some(vec!["to:me".to_owned(), "cc:me".to_owned()]),
        RuleTest::ToMe(ToMe::Not) => one("(-to:me -cc:me)"),
        RuleTest::Size(least, most) => {
            // "At least" and "at most" with words for "more" and "less".
            let bytes = |size: u32| size.checked_mul(KILOBYTE).filter(|bytes| *bytes <= MAX_SIZE);
            let larger = least.map(|size| Some(format!("larger:{}", bytes(size)?.checked_sub(1)?)));
            let smaller = most.map(|size| Some(format!("smaller:{}", bytes(size)? + 1)));
            match (larger, smaller) {
                (Some(larger), None) => Some(vec![larger?]),
                (None, Some(smaller)) => Some(vec![smaller?]),
                (Some(larger), Some(smaller)) => Some(vec![format!("({} {})", larger?, smaller?)]),
                (None, None) => None,
            }
        }
        // A word without a field is looked for everywhere, the sender's name and the files' names included.
        RuleTest::BodyHas(_)
        | RuleTest::SubjectOrBodyHas(_)
        | RuleTest::HeadersHave(_)
        // Another filter may give it at the same time.
        | RuleTest::InCategory(_)
        | RuleTest::OfImportance(_)
        | RuleTest::OfSensitivity(_)
        | RuleTest::ToMe(ToMe::Only)
        | RuleTest::OfKind(_)
        | RuleTest::FlaggedFor(_) => None,
    }
}

/// The ways of several conditions of which one is enough, each once.
fn joined(tests: Vec<Vec<String>>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for way in tests.into_iter().flatten() {
        if !all.contains(&way) {
            all.push(way);
        }
    }
    all
}

/// Any of these.
fn any_of(ways: &[String]) -> String {
    match ways {
        [one] => one.clone(),
        ways => format!("{{{}}}", ways.join(" ")),
    }
}

/// Puts a condition into the field a filter has for it, so that Gmail's own page shows it there; `false` when there is none, or
/// it is taken.
fn in_a_field(criteria: &mut FilterCriteria, ways: &[String]) -> bool {
    let is_free = |field: &str| field.is_empty();
    match ways {
        [one] => match one.split_once(':') {
            Some(("from", word)) if is_free(&criteria.from) => word.clone_into(&mut criteria.from),
            Some(("subject", word)) if is_free(&criteria.subject) => {
                word.clone_into(&mut criteria.subject);
            }
            Some(("has", _)) => criteria.has_attachment = true,
            Some(("larger", bytes)) if criteria.size.is_none() => {
                criteria.size = bytes.parse().ok().map(FilterSize::Larger);
            }
            Some(("smaller", bytes)) if criteria.size.is_none() => {
                criteria.size = bytes.parse().ok().map(FilterSize::Smaller);
            }
            _ => return false,
        },
        [to, cc] if is_free(&criteria.to) => {
            let (Some(to), Some(cc)) = (to.strip_prefix("to:"), cc.strip_prefix("cc:")) else {
                return false;
            };
            if to != cc || to == "me" {
                return false;
            }
            // Gmail's field for recipients means both.
            to.clone_into(&mut criteria.to);
        }
        _ => return false,
    }
    true
}

/// What a filter has to look for to be `wish`, or what prevents it.
fn criteria_of(wish: &RuleWish) -> Result<FilterCriteria, Vec<FilterObstacle>> {
    let mut obstacles = Vec::new();
    let mut all = |tests: &[RuleTest], line: fn(usize) -> RuleLine| {
        let mut found = Vec::new();
        for (at, test) in tests.iter().enumerate() {
            match ways(test) {
                Some(ways) => found.push(ways),
                None => obstacles.push(FilterObstacle::NoSuchTest(line(at))),
            }
        }
        found
    };
    let tests = all(&wish.tests, RuleLine::Test);
    let exceptions = all(&wish.exceptions, RuleLine::Exception);
    if wish.tests.is_empty() {
        obstacles.push(FilterObstacle::EveryMessage);
    }
    let tests = if wish.one_is_enough && !tests.is_empty() {
        vec![joined(tests)]
    } else {
        tests
    };
    let mut criteria = FilterCriteria::default();
    let mut rest = Vec::new();
    for ways in tests {
        if !in_a_field(&mut criteria, &ways) {
            rest.push(any_of(&ways));
        }
    }
    criteria.query = rest.join(" ");
    let exceptions = joined(exceptions);
    if !exceptions.is_empty() {
        criteria.negated_query = any_of(&exceptions);
    }
    let length = [
        &criteria.from,
        &criteria.to,
        &criteria.subject,
        &criteria.query,
        &criteria.negated_query,
    ];
    let length = length.into_iter().map(|line| line.chars().count()).max();
    if length.is_some_and(|length| length > MAX_QUERY_CHARS) {
        obstacles.push(FilterObstacle::TooLong);
    }
    if obstacles.is_empty() {
        Ok(criteria)
    } else {
        Err(obstacles)
    }
}

/// What a filter has to do to be `wish`, or what prevents it.
fn action_of(
    wish: &RuleWish,
    named: impl Fn(&CategoryName) -> Option<LabelId>,
    is_there: impl Fn(&LabelId) -> bool,
) -> Result<FilterAction, Vec<FilterObstacle>> {
    let mut obstacles = Vec::new();
    let mut action = FilterAction::default();
    let mut own: Vec<(LabelId, Vec<RuleLine>)> = Vec::new();
    let mut place: Option<&RuleAction> = None;
    let mut give =
        |label: LabelId, line: RuleLine| match own.iter_mut().find(|(id, _)| *id == label) {
            Some((_, lines)) => lines.push(line),
            None => own.push((label, vec![line])),
        };
    for (at, wished) in wish.actions.iter().enumerate() {
        let line = RuleLine::Action(at);
        let wished = match wished {
            WishedAction::Flag => {
                add(&mut action.add, SystemLabel::Starred.id());
                continue;
            }
            WishedAction::Do(wished) => wished,
        };
        if matches!(wished, RuleAction::MoveTo(_) | RuleAction::Delete) {
            if place.is_some_and(|before| before != wished) {
                obstacles.push(FilterObstacle::SecondPlace(line));
                continue;
            }
            place = Some(wished);
        }
        match wished {
            RuleAction::Delete => add(&mut action.add, SystemLabel::Trash.id()),
            RuleAction::MarkRead => add(&mut action.remove, SystemLabel::Unread.id()),
            RuleAction::SetImportance(Importance::High) => {
                add(&mut action.add, SystemLabel::Important.id());
            }
            RuleAction::MoveTo(folder) if folder.as_str() == ALL_MAIL => {
                add(&mut action.remove, SystemLabel::Inbox.id());
            }
            RuleAction::MoveTo(folder) | RuleAction::CopyTo(folder) => {
                match LabelId::new(folder.as_str()) {
                    Some(label) if label.system().is_none() && is_there(&label) => {
                        if matches!(wished, RuleAction::MoveTo(_)) {
                            add(&mut action.remove, SystemLabel::Inbox.id());
                        }
                        give(label, line);
                    }
                    Some(label) if label.system().is_none() && folder.as_str() != ALL_MAIL => {
                        obstacles.push(FilterObstacle::LabelIsGone(line));
                    }
                    _ => obstacles.push(FilterObstacle::NoSuchAction(line)),
                }
            }
            RuleAction::Categorise(categories) => {
                for name in categories {
                    let label = CategoryName::new(name).and_then(|name| named(&name));
                    match label {
                        Some(label) => give(label, line),
                        None => obstacles.push(FilterObstacle::LabelIsGone(line)),
                    }
                }
            }
            RuleAction::SetImportance(_) => obstacles.push(FilterObstacle::NoSuchAction(line)),
        }
    }
    if own.len() > 1 {
        let mut lines: Vec<RuleLine> = Vec::new();
        for line in own.iter().flat_map(|(_, lines)| lines) {
            if !lines.contains(line) {
                lines.push(*line);
            }
        }
        obstacles.push(FilterObstacle::OneLabel(lines));
    }
    action.add.extend(own.into_iter().map(|(label, _)| label));
    if wish.stops {
        obstacles.push(FilterObstacle::NoOrder);
    }
    if obstacles.is_empty() && action.add.is_empty() && action.remove.is_empty() {
        obstacles.push(FilterObstacle::NothingToDo);
    }
    if obstacles.is_empty() {
        Ok(action)
    } else {
        Err(obstacles)
    }
}

fn add(labels: &mut Vec<LabelId>, label: LabelId) {
    if !labels.contains(&label) {
        labels.push(label);
    }
}

/// The pieces of a search as it is written here: what stands in braces, in parentheses, or alone. `None` for anything else.
fn pieces(query: &str) -> Option<Vec<&str>> {
    let mut pieces = Vec::new();
    let (mut start, mut depth, mut is_quoted) = (None, 0_u32, false);
    for (at, letter) in query.char_indices() {
        if letter == ' ' && depth == 0 && !is_quoted {
            pieces.extend(start.take().map(|start| &query[start..at]));
            continue;
        }
        start.get_or_insert(at);
        match letter {
            '"' => is_quoted = !is_quoted,
            '{' | '(' if !is_quoted => depth += 1,
            '}' | ')' if !is_quoted => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    if is_quoted || depth > 0 {
        return None;
    }
    pieces.extend(start.map(|start| &query[start..]));
    Some(pieces)
}

/// The conditions these ways stand for, where any is enough; those next to each other with the same field are one.
fn tests_of(ways: &[&str]) -> Option<Vec<RuleTest>> {
    let mut tests: Vec<RuleTest> = Vec::new();
    let mut ways = ways.iter().copied().peekable();
    while let Some(way) = ways.next() {
        let test = match way {
            "has:attachment" => RuleTest::WithFiles,
            "(-to:me -cc:me)" => RuleTest::ToMe(ToMe::Not),
            "to:me" if ways.next_if_eq(&"cc:me").is_some() => RuleTest::ToMe(ToMe::ToOrCc),
            "to:me" => RuleTest::ToMe(ToMe::To),
            "cc:me" => RuleTest::ToMe(ToMe::Cc),
            _ => {
                if let Some(size) = size_of(way) {
                    size
                } else {
                    let (field, word) = way.split_once(':')?;
                    let word = word
                        .strip_prefix('"')
                        .map_or(Some(word), |word| word.strip_suffix('"'))?;
                    let person = || {
                        vec![Mailbox {
                            name: String::new(),
                            address: word.to_owned(),
                        }]
                    };
                    match field {
                        "from" if is_address(word) => RuleTest::From(person()),
                        "from" => RuleTest::FromHas(vec![word.to_owned()]),
                        "subject" => RuleTest::SubjectHas(vec![word.to_owned()]),
                        "to" => {
                            let copy = ways.next()?.strip_prefix("cc:")?;
                            if way.strip_prefix("to:") != Some(copy) {
                                return None;
                            }
                            if is_address(word) {
                                RuleTest::SentTo(person())
                            } else {
                                RuleTest::SentToHas(vec![word.to_owned()])
                            }
                        }
                        _ => return None,
                    }
                }
            }
        };
        match (tests.last_mut(), test) {
            (Some(RuleTest::From(list)), RuleTest::From(more))
            | (Some(RuleTest::SentTo(list)), RuleTest::SentTo(more)) => list.extend(more),
            (Some(RuleTest::FromHas(list)), RuleTest::FromHas(more))
            | (Some(RuleTest::SentToHas(list)), RuleTest::SentToHas(more))
            | (Some(RuleTest::SubjectHas(list)), RuleTest::SubjectHas(more)) => list.extend(more),
            (_, test) => tests.push(test),
        }
    }
    Some(tests)
}

fn size_of(way: &str) -> Option<RuleTest> {
    let inside = way
        .strip_prefix('(')
        .and_then(|way| way.strip_suffix(')'))
        .unwrap_or(way);
    let (mut least, mut most) = (None, None);
    for part in inside.split(' ') {
        let kilobytes = |bytes: u32| bytes.is_multiple_of(KILOBYTE).then_some(bytes / KILOBYTE);
        if let Some(bytes) = part.strip_prefix("larger:") {
            least = Some(kilobytes(bytes.parse::<u32>().ok()?.checked_add(1)?)?);
        } else {
            let bytes = part.strip_prefix("smaller:")?;
            most = Some(kilobytes(bytes.parse::<u32>().ok()?.checked_sub(1)?)?);
        }
    }
    Some(RuleTest::Size(least, most))
}

/// What stands in the braces, or the piece itself.
fn inside(piece: &str) -> Option<Vec<&str>> {
    match piece.strip_prefix('{') {
        Some(piece) => pieces(piece.strip_suffix('}')?),
        None => Some(vec![piece]),
    }
}

/// The conditions, whether one is enough, and the exceptions.
fn read_criteria(criteria: &FilterCriteria) -> Option<(Vec<RuleTest>, bool, Vec<RuleTest>)> {
    let mut tests = Vec::new();
    for (field, word) in [("from", &criteria.from), ("subject", &criteria.subject)] {
        if !word.is_empty() {
            tests.extend(tests_of(&[&format!("{field}:{word}")])?);
        }
    }
    if !criteria.to.is_empty() {
        let word = &criteria.to;
        tests.extend(tests_of(&[&format!("to:{word}"), &format!("cc:{word}")])?);
    }
    if criteria.has_attachment {
        tests.push(RuleTest::WithFiles);
    }
    match criteria.size {
        None => {}
        // In whole kilobytes, as they are written here.
        Some(FilterSize::Larger(bytes)) => tests.push(size_of(&format!("larger:{bytes}"))?),
        Some(FilterSize::Smaller(bytes)) => tests.push(size_of(&format!("smaller:{bytes}"))?),
    }
    let mut one_is_enough = false;
    let parts = pieces(&criteria.query)?;
    for part in &parts {
        let any = tests_of(&inside(part)?)?;
        if any.len() > 1 {
            // Only when nothing else has to be met.
            if parts.len() > 1 || !tests.is_empty() {
                return None;
            }
            one_is_enough = true;
        }
        tests.extend(any);
    }
    let exceptions = match pieces(&criteria.negated_query)?.as_slice() {
        [] => Vec::new(),
        [piece] => tests_of(&inside(piece)?)?,
        _ => return None,
    };
    Some((tests, one_is_enough, exceptions))
}

/// The actions, and whether the label is gone. A label is a category here, also where the mail leaves the Inbox with it: that is the label
/// and a move to All Mail, as such a rule is made. Only one that is gone, or that has no name to show, is still a place by its id.
fn read_action(action: &FilterAction, labels: &Labels) -> Option<(Vec<WishedAction>, bool)> {
    let mut actions = Vec::new();
    let mut label_is_gone = false;
    let leaves = action.remove.contains(&SystemLabel::Inbox.id());
    let own = action.add.iter().find(|label| label.system().is_none());
    if let Some(label) = own {
        label_is_gone = !labels.has(label);
        if let Some(name) = labels.category(label) {
            let names = vec![name.as_str().to_owned()];
            actions.push(WishedAction::Do(RuleAction::Categorise(names)));
        } else {
            let place = FolderId::from_stored(label.as_str())?;
            actions.push(WishedAction::Do(if leaves {
                RuleAction::MoveTo(place)
            } else {
                RuleAction::CopyTo(place)
            }));
        }
    }
    let is_placed = own.is_some_and(|label| labels.category(label).is_none());
    if leaves && !is_placed {
        let place = FolderId::from_stored(ALL_MAIL)?;
        actions.push(WishedAction::Do(RuleAction::MoveTo(place)));
    }
    for label in action.add.iter().filter_map(LabelId::system) {
        actions.push(match label {
            SystemLabel::Trash => WishedAction::Do(RuleAction::Delete),
            SystemLabel::Starred => WishedAction::Flag,
            SystemLabel::Important => WishedAction::Do(RuleAction::SetImportance(Importance::High)),
            _ => return None,
        });
    }
    if action.remove.contains(&SystemLabel::Unread.id()) {
        actions.push(WishedAction::Do(RuleAction::MarkRead));
    }
    Some((actions, label_is_gone))
}

fn is_same_action(one: &FilterAction, other: &FilterAction) -> bool {
    let is_same = |one: &[LabelId], other: &[LabelId]| {
        one.len() == other.len() && one.iter().all(|label| other.contains(label))
    };
    one.forward == other.forward
        && is_same(&one.add, &other.add)
        && is_same(&one.remove, &other.remove)
}

/// Chats are no mail, so whether a filter leaves them out makes no difference here.
fn is_same_criteria(one: &FilterCriteria, other: &FilterCriteria) -> bool {
    let mut one = one.clone();
    one.exclude_chats = other.exclude_chats;
    one == *other
}

fn read_filter(filter: Filter, labels: &Labels) -> FilterRule {
    let locked = |filter, lock| FilterRule {
        filter,
        wish: None,
        lock: Some(lock),
        label_is_gone: false,
    };
    if filter.action.forward.is_some() {
        return locked(filter, FilterLock::Forwards);
    }
    let read = read_criteria(&filter.criteria).zip(read_action(&filter.action, labels));
    let Some(((tests, one_is_enough, exceptions), (actions, label_is_gone))) = read else {
        return locked(filter, FilterLock::Unknown);
    };
    let wish = RuleWish {
        name: String::new(),
        tests,
        one_is_enough,
        exceptions,
        actions,
        stops: false,
    };
    // Nothing is shown as less, or as something else, than it is.
    let is_whole = criteria_of(&wish)
        .is_ok_and(|criteria| is_same_criteria(&criteria, &filter.criteria))
        // A label that is gone is told by itself.
        && action_of(&wish, |name| labels.named(name).pop(), |_| true)
            .is_ok_and(|action| is_same_action(&action, &filter.action));
    if is_whole {
        FilterRule {
            filter,
            wish: Some(wish),
            lock: None,
            label_is_gone,
        }
    } else {
        locked(filter, FilterLock::Unknown)
    }
}

/// What prevents the rule from running at Google, as far as it can be said without asking: every label is taken to be there, and one that a
/// folder and a category both name counts as two.
pub(crate) fn obstacles(wish: &RuleWish) -> Vec<FilterObstacle> {
    let named = |name: &CategoryName| {
        let mut hasher = DefaultHasher::new();
        name.key().hash(&mut hasher);
        LabelId::new(&format!("category-{:x}", hasher.finish()))
    };
    let mut obstacles = criteria_of(wish).err().unwrap_or_default();
    obstacles.extend(too_wide(wish));
    obstacles.extend(action_of(wish, named, |_| true).err().unwrap_or_default());
    obstacles
}

/// A rule Google can run, made with [`GmailMailbox::rule_for_google`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterDraft {
    criteria: FilterCriteria,
    action: FilterAction,
}

impl FilterDraft {
    /// Whether `rule` says all of this and nothing else.
    pub(crate) fn is_kept_in(&self, rule: &FilterRule) -> bool {
        self.is_in(&rule.filter)
    }

    fn is_in(&self, filter: &Filter) -> bool {
        is_same_criteria(&self.criteria, &filter.criteria)
            && is_same_action(&self.action, &filter.action)
    }
}

impl GmailMailbox {
    /// The rules, in no order that means anything.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn rules(&self) -> Result<Vec<FilterRule>, ProviderError> {
        let filters = self.client.filters().await?;
        let mut labels = self.labels().await?;
        let mut own = filters.iter().flat_map(|filter| &filter.action.add);
        if !own.all(|label| labels.knows(label)) {
            labels = self.labels_now().await?;
        }
        Ok(filters
            .into_iter()
            .map(|filter| read_filter(filter, &labels))
            .collect())
    }

    /// Whether Google can run this rule: the filter as it would be made, or everything that prevents it. The name is not part of
    /// it. A label it names has to be made before.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] when the labels cannot be read.
    pub async fn rule_for_google(
        &self,
        wish: &RuleWish,
    ) -> Result<Result<FilterDraft, Vec<FilterObstacle>>, ProviderError> {
        let labels = self.labels().await?;
        let made = |labels: &Labels| {
            action_of(
                wish,
                |name| labels.named(name).pop(),
                |label| labels.has(label),
            )
        };
        let mut action = made(&labels);
        let is_gone =
            |obstacle: &FilterObstacle| matches!(obstacle, FilterObstacle::LabelIsGone(_));
        if action
            .as_ref()
            .is_err_and(|obstacles| obstacles.iter().any(is_gone))
        {
            let labels = self.labels_now().await?;
            action = made(&labels);
        }
        let wide = too_wide(wish);
        Ok(match (criteria_of(wish), action) {
            (Ok(criteria), Ok(action)) if wide.is_empty() => Ok(FilterDraft { criteria, action }),
            (criteria, action) => {
                let mut obstacles = criteria.err().unwrap_or_default();
                obstacles.extend(wide);
                obstacles.extend(action.err().unwrap_or_default());
                Err(obstacles)
            }
        })
    }

    /// Makes the rule. One that says the same and is there already is it: Google has no two of the same.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]. Asking again does no harm, also after
    /// [`ErrorKind::OutcomeUnknown`](crate::ErrorKind::OutcomeUnknown).
    pub async fn create_rule(&self, draft: &FilterDraft) -> Result<FilterRule, ProviderError> {
        let there = self.client.filters().await?;
        self.ensure(draft, there).await
    }

    async fn ensure(
        &self,
        draft: &FilterDraft,
        there: Vec<Filter>,
    ) -> Result<FilterRule, ProviderError> {
        let labels = self.labels().await?;
        let found = |filters: Vec<Filter>| filters.into_iter().find(|filter| draft.is_in(filter));
        if let Some(filter) = found(there) {
            return Ok(read_filter(filter, &labels));
        }
        let made = self
            .client
            .create_filter(&draft.criteria, &draft.action)
            .await;
        let filter = match made {
            Ok(filter) => filter,
            // No answer, or it was made by another device since the look.
            Err(
                error @ (GmailError::OutcomeUnknown(_)
                | GmailError::Rejected(_)
                | GmailError::AlreadyExists(_)),
            ) => match self.client.filters().await.map(found) {
                Ok(Some(filter)) => filter,
                Ok(None) | Err(_) => return Err(error.into()),
            },
            Err(error) => return Err(error.into()),
        };
        Ok(read_filter(filter, &labels))
    }

    /// Makes `known` say what `draft` says: another filter takes its place.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]: [`GmailError::InvalidInput`] for a rule that is locked. After any error, asking again goes on where it
    /// ended; until then both filters may be there.
    pub async fn change_rule(
        &self,
        known: &FilterRule,
        draft: &FilterDraft,
    ) -> Result<FilterOutcome, ProviderError> {
        if known.lock.is_some() {
            return Err(GmailError::InvalidInput("this rule cannot be changed here").into());
        }
        let there = self.client.filters().await?;
        let is_there = there.iter().any(|filter| filter.id == known.filter.id);
        // When the old one is gone and the new one there, this was done before.
        if !is_there && !there.iter().any(|filter| draft.is_in(filter)) {
            return Ok(FilterOutcome::Gone);
        }
        let mut draft = draft.clone();
        draft.criteria.exclude_chats = known.filter.criteria.exclude_chats;
        let rule = self.ensure(&draft, there).await?;
        if is_there && rule.filter.id != known.filter.id {
            self.client.delete_filter(&known.filter.id).await?;
        }
        Ok(FilterOutcome::Done(Box::new(rule)))
    }

    /// Deletes a rule, also one that is locked: whoever finds one that sends their mail away can stop it. One that is gone already
    /// is a success.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] but "not found".
    pub async fn delete_rule(&self, rule: &FilterRule) -> Result<(), ProviderError> {
        Ok(self.client.delete_filter(&rule.filter.id).await?)
    }
}

#[cfg(test)]
#[path = "tests/rules.rs"]
mod tests;
