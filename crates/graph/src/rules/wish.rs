//! A rule as the user wants it, and whether Microsoft can run it.

use std::fmt;

use serde_json::{Map, Value, json};

use super::record::{RuleAction, RuleRecord, RuleTest, sensitivity_name};
use crate::actions::{check_category, importance_name};
use crate::error::GraphError;
use crate::folders::FolderId;
use crate::organise::email_address;
use crate::text;

/// The longest word or phrase of a condition ("The maximum length of this parameter is 255 characters",
/// `New-InboxRule`).
const MAX_WORD_CHARS: usize = 255;
/// The longest name.
const MAX_NAME_CHARS: usize = 255;

/// What a rule can be asked to do with a message, here or at a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WishedAction {
    /// Something Microsoft can do.
    Do(RuleAction),
    /// Flag it. Graph has no such action.
    Flag,
}

/// A rule as it stands in the editor, each condition, exception and action a line. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleWish {
    /// Its name.
    pub name: String,
    /// The conditions. None: every message.
    pub tests: Vec<RuleTest>,
    /// One of the conditions is enough; otherwise all must be met.
    pub one_is_enough: bool,
    /// A message that meets any of these is left alone.
    pub exceptions: Vec<RuleTest>,
    /// What is done.
    pub actions: Vec<WishedAction>,
    /// Then no other rule.
    pub stops: bool,
}

impl fmt::Debug for RuleWish {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleWish")
            .field("tests", &self.tests)
            .field("one_is_enough", &self.one_is_enough)
            .field("exceptions", &self.exceptions)
            .field("actions", &self.actions)
            .field("stops", &self.stops)
            .finish_non_exhaustive()
    }
}

/// A line of the editor, counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum RuleLine {
    Test(usize),
    Exception(usize),
    Action(usize),
}

/// What keeps a rule from running at Microsoft. Each names its lines, so that the editor can say how to get it
/// there: take that line away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleObstacle {
    /// One condition is to be enough, and these are about something else than the first: Microsoft asks for one of
    /// several only within one field.
    OneOfDifferentFields(Vec<RuleLine>),
    /// All conditions are to be met, and these ask for a field once more: Microsoft has each field once, and a
    /// list in it means one of these.
    FieldTwice(Vec<RuleLine>),
    /// Microsoft has no such action (flagging).
    NoSuchAction(RuleLine),
    /// It moves or copies to a second folder, or gives a second importance, or moves what it deletes.
    SecondOfItsKind(RuleLine),
    /// A word or phrase is longer than 255 characters.
    TooLong(RuleLine),
}

/// A rule Microsoft can run, made with [`RuleWish::for_microsoft`]. There is no way to make one that sends mail on
/// or deletes it for good. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleDraft {
    pub(super) name: String,
    pub(super) tests: Vec<RuleTest>,
    pub(super) exceptions: Vec<RuleTest>,
    pub(super) actions: Vec<RuleAction>,
    pub(super) stops: bool,
}

impl fmt::Debug for RuleDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleDraft")
            .field("tests", &self.tests)
            .field("exceptions", &self.exceptions)
            .field("actions", &self.actions)
            .field("stops", &self.stops)
            .finish_non_exhaustive()
    }
}

impl RuleWish {
    /// A rule as it is at Microsoft, for the editor; `None` when it is locked ([`RuleRecord::lock`]).
    #[must_use]
    pub fn of(rule: &RuleRecord) -> Option<Self> {
        rule.lock().is_none().then(|| Self {
            name: rule.name.clone(),
            tests: rule.tests.clone(),
            one_is_enough: false,
            exceptions: rule.exceptions.clone(),
            actions: rule.actions.iter().cloned().map(WishedAction::Do).collect(),
            stops: rule.stops,
        })
    }

