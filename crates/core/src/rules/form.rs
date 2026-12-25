//! A rule as the editor has it: what is wrong with it, where it can run, and the sentence it reads as.

use std::collections::HashMap;

use my_mail_model::{Importance, Rule, RuleAction, RuleFolder, RuleLine, RuleMailKind, RulePerson};
use my_mail_model::{RulePrivacy, RuleTest, RuleToMe, ServerId, rule_text};
use my_mail_provider::{RuleObstacle, RulesAt, rule_obstacles};
use my_mail_store::mail_actions;

use super::fits;

/// Where a rule runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleHome {
    /// At Microsoft.
    Microsoft,
    /// At Google.
    Google,
    /// On this computer, while my-mail is running.
    Here,
}

/// What has to be put right before a rule can be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RuleMistake {
    /// Nothing was written in this line.
    Empty(RuleLine),
    /// A word or an address in this line is longer than 255 characters. It is not cut: what is shorter fits more messages.
    TooLong(RuleLine),
    /// No message can have what is written in this line: a pattern, two addresses in one, no address where one is asked for.
    CannotMatch(RuleLine),
    /// No folder was chosen in this line.
    NoFolder(RuleLine),
    /// It moves or deletes a message that an earlier line moves or deletes already.
    SecondPlace(RuleLine),
    /// It does nothing.
    NoAction,
    /// Neither the server nor this computer can run it.
    RunsNowhere,
}

/// What the editor shows of a rule while it is written. `Debug` shows no words of it.
#[derive(Clone, PartialEq, Eq)]
pub struct RuleChecked {
    /// Whose server runs rules for this account.
    pub server: Option<RulesAt>,
    /// Where it will run; `None` while something is wrong with it.
    pub runs: Option<RuleHome>,
    /// Why it doesn't run at the server; empty when it does, and for an account whose server runs none.
    pub obstacles: Vec<RuleObstacle>,
    /// The lines this computer can do nothing with, when neither can run it.
    pub not_here: Vec<RuleLine>,
    /// What has to be put right.
    pub mistakes: Vec<RuleMistake>,
    /// The rule as a sentence, "From Green Line Travel · move to Travel".
    pub sentence: String,
}

impl std::fmt::Debug for RuleChecked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuleChecked")
            .field("runs", &self.runs)
            .field("obstacles", &self.obstacles)
            .field("not_here", &self.not_here)
            .field("mistakes", &self.mistakes)
            .finish_non_exhaustive()
    }
}

/// What the folders of an account are called at its server.
pub(super) type FolderIds = HashMap<my_mail_model::FolderId, ServerId>;

/// Looks at `rule`, for an account whose server runs rules when `server` names it. `folders` are those of the account: which one it is
/// can decide whether the server can run the rule, as at Google, where one is all mail and not a label.
pub(super) fn check(
    rule: &Rule<RuleFolder>,
    server: Option<RulesAt>,
    folders: &FolderIds,
) -> RuleChecked {
    let mut mistakes = Vec::new();
    let mut look = |tests: &[RuleTest], line: fn(usize) -> RuleLine| {
        for (at, test) in tests.iter().enumerate() {
            if test.is_empty() {
                mistakes.push(RuleMistake::Empty(line(at)));
            } else if test.is_too_long() {
                mistakes.push(RuleMistake::TooLong(line(at)));
            } else if !test.can_match() {
                mistakes.push(RuleMistake::CannotMatch(line(at)));
            }
        }
    };
    look(&rule.tests, RuleLine::Test);
    look(&rule.exceptions, RuleLine::Exception);
    let mut has_place = false;
    for (at, action) in rule.actions.iter().enumerate() {
        let line = RuleLine::Action(at);
        match action {
            RuleAction::Categorise(names)
                if names.is_empty() || names.iter().any(|name| rule_text(name).is_empty()) =>
            {
                mistakes.push(RuleMistake::Empty(line));
            }
            _ if action.is_too_long() => mistakes.push(RuleMistake::TooLong(line)),
            _ if action
                .folder()
                .is_some_and(|one| one.id.is_none() && one.server.is_none()) =>
            {
                mistakes.push(RuleMistake::NoFolder(line));
            }
            _ => {}
        }
        if action.takes_away() {
            if has_place {
                mistakes.push(RuleMistake::SecondPlace(line));
            }
            has_place = true;
        }
    }
    if rule.actions.is_empty() {
        mistakes.push(RuleMistake::NoAction);
    }

    let obstacles = server.map_or_else(Vec::new, |server| {
        let named = rule.clone().cleaned().with_folders(|one| {
            if let Some(id) = one.id.and_then(|id| folders.get(&id)) {
                return Ok(id.clone());
            }
            // Of one that isn't known it counts only that it is the same one or another.
            let own = one.id.map_or(0, my_mail_model::FolderId::raw);
            let id = one.server.unwrap_or_else(|| format!("folder-{own}"));
            id.parse::<ServerId>()
        });
        named.map_or_else(|_| Vec::new(), |named| rule_obstacles(server, &named))
    });
    let mut not_here = Vec::new();
    let runs = match server {
        _ if !mistakes.is_empty() => None,
        Some(server) if obstacles.is_empty() => Some(match server {
            RulesAt::Microsoft => RuleHome::Microsoft,
            RulesAt::Google => RuleHome::Google,
        }),
        _ => {
            not_here = lines_not_here(rule);
            not_here.is_empty().then_some(RuleHome::Here)
        }
    };
    if runs.is_none() && mistakes.is_empty() {
        mistakes.push(RuleMistake::RunsNowhere);
    }
    RuleChecked {
        server,
        runs,
        obstacles,
        not_here,
        mistakes,
        sentence: sentence(rule),
    }
}

/// The lines this computer can do nothing with.
pub(super) fn lines_not_here(rule: &Rule<RuleFolder>) -> Vec<RuleLine> {
    let tests = |tests: &[RuleTest], line: fn(usize) -> RuleLine| -> Vec<RuleLine> {
        let not = tests
            .iter()
            .enumerate()
            .filter(|(_, test)| !fits::can_tell(test));
        not.map(|(at, _)| line(at)).collect()
    };
    let mut lines = tests(&rule.tests, RuleLine::Test);
    lines.extend(tests(&rule.exceptions, RuleLine::Exception));
    for (at, action) in rule.actions.iter().enumerate() {
        let alone = Rule {
            name: String::new(),
            tests: Vec::new(),
            one_is_enough: false,
            exceptions: Vec::new(),
            actions: vec![action.clone()],
            stops: false,
        };
        if mail_actions(&alone).is_none() {
            lines.push(RuleLine::Action(at));
        }
    }
    lines
}

/// The rule as a sentence. Its words are the user's own, or a stranger's where the rule was made elsewhere: shown plain.
pub(super) fn sentence(rule: &Rule<RuleFolder>) -> String {
    let joint = if rule.one_is_enough { " or " } else { " and " };
    let tests: Vec<String> = rule.tests.iter().map(test_words).collect();
    let mut said = if tests.is_empty() {
        "every message".to_owned()
    } else {
        tests.join(joint)
    };
    if !rule.exceptions.is_empty() {
        let exceptions: Vec<String> = rule.exceptions.iter().map(test_words).collect();
        said.push_str(", except ");
        said.push_str(&exceptions.join(" or "));
    }
    let mut parts = vec![capital(&said)];
    parts.extend(rule.actions.iter().map(action_words));
    if rule.stops {
        parts.push("then no other rule".to_owned());
    }
    parts.join(" · ")
}

/// Words of a subject that say nothing about what it is about.
const EMPTY_WORDS: [&str; 40] = [
    "about", "after", "again", "also", "been", "before", "could", "does", "dear", "every", "from",
    "have", "hello", "here", "into", "just", "like", "more", "most", "need", "only", "other",
    "over", "please", "some", "that", "their", "them", "then", "there", "these", "they", "this",
    "what", "when", "will", "with", "would", "your", "yours",
];

/// The first word of a subject that is likely to stand in others like it, in small letters: no number, no date, no "Re", no "your".
pub(super) fn telling_word(subject: &str) -> Option<String> {
    let words = subject.split(|letter: char| !letter.is_alphanumeric());
    let mut words = words.map(rule_text);
    words.find(|word| {
        word.chars().count() >= 4
            && word.chars().all(char::is_alphabetic)
            && !EMPTY_WORDS.contains(&word.as_str())
    })
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
}