    /// Whether Microsoft can run this rule: the rule as it would be made there, or everything that prevents it.
    ///
    /// Lines about the same field become one where that means the same: with "one of these", and among the
    /// exceptions, where any is enough. "Subject has x" or "text has x" becomes "subject or text has x".
    ///
    /// # Errors
    ///
    /// What prevents it, in the order of the lines. The rule may still run on this computer.
    pub fn for_microsoft(&self) -> Result<RuleDraft, Vec<RuleObstacle>> {
        let mut obstacles = Vec::new();
        let tests = if self.one_is_enough {
            let (merged, _) = merged(&self.tests);
            if merged.len() > 1 {
                if let Some(joined) = subject_or_body(&merged) {
                    vec![joined]
                } else {
                    let first = self.tests[0].graph_name();
                    let others = lines(&self.tests, |test, _| test.graph_name() != first);
                    obstacles.push(RuleObstacle::OneOfDifferentFields(others));
                    merged
                }
            } else {
                merged
            }
        } else {
            let again = |test: &RuleTest, at: usize| {
                let earlier = self.tests[..at]
                    .iter()
                    .find(|other| other.graph_name() == test.graph_name());
                earlier.is_some_and(|earlier| earlier != test)
            };
            let again = lines(&self.tests, again);
            if !again.is_empty() {
                obstacles.push(RuleObstacle::FieldTwice(again));
            }
            merged(&self.tests).0
        };
        let (exceptions, twice) = merged(&self.exceptions);
        if !twice.is_empty() {
            let twice = twice.into_iter().map(RuleLine::Exception);
            obstacles.push(RuleObstacle::FieldTwice(twice.collect()));
        }
        let long = |tests: &[RuleTest], line: fn(usize) -> RuleLine| {
            let long = tests.iter().enumerate().filter(|(_, test)| is_long(test));
            long.map(|(at, _)| RuleObstacle::TooLong(line(at)))
                .collect::<Vec<_>>()
        };
        obstacles.extend(long(&self.tests, RuleLine::Test));
        obstacles.extend(long(&self.exceptions, RuleLine::Exception));
        let actions = self.actions_for_microsoft(&mut obstacles);
        if obstacles.is_empty() {
            Ok(RuleDraft {
                name: self.name.clone(),
                tests,
                exceptions,
                actions,
                stops: self.stops,
            })
        } else {
            Err(obstacles)
        }
    }

    fn actions_for_microsoft(&self, obstacles: &mut Vec<RuleObstacle>) -> Vec<RuleAction> {
        let mut actions: Vec<RuleAction> = Vec::new();
        for (at, wished) in self.actions.iter().enumerate() {
            let line = RuleLine::Action(at);
            let WishedAction::Do(action) = wished else {
                obstacles.push(RuleObstacle::NoSuchAction(line));
                continue;
            };
            if actions.contains(action) {
                continue;
            }
            if let RuleAction::Categorise(more) = action
                && let Some(RuleAction::Categorise(names)) = actions
                    .iter_mut()
                    .find(|other| matches!(other, RuleAction::Categorise(_)))
            {
                add_new(names, more);
                continue;
            }
            let is_second = actions.iter().any(|other| {
                action_name(other) == action_name(action)
                    || matches!(
                        (other, action),
                        (RuleAction::MoveTo(_), RuleAction::Delete)
                            | (RuleAction::Delete, RuleAction::MoveTo(_))
                    )
            });
            if is_second {
                obstacles.push(RuleObstacle::SecondOfItsKind(line));
            } else {
                actions.push(action.clone());
            }
        }
        actions
    }
}

fn lines(tests: &[RuleTest], is_wanted: impl Fn(&RuleTest, usize) -> bool) -> Vec<RuleLine> {
    let tests = tests.iter().enumerate();
    tests
        .filter(|(at, test)| is_wanted(test, *at))
        .map(|(at, _)| RuleLine::Test(at))
        .collect()
}

fn add_new<T: PartialEq + Clone>(list: &mut Vec<T>, more: &[T]) {
    for item in more {
        if !list.contains(item) {
            list.push(item.clone());
        }
    }
}

/// The tests with those about the same field joined, where any is enough; and the lines that could not be joined
/// (two different sizes, two importances).
fn merged(tests: &[RuleTest]) -> (Vec<RuleTest>, Vec<usize>) {
    let mut joined: Vec<RuleTest> = Vec::new();
    let mut left = Vec::new();
    for (at, test) in tests.iter().enumerate() {
        let same = joined
            .iter_mut()
            .find(|other| other.graph_name() == test.graph_name());
        match (same, test) {
            (None, test) => joined.push(test.clone()),
            (Some(RuleTest::From(list)), RuleTest::From(more))
            | (Some(RuleTest::SentTo(list)), RuleTest::SentTo(more)) => add_new(list, more),
            (Some(RuleTest::FromHas(list)), RuleTest::FromHas(more))
            | (Some(RuleTest::SentToHas(list)), RuleTest::SentToHas(more))
            | (Some(RuleTest::SubjectHas(list)), RuleTest::SubjectHas(more))
            | (Some(RuleTest::BodyHas(list)), RuleTest::BodyHas(more))
            | (Some(RuleTest::SubjectOrBodyHas(list)), RuleTest::SubjectOrBodyHas(more))
            | (Some(RuleTest::HeadersHave(list)), RuleTest::HeadersHave(more))
            | (Some(RuleTest::InCategory(list)), RuleTest::InCategory(more)) => add_new(list, more),
            (Some(other), test) if other == test => {}
            (Some(_), _) => left.push(at),
        }
    }
    (joined, left)
}