/// "a", "a or b", "a, b or c".
fn one_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} or {last}", first.join(", ")),
    }
}

fn quoted(words: &[String]) -> String {
    let words: Vec<String> = words.iter().map(|word| format!("“{word}”")).collect();
    one_of(&words)
}

fn people(people: &[RulePerson]) -> String {
    let name = |one: &RulePerson| {
        let name = if one.name.is_empty() {
            &one.address
        } else {
            &one.name
        };
        name.clone()
    };
    one_of(&people.iter().map(name).collect::<Vec<_>>())
}

fn importance_words(importance: Importance) -> &'static str {
    match importance {
        Importance::Low => "not important",
        Importance::Normal => "of normal importance",
        Importance::High => "important",
    }
}

fn test_words(test: &RuleTest) -> String {
    match test {
        RuleTest::From(list) => format!("from {}", people(list)),
        RuleTest::FromHas(words) => format!("sender has {}", quoted(words)),
        RuleTest::SentTo(list) => format!("to {}", people(list)),
        RuleTest::SentToHas(words) => format!("recipients have {}", quoted(words)),
        RuleTest::SubjectHas(words) => format!("subject has {}", quoted(words)),
        RuleTest::TextHas(words) => format!("text has {}", quoted(words)),
        RuleTest::SubjectOrTextHas(words) => format!("subject or text has {}", quoted(words)),
        RuleTest::HeadersHave(words) => format!("headers have {}", quoted(words)),
        RuleTest::InCategory(names) => format!("in category {}", one_of(names)),
        RuleTest::WithFiles => "with files".to_owned(),
        RuleTest::OfImportance(importance) => importance_words(*importance).to_owned(),
        RuleTest::OfPrivacy(privacy) => match privacy {
            RulePrivacy::Normal => "not marked as private",
            RulePrivacy::Personal => "marked as personal",
            RulePrivacy::Private => "marked as private",
            RulePrivacy::Confidential => "marked as confidential",
        }
        .to_owned(),
        RuleTest::ToMe(how) => match how {
            RuleToMe::To => "to me",
            RuleToMe::Cc => "with me in Cc",
            RuleToMe::ToOrCc => "to me or with me in Cc",
            RuleToMe::Only => "only to me",
            RuleToMe::Not => "not to me",
        }
        .to_owned(),
        RuleTest::OfKind(kind) => match kind {
            RuleMailKind::ApprovalRequest => "requests for approval",
            RuleMailKind::AutomaticForward => "mail forwarded automatically",
            RuleMailKind::AutomaticReply => "automatic replies",
            RuleMailKind::Encrypted => "encrypted mail",
            RuleMailKind::MeetingRequest => "invitations",
            RuleMailKind::MeetingResponse => "answers to invitations",
            RuleMailKind::NonDeliveryReport => "mail that came back",
            RuleMailKind::PermissionControlled => "mail with restricted permission",
            RuleMailKind::ReadReceipt => "read receipts",
            RuleMailKind::Signed => "signed mail",
            RuleMailKind::Voicemail => "voicemail",
        }
        .to_owned(),
        RuleTest::FlaggedFor(_) => "flagged by the sender".to_owned(),
        RuleTest::Size { least, most } => match (least, most) {
            (Some(least), Some(most)) => format!("between {least} and {most} KB"),
            (Some(least), None) => format!("larger than {least} KB"),
            (None, Some(most)) => format!("smaller than {most} KB"),
            (None, None) => "of any size".to_owned(),
        },
    }
}