/// "Subject has x" or "text has x", with the same words in both.
fn subject_or_body(tests: &[RuleTest]) -> Option<RuleTest> {
    let ([RuleTest::SubjectHas(subject), RuleTest::BodyHas(body)]
    | [RuleTest::BodyHas(body), RuleTest::SubjectHas(subject)]) = tests
    else {
        return None;
    };
    let is_same = subject.len() == body.len() && subject.iter().all(|word| body.contains(word));
    is_same.then(|| RuleTest::SubjectOrBodyHas(subject.clone()))
}

fn words(test: &RuleTest) -> &[String] {
    match test {
        RuleTest::FromHas(words)
        | RuleTest::SentToHas(words)
        | RuleTest::SubjectHas(words)
        | RuleTest::BodyHas(words)
        | RuleTest::SubjectOrBodyHas(words)
        | RuleTest::HeadersHave(words)
        | RuleTest::InCategory(words) => words,
        _ => &[],
    }
}

fn is_long(test: &RuleTest) -> bool {
    let mut words = words(test).iter();
    words.any(|word| word.chars().count() > MAX_WORD_CHARS)
}

/// The property that says it.
fn action_name(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::MoveTo(_) => "moveToFolder",
        RuleAction::CopyTo(_) => "copyToFolder",
        RuleAction::Delete => "delete",
        RuleAction::MarkRead => "markAsRead",
        RuleAction::SetImportance(_) => "markImportance",
        RuleAction::Categorise(_) => "assignCategories",
    }
}

/// Conditions or exceptions as Graph takes them.
fn tests_json(tests: &[RuleTest]) -> Result<Value, GraphError> {
    let mut json = Map::new();
    for test in tests {
        let value = match test {
            RuleTest::From(people) | RuleTest::SentTo(people) => {
                if people.is_empty() {
                    return Err(GraphError::InvalidInput("a condition names nobody"));
                }
                people
                    .iter()
                    .map(|person| Ok(json!({ "emailAddress": email_address(person)? })))
                    .collect::<Result<Value, GraphError>>()?
            }
            RuleTest::WithFiles | RuleTest::ToMe(_) | RuleTest::OfKind(_) => json!(true),
            RuleTest::OfImportance(importance) => json!(importance_name(*importance)),
            RuleTest::OfSensitivity(sensitivity) => json!(sensitivity_name(*sensitivity)),
            RuleTest::FlaggedFor(flag) => json!(flag),
            RuleTest::Size(None, None) => {
                return Err(GraphError::InvalidInput("a condition names no size"));
            }
            RuleTest::Size(least, most) => {
                if least.zip(*most).is_some_and(|(least, most)| least > most) {
                    return Err(GraphError::InvalidInput("no message has such a size"));
                }
                json!({ "minimumSize": least, "maximumSize": most })
            }
            test => {
                let words: Vec<String> = words(test)
                    .iter()
                    .map(|word| text::one_line(word, usize::MAX / 8))
                    .collect();
                if words.is_empty() || words.iter().any(String::is_empty) {
                    return Err(GraphError::InvalidInput("a condition has no words"));
                }
                json!(words)
            }
        };
        json.insert(test.graph_name().to_owned(), value);
    }
    Ok(Value::Object(json))
}