fn action_words(action: &RuleAction<RuleFolder>) -> String {
    match action {
        RuleAction::MoveTo(folder) => format!("move to {}", folder.name.as_str()),
        RuleAction::CopyTo(folder) => format!("copy to {}", folder.name.as_str()),
        RuleAction::Delete => "delete".to_owned(),
        RuleAction::MarkRead => "mark as read".to_owned(),
        RuleAction::SetImportance(importance) => {
            format!("mark as {}", importance_words(*importance))
        }
        RuleAction::Categorise(names) => format!("category {}", names.join(", ")),
        RuleAction::Flag => "flag".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{FolderId, FolderName};

    use super::*;

    fn folder(id: i64) -> RuleFolder {
        RuleFolder {
            id: FolderId::from_raw(id),
            server: None,
            name: FolderName::new("Travel"),
        }
    }

    fn rule(tests: Vec<RuleTest>, actions: Vec<RuleAction<RuleFolder>>) -> Rule<RuleFolder> {
        Rule {
            name: "Travel".to_owned(),
            tests,
            one_is_enough: false,
            exceptions: Vec::new(),
            actions,
            stops: false,
        }
    }

    fn has(word: &str) -> RuleTest {
        RuleTest::SubjectHas(vec![word.to_owned()])
    }

    /// At Google all mail is no label: a rule that takes mail out of the inbox and gives it a label is a filter there.
    #[test]
    fn at_google_all_mail_is_no_second_label() {
        let all_mail = folder(4);
        let label = RuleAction::Categorise(vec!["Travel".to_owned()]);
        let both = rule(vec![has("x")], vec![RuleAction::MoveTo(all_mail), label]);
        let id = my_mail_model::FolderId::from_raw(4).unwrap();
        for (name, runs) in [("all-mail", RuleHome::Google), ("Label_4", RuleHome::Here)] {
            let folders = FolderIds::from([(id, name.parse().unwrap())]);
            let checked = check(&both, Some(RulesAt::Google), &folders);
            assert_eq!(checked.runs, Some(runs), "{checked:?}");
        }
    }

    #[test]
    fn what_is_missing_is_named_with_its_line() {
        let nobody = RuleFolder {
            id: None,
            ..folder(1)
        };
        let mut bad = rule(
            vec![has("x"), has(" \u{200b}")],
            vec![
                RuleAction::MoveTo(nobody),
                RuleAction::Delete,
                RuleAction::Categorise(vec![" ".to_owned()]),
            ],
        );
        bad.exceptions = vec![RuleTest::Size {
            least: None,
            most: None,
        }];
        let checked = check(&bad, Some(RulesAt::Microsoft), &FolderIds::new());
        assert_eq!(checked.runs, None);
        assert_eq!(
            checked.mistakes,
            [
                RuleMistake::Empty(RuleLine::Test(1)),
                RuleMistake::Empty(RuleLine::Exception(0)),
                RuleMistake::NoFolder(RuleLine::Action(0)),
                RuleMistake::SecondPlace(RuleLine::Action(1)),
                RuleMistake::Empty(RuleLine::Action(2)),
            ]
        );
        let idle = check(&rule(vec![has("x")], vec![]), None, &FolderIds::new());
        assert_eq!(idle.mistakes, [RuleMistake::NoAction]);
    }

    /// A shorter word would fit more messages, so none is made.
    #[test]
    fn a_word_that_is_too_long_is_refused_and_not_cut() {
        let long = || vec!["a".repeat(256)];
        let person = || {
            vec![RulePerson {
                name: String::new(),
                address: format!("{}@example.com", "a".repeat(256)),
            }]
        };
        let rule: Rule<RuleFolder> = Rule {
            name: String::new(),
            tests: vec![
                RuleTest::SubjectHas(vec!["a".repeat(255)]),
                RuleTest::SubjectHas(long()),
                RuleTest::From(person()),
            ],
            one_is_enough: false,
            exceptions: vec![RuleTest::TextHas(long())],
            actions: vec![RuleAction::Flag, RuleAction::Categorise(long())],
            stops: false,
        };
        for server in [None, Some(RulesAt::Microsoft), Some(RulesAt::Google)] {
            let checked = check(&rule, server, &FolderIds::new());
            assert_eq!(
                checked.mistakes,
                [
                    RuleMistake::TooLong(RuleLine::Test(1)),
                    RuleMistake::TooLong(RuleLine::Test(2)),
                    RuleMistake::TooLong(RuleLine::Exception(0)),
                    RuleMistake::TooLong(RuleLine::Action(1)),
                ]
            );
            assert_eq!(checked.runs, None);
        }
    }

    #[test]
    fn it_runs_at_the_server_or_here_and_says_why() {
        let one = rule(vec![has("x")], vec![RuleAction::MoveTo(folder(3))]);
        let runs = |rule, server| {
            let checked = check(rule, server, &FolderIds::new());
            (checked.runs, checked.obstacles.len(), checked.not_here)
        };
        assert_eq!(
            runs(&one, Some(RulesAt::Microsoft)),
            (Some(RuleHome::Microsoft), 0, vec![])
        );
        assert_eq!(
            runs(&one, Some(RulesAt::Google)),
            (Some(RuleHome::Google), 0, vec![])
        );
        assert_eq!(runs(&one, None), (Some(RuleHome::Here), 0, vec![]));
        // Google looks for no words in the text alone, and this computer does.
        let text = rule(
            vec![RuleTest::TextHas(vec!["x".to_owned()])],
            vec![RuleAction::MoveTo(folder(3))],
        );
        assert_eq!(
            runs(&text, Some(RulesAt::Google)),
            (Some(RuleHome::Here), 1, vec![])
        );
        // Neither can copy at Google, and a flag is none of Microsoft's actions.
        let both = rule(
            vec![RuleTest::HeadersHave(vec!["x".to_owned()])],
            vec![RuleAction::CopyTo(folder(3)), RuleAction::Flag],
        );
        let checked = check(&both, Some(RulesAt::Microsoft), &FolderIds::new());
        assert_eq!(checked.runs, None);
        assert_eq!(checked.mistakes, [RuleMistake::RunsNowhere]);
        assert_eq!(checked.not_here, [RuleLine::Test(0), RuleLine::Action(0)]);
        // Of a folder my-mail does not know, the server knows.
        let elsewhere = RuleFolder {
            id: None,
            server: Some("there".to_owned()),
            name: FolderName::new(""),
        };
        let theirs = rule(vec![has("x")], vec![RuleAction::MoveTo(elsewhere)]);
        assert_eq!(
            runs(&theirs, Some(RulesAt::Microsoft)).0,
            Some(RuleHome::Microsoft)
        );
        assert_eq!(runs(&theirs, None).0, None);
    }

    #[test]
    fn a_subject_gives_a_word_that_others_like_it_have() {
        let word = |subject| telling_word(subject);
        assert_eq!(
            word("Re: Your Booking BK-4471 is confirmed").as_deref(),
            Some("booking")
        );
        assert_eq!(
            word("Rezervasyonunuz onaylandı").as_deref(),
            Some("rezervasyonunuz")
        );
        assert_eq!(word("AW: 2026-12-24"), None);
        assert_eq!(word(""), None);
        assert_eq!(word("From your…"), None);
    }

    #[test]
    fn a_rule_reads_as_a_sentence() {
        let person = RulePerson {
            name: "Green Line Travel".to_owned(),
            address: "green@example.com".to_owned(),
        };
        let nameless = RulePerson {
            name: String::new(),
            address: "blue@example.com".to_owned(),
        };
        let mut one = rule(
            vec![RuleTest::From(vec![person.clone()])],
            vec![RuleAction::MoveTo(folder(3))],
        );
        assert_eq!(sentence(&one), "From Green Line Travel · move to Travel");
        one.tests = vec![
            RuleTest::From(vec![person, nameless]),
            RuleTest::SubjectHas(["a", "b", "c"].map(str::to_owned).to_vec()),
        ];
        one.one_is_enough = true;
        one.exceptions = vec![RuleTest::WithFiles];
        one.stops = true;
        one.actions
            .push(RuleAction::SetImportance(Importance::High));
        assert_eq!(
            sentence(&one),
            "From Green Line Travel or blue@example.com or subject has “a”, “b” or “c”, except with files · \
             move to Travel · mark as important · then no other rule"
        );
        let all = rule(vec![], vec![RuleAction::MarkRead]);
        assert_eq!(sentence(&all), "Every message · mark as read");
        assert!(!format!("{:?}", check(&one, None, &FolderIds::new())).contains("Travel"));
    }
}