impl RuleDraft {
    /// The rule as Graph takes it, without its place.
    pub(super) fn to_json(&self) -> Result<Map<String, Value>, GraphError> {
        let name = text::one_line(&self.name, usize::MAX / 8);
        if name.is_empty() {
            return Err(GraphError::InvalidInput("a rule needs a name"));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(GraphError::InvalidInput("the rule's name is too long"));
        }
        if self.actions.is_empty() && !self.stops {
            return Err(GraphError::InvalidInput("a rule that does nothing"));
        }
        let mut actions = Map::new();
        for action in &self.actions {
            let value = match action {
                RuleAction::MoveTo(folder) | RuleAction::CopyTo(folder) => json!(folder.as_str()),
                RuleAction::Delete | RuleAction::MarkRead => json!(true),
                RuleAction::SetImportance(importance) => json!(importance_name(*importance)),
                RuleAction::Categorise(names) => {
                    if names.is_empty() {
                        return Err(GraphError::InvalidInput("a category needs a name"));
                    }
                    names.iter().try_for_each(|name| check_category(name))?;
                    json!(names)
                }
            };
            actions.insert(action_name(action).to_owned(), value);
        }
        if self.stops {
            actions.insert("stopProcessingRules".to_owned(), json!(true));
        }
        let mut json = Map::new();
        json.insert("displayName".to_owned(), json!(name));
        json.insert("conditions".to_owned(), tests_json(&self.tests)?);
        json.insert("exceptions".to_owned(), tests_json(&self.exceptions)?);
        json.insert("actions".to_owned(), Value::Object(actions));
        Ok(json)
    }

    /// The same as it would stand in the editor, its lines joined as Microsoft has them.
    #[must_use]
    pub fn to_wish(&self) -> RuleWish {
        RuleWish {
            name: self.name.clone(),
            tests: self.tests.clone(),
            one_is_enough: false,
            exceptions: self.exceptions.clone(),
            actions: self.actions.iter().cloned().map(WishedAction::Do).collect(),
            stops: self.stops,
        }
    }

    /// The folders of this draft beside those `rule` has in their place.
    pub(super) fn folder_pairs<'a>(
        &'a self,
        rule: &'a RuleRecord,
    ) -> Vec<(&'a FolderId, &'a FolderId)> {
        let pair = |action: &'a RuleAction, other: &'a RuleAction| match (action, other) {
            (RuleAction::MoveTo(wanted), RuleAction::MoveTo(named))
            | (RuleAction::CopyTo(wanted), RuleAction::CopyTo(named)) => Some((wanted, named)),
            _ => None,
        };
        let others = |action| rule.actions.iter().find_map(|other| pair(action, other));
        self.actions.iter().filter_map(others).collect()
    }

    /// Whether `rule` says what this draft says. Words are compared without their case, as Outlook keeps them in its
    /// own (Microsoft's example sends "adele" and gets "ADELE"), people by their addresses. **Folders only by whether there is one**:
    /// Microsoft may name one by another of its ids. [`GraphClient::change_rule`](crate::GraphClient::change_rule) and
    /// [`GraphClient::settle_new_rule`](crate::GraphClient::settle_new_rule) ask which it is.
    #[must_use]
    pub fn is_in(&self, rule: &RuleRecord) -> bool {
        let tests = |tests: &[RuleTest]| tests_json(tests).map(|tests| plain(&tests)).ok();
        let actions = |actions: &[RuleAction]| {
            let mut said: Vec<String> = actions
                .iter()
                .map(|action| match action {
                    RuleAction::Categorise(names) => {
                        let mut names: Vec<_> =
                            names.iter().map(|name| name.to_lowercase()).collect();
                        names.sort();
                        format!("{names:?}")
                    }
                    RuleAction::SetImportance(importance) => format!("{importance:?}"),
                    action => action_name(action).to_owned(),
                })
                .collect();
            said.sort();
            said
        };
        rule.lock().is_none()
            && text::one_line(&self.name, usize::MAX / 8) == rule.name
            && self.stops == rule.stops
            && actions(&self.actions) == actions(&rule.actions)
            && tests(&self.tests).is_some()
            && tests(&self.tests) == tests(&rule.tests)
            && tests(&self.exceptions) == tests(&rule.exceptions)
    }
}

/// Conditions to compare: lists sorted, everything in lower case, people without their names.
fn plain(tests: &Value) -> Value {
    match tests {
        Value::String(text) => json!(text.to_lowercase()),
        Value::Array(list) => {
            let mut list: Vec<Value> = list.iter().map(plain).collect();
            list.sort_by_key(Value::to_string);
            Value::Array(list)
        }
        Value::Object(object) => match object.get("emailAddress") {
            Some(person) => plain(&person["address"]),
            None => object
                .iter()
                .map(|(name, value)| (name.clone(), plain(value)))
                .collect(),
        },
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::record::{MailKind, ToMe, parse_rule};
    use super::*;
    use crate::messages::{Importance, Mailbox};

    fn list(words: &str) -> Vec<String> {
        words.split_whitespace().map(str::to_owned).collect()
    }

    fn subject(words: &str) -> RuleTest {
        RuleTest::SubjectHas(list(words))
    }

    fn body(words: &str) -> RuleTest {
        RuleTest::BodyHas(list(words))
    }

    fn from(name: &str) -> RuleTest {
        RuleTest::From(vec![Mailbox {
            name: name.to_owned(),
            address: format!("{name}@example.com"),
        }])
    }

    fn folder(id: &str) -> FolderId {
        FolderId::from_stored(id).unwrap()
    }

    fn wish(tests: Vec<RuleTest>, one_is_enough: bool) -> RuleWish {
        RuleWish {
            name: "Travel".to_owned(),
            tests,
            one_is_enough,
            exceptions: vec![],
            actions: vec![WishedAction::Do(RuleAction::MoveTo(folder("f1")))],
            stops: true,
        }
    }

    #[test]
    fn all_of_different_fields_and_one_of_the_same_field_run_at_microsoft() {
        let draft = wish(vec![from("travel"), subject("booking")], false).for_microsoft();
        assert_eq!(draft.unwrap().tests.len(), 2);
        let draft = wish(vec![subject("a"), subject("b a")], true).for_microsoft();
        assert_eq!(draft.unwrap().tests, [subject("a b")]);
        let draft = wish(vec![from("a"), from("b")], true)
            .for_microsoft()
            .unwrap();
        assert!(matches!(&draft.tests[..], [RuleTest::From(people)] if people.len() == 2));
        let draft = wish(vec![body("a b"), subject("b a")], true).for_microsoft();
        assert_eq!(
            draft.unwrap().tests,
            [RuleTest::SubjectOrBodyHas(list("b a"))]
        );
        // The same line twice asks for nothing more.
        let draft = wish(vec![subject("a"), subject("a")], false).for_microsoft();
        assert_eq!(draft.unwrap().tests, [subject("a")]);
        assert_eq!(wish(vec![], true).for_microsoft().unwrap().tests, []);
    }

    #[test]
    fn what_microsoft_cannot_do_is_named_by_its_line() {
        use RuleLine::{Action, Exception, Test};
        let obstacle = |wish: RuleWish| wish.for_microsoft().unwrap_err();
        let mixed = wish(
            vec![from("a"), subject("x"), from("b"), RuleTest::WithFiles],
            true,
        );
        assert_eq!(
            obstacle(mixed),
            [RuleObstacle::OneOfDifferentFields(vec![Test(1), Test(3)])]
        );
        let other_words = wish(vec![subject("a"), body("b")], true);
        assert_eq!(
            obstacle(other_words),
            [RuleObstacle::OneOfDifferentFields(vec![Test(1)])]
        );
        let twice = wish(vec![subject("a"), from("a"), subject("b")], false);
        assert_eq!(obstacle(twice), [RuleObstacle::FieldTwice(vec![Test(2)])]);

        let mut many = wish(vec![subject(&"x".repeat(256))], false);
        many.exceptions = vec![
            RuleTest::OfImportance(Importance::Low),
            RuleTest::OfImportance(Importance::High),
            RuleTest::FromHas(vec!["y".repeat(256)]),
            RuleTest::ToMe(ToMe::ToOrCc),
        ];
        many.actions = vec![
            WishedAction::Flag,
            WishedAction::Do(RuleAction::MoveTo(folder("f1"))),
            WishedAction::Do(RuleAction::MoveTo(folder("f2"))),
            WishedAction::Do(RuleAction::Delete),
        ];
        assert_eq!(
            obstacle(many),
            [
                RuleObstacle::FieldTwice(vec![Exception(1)]),
                RuleObstacle::TooLong(Test(0)),
                RuleObstacle::TooLong(Exception(2)),
                RuleObstacle::NoSuchAction(Action(0)),
                RuleObstacle::SecondOfItsKind(Action(2)),
                RuleObstacle::SecondOfItsKind(Action(3)),
            ]
        );
    }

    #[test]
    fn actions_of_a_kind_are_joined_where_they_can_be() {
        let mut wish = wish(vec![], false);
        let name = |name: &str| WishedAction::Do(RuleAction::Categorise(list(name)));
        wish.actions = vec![
            name("a"),
            name("b a"),
            name("a"),
            WishedAction::Do(RuleAction::MarkRead),
        ];
        let draft = wish.for_microsoft().unwrap();
        assert_eq!(
            draft.actions,
            [RuleAction::Categorise(list("a b")), RuleAction::MarkRead]
        );
    }

    #[test]
    fn a_draft_that_makes_no_sense_is_not_sent() {
        let draft = |change: fn(&mut RuleWish)| {
            let mut wish = wish(vec![subject("a")], false);
            change(&mut wish);
            wish.for_microsoft().unwrap().to_json()
        };
        assert!(draft(|_| {}).is_ok());
        assert!(draft(|wish| wish.actions.clear()).is_ok());
        let bad: [fn(&mut RuleWish); 11] = [
            |wish| wish.name = " \n".to_owned(),
            |wish| wish.name = "x".repeat(256),
            |wish| (wish.actions, wish.stops) = (vec![], false),
            |wish| wish.tests = vec![subject("")],
            |wish| wish.tests = vec![RuleTest::BodyHas(vec![" ".to_owned()])],
            |wish| wish.tests = vec![RuleTest::From(vec![])],
            |wish| {
                wish.exceptions = vec![RuleTest::SentTo(vec![Mailbox {
                    name: "x".to_owned(),
                    address: String::new(),
                }])];
            },
            |wish| wish.tests = vec![RuleTest::Size(None, None)],
            |wish| wish.tests = vec![RuleTest::Size(Some(5), Some(4))],
            |wish| wish.actions = vec![WishedAction::Do(RuleAction::Categorise(vec![]))],
            |wish| {
                wish.actions = vec![WishedAction::Do(RuleAction::Categorise(vec![
                    "a\nb".to_owned(),
                ]))];
            },
        ];
        for (at, bad) in bad.into_iter().enumerate() {
            assert!(
                matches!(draft(bad), Err(GraphError::InvalidInput(_))),
                "{at}"
            );
        }
    }

    #[test]
    fn debug_shows_no_word() {
        let wish = wish(vec![subject("booking"), from("priya")], false);
        let shown = format!("{wish:?} {:?}", wish.for_microsoft().unwrap());
        for secret in ["booking", "priya", "Travel"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
    }

    fn any_test() -> impl Strategy<Value = RuleTest> {
        let words = || prop::collection::vec("[a-zA-Z]{1,8}( [a-z]{1,4})?", 1..4);
        prop_oneof![
            words().prop_map(RuleTest::SubjectHas),
            words().prop_map(RuleTest::BodyHas),
            words().prop_map(RuleTest::FromHas),
            words().prop_map(RuleTest::InCategory),
            words().prop_map(RuleTest::HeadersHave),
            words().prop_map(RuleTest::SentToHas),
            "[a-z]{1,8}".prop_map(|name| from(&name)),
            Just(RuleTest::WithFiles),
            Just(RuleTest::ToMe(ToMe::Only)),
            Just(RuleTest::OfKind(MailKind::Voicemail)),
            Just(RuleTest::OfSensitivity(
                crate::calendars::Sensitivity::Private
            )),
            Just(RuleTest::FlaggedFor("followUp".to_owned())),
            (1_u32..500, 500_u32..1_000)
                .prop_map(|(least, most)| RuleTest::Size(Some(least), Some(most))),
        ]
    }

    proptest! {
        /// What is written is read back the same, and nothing of the wish is lost: every line is in the draft or in
        /// an obstacle.
        #[test]
        fn a_wish_is_made_in_full_or_refused(
            tests in prop::collection::vec(any_test(), 0..5),
            exceptions in prop::collection::vec(any_test(), 0..4),
            one_is_enough in any::<bool>(),
        ) {
            let wish = RuleWish { exceptions, ..wish(tests, one_is_enough) };
            let Ok(draft) = wish.for_microsoft() else {
                let kinds: std::collections::HashSet<_> =
                    wish.tests.iter().map(RuleTest::graph_name).collect();
                prop_assert!(
                    kinds.len() > 1 || kinds.len() < wish.tests.len() || wish.exceptions.len() > 1
                );
                return Ok(());
            };
            let mut json = Value::Object(draft.to_json().unwrap());
            json["id"] = json!("r1");
            json["sequence"] = json!(1);
            json["isEnabled"] = json!(true);
            let record = parse_rule(&json).unwrap();
            prop_assert_eq!(record.lock(), None);
            prop_assert!(draft.is_in(&record));
            let again = RuleWish::of(&record).unwrap().for_microsoft().unwrap();
            prop_assert!(again.is_in(&record));
            for test in wish.tests.iter().chain(&wish.exceptions) {
                for word in words(test) {
                    prop_assert!(json.to_string().contains(word));
                }
            }
        }
    }
}
