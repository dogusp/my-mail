//! The words of the rules (DESIGN §3.42) that carry something of theirs: the page, its toasts and the editor.
//! Plain Rust, tested without Qt.
//!
//! [`phrases`] has the words that no board shows, in one place: §3.42 lists them. The words of a rule's sentence are the
//! core's (`rules/form.rs`).

use my_mail_core::{
    Rule, RuleAction, RuleFolder, RuleHome, RuleLine, RuleLock, RuleMistake, RuleObstacle,
    RuleProblem, RuleRow, RuleTest, RuleToMe, RulesAt, RulesPage,
};

use super::rule_lines::Unclear;
use super::search_view::thousands;

/// The fields of the editor and the messages around it (DESIGN §3.42, "Words without a board").
pub(crate) mod phrases {
    /// What a condition looks at.
    pub(crate) const FROM: &str = "From";
    pub(crate) const TO: &str = "To or Cc";
    pub(crate) const SUBJECT: &str = "Subject";
    pub(crate) const TEXT: &str = "Text";
    pub(crate) const SUBJECT_OR_TEXT: &str = "Subject or text";
    pub(crate) const CATEGORY: &str = "Category";
    pub(crate) const LABEL: &str = "Label";
    pub(crate) const FILES: &str = "With files";
    pub(crate) const IMPORTANCE: &str = "Importance";
    pub(crate) const TO_ME: &str = "To me";
    pub(crate) const KIND: &str = "Kind of mail";
    pub(crate) const SIZE: &str = "Size";
    pub(crate) const HEADERS: &str = "Headers";
    pub(crate) const PRIVACY: &str = "Privacy";
    pub(crate) const FLAGGED: &str = "Flagged by the sender";

    /// How it looks at it.
    pub(crate) const IS: &str = "is";
    pub(crate) const HAS: &str = "has";
    pub(crate) const HAVE: &str = "have";
    pub(crate) const AT_LEAST: &str = "at least";
    pub(crate) const AT_MOST: &str = "at most";
    pub(crate) const BETWEEN: &str = "between";

    pub(crate) const IMPORTANCES: [&str; 3] = ["Important", "Normal", "Not important"];
    /// Actions that a rule made elsewhere can have.
    pub(crate) const IMPORTANCE_NORMAL: &str = "Mark as of normal importance";
    pub(crate) const IMPORTANCE_LOW: &str = "Mark as not important";
    pub(crate) const TO_ME_WAYS: [&str; 5] = [
        "To me",
        "With me in Cc",
        "To me or with me in Cc",
        "Only to me",
        "Not to me",
    ];
    pub(crate) const KINDS: [&str; 11] = [
        "Invitations",
        "Answers to invitations",
        "Automatic replies",
        "Mail forwarded automatically",
        "Mail that came back",
        "Read receipts",
        "Requests for approval",
        "Signed mail",
        "Encrypted mail",
        "Mail with restricted permission",
        "Voicemail",
    ];
    pub(crate) const PRIVACIES: [&str; 4] = ["Normal", "Personal", "Private", "Confidential"];

    /// Under an empty field: what goes in.
    pub(crate) const ADDRESSES: &str = "name@example.com, another@example.com";
    pub(crate) const WORDS: &str = "One or more words, with commas between them";
    pub(crate) const KILOBYTES: &str = "KB";
    pub(crate) const TWO_SIZES: &str = "100 and 5000 KB";
    pub(crate) const CHOOSE_FOLDER: &str = "Choose a folder";
    pub(crate) const CHOOSE_CATEGORY: &str = "Choose a category";
    pub(crate) const CHOOSE_LABEL: &str = "Choose a label";
    /// The rule has no condition.
    pub(crate) const EVERY_MESSAGE: &str = "Without a condition, the rule is for every message.";

    /// What is wrong with a line; after "Write what the subject has, or remove the line."
    pub(crate) const EMPTY_FROM: &str = "Write who it is from, or remove the line.";
    pub(crate) const EMPTY_TO: &str = "Write who it is to, or remove the line.";
    pub(crate) const EMPTY_TEXT: &str = "Write what the text has, or remove the line.";
    pub(crate) const EMPTY_SUBJECT_OR_TEXT: &str =
        "Write what the subject or the text has, or remove the line.";
    pub(crate) const EMPTY_HEADERS: &str = "Write what the headers have, or remove the line.";
    pub(crate) const EMPTY_SIZE: &str = "Write how large it is, or remove the line.";
    pub(crate) const EMPTY_CATEGORY: &str = "Choose a category, or remove the line.";
    pub(crate) const EMPTY_LABEL: &str = "Choose a label, or remove the line.";
    pub(crate) const NO_ADDRESS: &str = "Write a whole address, or choose “has”.";
    pub(crate) const NO_FOLDER: &str = "Choose a folder, or remove the line.";
    pub(crate) const NO_FOLDER_ALONE: &str = "Choose a folder.";
    pub(crate) const SECOND_PLACE: &str =
        "A message goes to one place only. Remove one of the lines.";
    pub(crate) const TOO_LONG: &str =
        "This is longer than 255 characters. Shorten it, or remove the line.";
    pub(crate) const NO_SIZE: &str = "Write a number in KB or MB, like 5000 KB or 5 MB.";
    pub(crate) const OPEN_QUOTES: &str = "Close the quotes, or take them away.";
    pub(crate) const NOBODY: &str =
        "Write a part of a name or of one address, like Green Line or @example.com.";
    pub(crate) const NO_ACTION: &str = "Choose what happens with the message.";

    /// A rule of an account whose server runs none, when this computer can't run it either.
    pub(crate) const NOT_HERE: &str = "This computer can't do this, so the rule can't be saved.";

    pub(crate) const MICROSOFT_CANT: &str = "Microsoft's rules can't do this.";

    /// Something is wrong with a rule at its server or here, beside a folder that is gone and one that was refused.
    pub(crate) const CHANGED_ELSEWHERE: &str =
        "It was changed somewhere else at the same time. This is what it says now.";
    pub(crate) fn taken_differently(server: &str) -> String {
        format!("{server} made something else of it. This is what it says now.")
    }
    pub(crate) const NAMELESS_FOLDER_GONE: &str = "Its folder is gone. Mail stays in the Inbox.";
    /// At Microsoft, which goes on putting mail there. `name` is empty when nobody knows it.
    pub(crate) fn folder_in_bin(name: &str) -> String {
        let folder = if name.is_empty() {
            "Its folder".to_owned()
        } else {
            format!("The folder {name}")
        };
        format!(
            "{folder} is in Deleted Items. New mail still goes there. Choose another folder, or switch the rule off."
        )
    }
    pub(crate) const CHANGE_REFUSED: &str = "The mail server didn't let my-mail change a message.";
    pub(crate) const TEXT_UNREAD: &str =
        "The text of a message couldn't be read, so it stayed where it was.";

    /// What a rule made elsewhere does, after "Made in Outlook · forwards mail."
    pub(crate) const LOCK_DELETES: &str = "deletes mail for good";
    pub(crate) const LOCK_UNKNOWN: &str = "does something my-mail doesn't know";

    pub(crate) const GONE: &str = "That rule isn't there any more.";
    pub(crate) const NOTHING_FITS: &str = "No message in the Inbox fits this rule.";
    pub(crate) const FORBIDDEN: &str =
        "Your company doesn't allow changing rules from other programs.";
    pub(crate) fn failed(reason: &str) -> String {
        format!("Couldn't change the rules. {reason}")
    }
    pub(crate) fn not_got(account: &str) -> String {
        format!("Couldn't get the rules of {account}")
    }
    pub(crate) fn getting(account: &str) -> String {
        format!("Getting the rules of {account}")
    }
    pub(crate) fn unread(count: u32) -> String {
        format!("{} couldn't be read.", super::thousands(count))
    }
    /// The editor of a rule that is there already, and the accounts beside Microsoft's with rules here.
    pub(crate) fn edit_title(account: &str) -> String {
        format!("Rule for {account}")
    }
    pub(crate) const FOOT_MICROSOFT_MIXED: &str = "From top to bottom, for each new message. Rules marked “on this computer” run only while my-mail is running, the others always, at Microsoft.";
    pub(crate) const FOOT_HERE: &str =
        "From top to bottom, for each new message, while my-mail is running on this computer.";
}

/// "Microsoft"; empty for a mail server of its own.
pub(crate) const fn server(at: Option<RulesAt>) -> &'static str {
    match at {
        Some(RulesAt::Microsoft) => "Microsoft",
        Some(RulesAt::Google) => "Google",
        None => "",
    }
}

/// A rule that neither the server nor this computer can run.
pub(crate) fn nowhere(at: Option<RulesAt>) -> String {
    match at {
        None => phrases::NOT_HERE.to_owned(),
        Some(_) => format!(
            "Neither {} nor this computer can do this, so the rule can't be saved.",
            server(at)
        ),
    }
}

fn program(runs: RuleHome) -> &'static str {
    match runs {
        RuleHome::Google => "Gmail",
        RuleHome::Microsoft | RuleHome::Here => "Outlook",
    }
}

/// "18 messages".
pub(crate) fn messages(count: u32) -> String {
    match count {
        1 => "1 message".to_owned(),
        count => format!("{} messages", thousands(count)),
    }
}

/// Whether the rule is shown by what it does, as it has no name of its own.
fn is_nameless(row: &RuleRow) -> bool {
    row.name.is_empty() || row.name == row.sentence
}

/// What a rule is called: its name, else what it does.
pub(crate) fn title(row: &RuleRow) -> &str {
    if is_nameless(row) {
        &row.sentence
    } else {
        &row.name
    }
}

/// The second line of a rule; empty for one without.
pub(crate) fn line(row: &RuleRow, at: Option<RulesAt>) -> String {
    if let Some(lock) = row.lock {
        let does = match lock {
            RuleLock::ReadOnly => None,
            RuleLock::Forwards => Some("forwards mail"),
            RuleLock::DeletesForGood => Some(phrases::LOCK_DELETES),
            RuleLock::Unknown => Some(phrases::LOCK_UNKNOWN),
        };
        let does = does.map_or_else(String::new, |does| format!(" · {does}"));
        return format!(
            "Made in {}{does}. It can be changed only there.",
            program(row.runs)
        );
    }
    let is_apart = at.is_some() && row.runs == RuleHome::Here;
    match (is_nameless(row), is_apart) {
        (true, true) => "On this computer".to_owned(),
        (true, false) => String::new(),
        (false, true) => format!("{} · on this computer", row.sentence),
        (false, false) => row.sentence.clone(),
    }
}

/// What is wrong with a rule, under it. `is_here` says of a folder whether it is there and not in the bin.
pub(crate) fn problem(row: &RuleRow, is_here: impl Fn(my_mail_core::FolderId) -> bool) -> String {
    let missing = || {
        let folders: Vec<&RuleFolder> = row.rule.folders().collect();
        let gone = folders
            .iter()
            .find(|folder| !folder.id.is_some_and(&is_here))
            .or(folders.first());
        gone.map_or("", |folder| folder.name.as_str())
    };
    match row.problem {
        // The bar over the list says it, with what can be done.
        None | Some(RuleProblem::Refused) => String::new(),
        Some(RuleProblem::FolderInBin) => phrases::folder_in_bin(missing()),
        Some(RuleProblem::FolderGone) => match missing() {
            "" => phrases::NAMELESS_FOLDER_GONE.to_owned(),
            name => format!("The folder {name} is gone. Mail stays in the Inbox."),
        },
        Some(RuleProblem::ChangedElsewhere) => phrases::CHANGED_ELSEWHERE.to_owned(),
        Some(RuleProblem::TakenDifferently) => phrases::taken_differently(match row.runs {
            RuleHome::Google => "Google",
            RuleHome::Microsoft | RuleHome::Here => "Microsoft",
        }),
        Some(RuleProblem::ChangeRefused) => phrases::CHANGE_REFUSED.to_owned(),
        Some(RuleProblem::TextUnread) => phrases::TEXT_UNREAD.to_owned(),
    }
}

/// "Google didn't take the rule Rowing."
pub(crate) fn refused(row: &RuleRow, at: Option<RulesAt>) -> String {
    format!("{} didn't take the rule {}.", server(at), title(row))
}

/// "Travel, rule 1 of 5, from Green Line Travel, move to Travel, on".
pub(crate) fn spoken(
    row: &RuleRow,
    place: usize,
    count: usize,
    line: &str,
    problem: &str,
) -> String {
    let place = format!("rule {} of {count}", place + 1);
    let mut parts = vec![title(row).to_owned(), place];
    parts.extend(
        line.trim_end_matches('.')
            .split(" · ")
            .filter(|part| !part.is_empty())
            .map(small),
    );
    if !problem.is_empty() {
        parts.push(small(problem.trim_end_matches('.')));
    }
    parts.push(if row.is_on { "on" } else { "off" }.to_owned());
    parts.join(", ")
}

/// With a small first letter, as in the middle of a sentence.
fn small(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(char::to_lowercase);
    first.into_iter().flatten().chain(letters).collect()
}

/// "Travel is now second of 5".
pub(crate) fn moved(name: &str, place: usize, count: usize) -> String {
    const PLACES: [&str; 10] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth",
    ];
    let place = PLACES
        .get(place)
        .map_or_else(|| format!("number {}", place + 1), |&word| word.to_owned());
    format!("{name} is now {place} of {count}")
}

/// What stands under the list: where and when the rules run.
pub(crate) fn foot(page: &RulesPage) -> &'static str {
    let here = page
        .rules
        .iter()
        .filter(|row| row.runs == RuleHome::Here)
        .count();
    match page.server {
        None => phrases::FOOT_HERE,
        Some(RulesAt::Microsoft) if here > 0 => phrases::FOOT_MICROSOFT_MIXED,
        Some(RulesAt::Microsoft) => {
            "From top to bottom, for each new message. These run at Microsoft, also when your computer is off."
        }
        Some(RulesAt::Google) if here == 0 => {
            "For each new message. These run at Google, also when your computer is off."
        }
        Some(RulesAt::Google) if here == page.rules.len() => {
            "For each new message, while my-mail is running on this computer."
        }
        Some(RulesAt::Google) => {
            "For each new message. Rules marked “on this computer” run only while my-mail is running, the others always, at Google."
        }
    }
}

/// Under that, while a rule of Google's is off.
pub(crate) fn off_note(page: &RulesPage) -> &'static str {
    let is_off = |row: &RuleRow| row.runs == RuleHome::Google && !row.is_on;
    if page.rules.iter().any(is_off) {
        "Rules that are off are only on this computer. Switched on, they are made at Google again."
    } else {
        ""
    }
}

// ----- Toasts -----

/// "18 messages moved to Travel"; "Sorted 18 messages" for whatever else was done.
fn did(count: u32, rule: &Rule<RuleFolder>) -> String {
    let place = rule.actions.iter().find(|action| action.takes_away());
    match place {
        Some(RuleAction::MoveTo(folder)) => {
            format!("{} moved to {}", messages(count), folder.name.as_str())
        }
        _ => format!("Sorted {}", messages(count)),
    }
}

fn with_unread(mut text: String, unread: u32) -> String {
    if unread > 0 {
        if !text.ends_with('.') {
            text.push('.');
        }
        text.push(' ');
        text.push_str(&phrases::unread(unread));
    }
    text
}

/// "Rule made. 18 messages moved to Travel".
pub(crate) fn made(rule: &Rule<RuleFolder>, count: u32, unread: u32) -> String {
    with_unread(
        match count {
            0 => "Rule made.".to_owned(),
            count => format!("Rule made. {}", did(count, rule)),
        },
        unread,
    )
}

/// "Sorted 1,238 messages."
pub(crate) fn sorted(count: u32, unread: u32) -> String {
    with_unread(
        match count {
            0 => phrases::NOTHING_FITS.to_owned(),
            count => format!("Sorted {}", messages(count)),
        },
        unread,
    )
}

/// "Sorting 1,240 messages… 38%".
pub(crate) fn sorting(count: u32, percent: u8) -> String {
    format!("Sorting {}… {percent}%", messages(count))
}

// ----- The editor -----

/// Where it will run, as it stands.
pub(crate) const fn runs(home: Option<RuleHome>) -> &'static str {
    match home {
        None => "",
        Some(RuleHome::Microsoft) => "Runs at Microsoft, also when your computer is off.",
        Some(RuleHome::Google) => "Runs at Google, also when your computer is off.",
        Some(RuleHome::Here) => "Runs on this computer, while my-mail is running.",
    }
}

const SO_HERE: &str = "So this one runs on this computer, while my-mail is running.";

/// Why it runs here and not at the server.
pub(crate) fn obstacle(
    at: RulesAt,
    obstacle: &RuleObstacle,
    rule: &Rule<RuleFolder>,
) -> &'static str {
    if at == RulesAt::Microsoft {
        return phrases::MICROSOFT_CANT;
    }
    let test = |line: RuleLine| match line {
        RuleLine::Test(at) => rule.tests.get(at),
        RuleLine::Exception(at) => rule.exceptions.get(at),
        RuleLine::Action(_) => None,
    };
    match obstacle {
        RuleObstacle::OneLabel(_) => "Google can give only one label in a rule.",
        RuleObstacle::NoSuchTest(line) => match test(*line) {
            Some(RuleTest::TextHas(_)) => "Google can't look only in the text of a message.",
            Some(RuleTest::InCategory(_)) => "Google's rules don't know categories.",
            Some(RuleTest::OfImportance(_)) => {
                "Google's rules don't know how important a message is."
            }
            Some(RuleTest::OfKind(_)) => "Google's rules don't know kinds of mail.",
            Some(RuleTest::ToMe(RuleToMe::Only)) => {
                "Google's rules can't tell whether a message is only to you."
            }
            _ => "Google's rules can't do this.",
        },
        _ => "Google's rules can't do this.",
    }
}

/// The notice about it, and its button.
pub(crate) fn runs_here(
    at: RulesAt,
    why: &RuleObstacle,
    rule: &Rule<RuleFolder>,
) -> (String, &'static str) {
    let button = match (why, line_of(why)) {
        (RuleObstacle::OneLabel(_), Some(_)) => "Take one label away",
        (_, Some(_)) => "Remove this line",
        (_, None) => "",
    };
    (format!("{} {SO_HERE}", obstacle(at, why, rule)), button)
}

/// The line that is in the way: the last of several.
pub(crate) fn line_of(obstacle: &RuleObstacle) -> Option<RuleLine> {
    match obstacle {
        RuleObstacle::OneOfDifferentFields(lines)
        | RuleObstacle::FieldTwice(lines)
        | RuleObstacle::OneLabel(lines) => lines.last().copied(),
        RuleObstacle::NoSuchTest(line)
        | RuleObstacle::NoSuchAction(line)
        | RuleObstacle::SecondOfItsKind(line)
        | RuleObstacle::TooLong(line)
        | RuleObstacle::FolderGone(line) => Some(*line),
        // About the whole rule: too long together, no order there, every message, nothing to do.
        _ => None,
    }
}

/// Why what was typed in a line can't be taken.
pub(crate) const fn unclear(why: Unclear) -> &'static str {
    match why {
        Unclear::NoAddress => phrases::NO_ADDRESS,
        Unclear::Size => phrases::NO_SIZE,
        Unclear::Quotes => phrases::OPEN_QUOTES,
        Unclear::Nobody => phrases::NOBODY,
    }
}

/// What is wrong with a line of the editor.
pub(crate) fn mistake(
    mistake: RuleMistake,
    rule: &Rule<RuleFolder>,
    has_labels: bool,
) -> &'static str {
    let of_category = if has_labels {
        phrases::EMPTY_LABEL
    } else {
        phrases::EMPTY_CATEGORY
    };
    let test = |line| match line {
        RuleLine::Test(at) => rule.tests.get(at),
        RuleLine::Exception(at) => rule.exceptions.get(at),
        RuleLine::Action(_) => None,
    };
    match mistake {
        RuleMistake::TooLong(_) => phrases::TOO_LONG,
        RuleMistake::CannotMatch(line) => match test(line) {
            Some(RuleTest::Size { .. }) => phrases::NO_SIZE,
            Some(RuleTest::From(_) | RuleTest::SentTo(_)) => phrases::NO_ADDRESS,
            _ => phrases::NOBODY,
        },
        RuleMistake::Empty(RuleLine::Action(_)) => of_category,
        RuleMistake::Empty(line) => match test(line) {
            Some(RuleTest::From(_) | RuleTest::FromHas(_)) => phrases::EMPTY_FROM,
            Some(RuleTest::SentTo(_) | RuleTest::SentToHas(_)) => phrases::EMPTY_TO,
            Some(RuleTest::TextHas(_)) => phrases::EMPTY_TEXT,
            Some(RuleTest::SubjectOrTextHas(_)) => phrases::EMPTY_SUBJECT_OR_TEXT,
            Some(RuleTest::HeadersHave(_)) => phrases::EMPTY_HEADERS,
            Some(RuleTest::Size { .. }) => phrases::EMPTY_SIZE,
            Some(RuleTest::InCategory(_)) => of_category,
            _ => "Write what the subject has, or remove the line.",
        },
        RuleMistake::NoFolder(_) => phrases::NO_FOLDER,
        RuleMistake::SecondPlace(_) => phrases::SECOND_PLACE,
        RuleMistake::NoAction => phrases::NO_ACTION,
        _ => "",
    }
}

/// "Also for the 18 messages already in the Inbox"; before they are counted, without a number.
pub(crate) fn also(count: Option<u32>) -> String {
    match count {
        None => "Also for the messages already in the Inbox".to_owned(),
        Some(count) => format!("Also for the {} already in the Inbox", messages(count)),
    }
}

/// "And the 18 already here".
pub(crate) fn already_here(count: Option<u32>) -> String {
    count.map_or_else(
        || "And those already here".to_owned(),
        |count| format!("And the {} already here", thousands(count)),
    )
}

/// "Fitting now: 18 in the Inbox".
pub(crate) fn fitting(count: u32) -> String {
    format!("Fitting now: {} in the Inbox", thousands(count))
}

/// "and 14 more".
pub(crate) fn more(count: u32) -> String {
    match count {
        0 => String::new(),
        count => format!("and {} more", thousands(count)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use my_mail_core::{FolderId, FolderName, RuleId, RulesState};

    use super::*;
    use crate::bridge::mail_data::tests::account;

    pub(crate) fn folder(id: i64, name: &str) -> RuleFolder {
        RuleFolder {
            id: FolderId::from_raw(id),
            server: None,
            name: FolderName::new(name),
        }
    }

    pub(crate) fn rule(name: &str, actions: Vec<RuleAction<RuleFolder>>) -> Rule<RuleFolder> {
        Rule {
            name: name.to_owned(),
            tests: vec![RuleTest::SubjectHas(vec!["booking".to_owned()])],
            one_is_enough: false,
            exceptions: Vec::new(),
            actions,
            stops: false,
        }
    }

    pub(crate) fn row(id: i64, name: &str, runs: RuleHome) -> RuleRow {
        RuleRow {
            id: RuleId::from_raw(id).unwrap(),
            name: name.to_owned(),
            sentence: "From Green Line Travel · move to Travel".to_owned(),
            runs,
            is_on: true,
            can_switch: true,
            can_delete: true,
            can_run_now: true,
            lock: None,
            problem: None,
            is_waiting: false,
            version: 1,
            rule: rule(name, vec![RuleAction::MoveTo(folder(3, "Travel"))]),
        }
    }

    pub(crate) fn page(server: Option<RulesAt>, rules: Vec<RuleRow>) -> RulesPage {
        RulesPage {
            account: account(my_mail_core::AccountKind::Personal, "a@example.com").id,
            server,
            state: RulesState::Ready,
            rules,
            is_offline: false,
            is_forbidden: false,
        }
    }

    #[test]
    fn a_rule_says_what_it_does_and_where() {
        let mut one = row(1, "Travel", RuleHome::Microsoft);
        let at = Some(RulesAt::Microsoft);
        assert_eq!(title(&one), "Travel");
        assert_eq!(line(&one, at), "From Green Line Travel · move to Travel");
        assert_eq!(
            spoken(&one, 0, 5, &line(&one, at), ""),
            "Travel, rule 1 of 5, from Green Line Travel, move to Travel, on"
        );
        one.runs = RuleHome::Here;
        assert_eq!(
            line(&one, at),
            "From Green Line Travel · move to Travel · on this computer"
        );
        assert_eq!(line(&one, None), "From Green Line Travel · move to Travel");
        // Without a name the sentence stands in its place.
        one.name.clear();
        assert_eq!(title(&one), "From Green Line Travel · move to Travel");
        assert_eq!(line(&one, Some(RulesAt::Google)), "On this computer");
        assert_eq!(line(&one, None), "");
        one.name = one.sentence.clone();
        assert_eq!(line(&one, None), "", "not the same twice");
    }

    #[test]
    fn a_rule_made_elsewhere_says_so() {
        let mut one = row(1, "Boss", RuleHome::Microsoft);
        for (lock, words) in [
            (
                RuleLock::Forwards,
                "Made in Outlook · forwards mail. It can be changed only there.",
            ),
            (
                RuleLock::ReadOnly,
                "Made in Outlook. It can be changed only there.",
            ),
            (
                RuleLock::DeletesForGood,
                "Made in Outlook · deletes mail for good. It can be changed only there.",
            ),
            (
                RuleLock::Unknown,
                "Made in Outlook · does something my-mail doesn't know. It can be changed only there.",
            ),
        ] {
            one.lock = Some(lock);
            assert_eq!(line(&one, Some(RulesAt::Microsoft)), words);
        }
        one.runs = RuleHome::Google;
        one.is_on = false;
        let words = line(&one, Some(RulesAt::Google));
        assert!(words.starts_with("Made in Gmail · "));
        assert!(spoken(&one, 1, 2, &words, "").starts_with("Boss, rule 2 of 2, made in Gmail, "));
        assert!(spoken(&one, 1, 2, &words, "").ends_with(", off"));
    }

    #[test]
    fn what_is_wrong_is_said_at_the_rule() {
        let mut one = row(1, "News", RuleHome::Microsoft);
        one.rule.actions = vec![
            RuleAction::CopyTo(folder(3, "Travel")),
            RuleAction::MoveTo(folder(4, "Newsletters")),
        ];
        let here = |id| Some(id) == FolderId::from_raw(3);
        assert_eq!(problem(&one, here), "");
        one.problem = Some(RuleProblem::FolderGone);
        let words = problem(&one, here);
        assert_eq!(
            words,
            "The folder Newsletters is gone. Mail stays in the Inbox."
        );
        assert!(spoken(&one, 0, 1, "", &words).contains(", the folder Newsletters is gone. Mail"));
        one.rule.actions.clear();
        assert_eq!(
            problem(&one, here),
            "Its folder is gone. Mail stays in the Inbox."
        );
        one.problem = Some(RuleProblem::Refused);
        assert_eq!(problem(&one, here), "", "the bar says it");
        assert_eq!(
            refused(&row(2, "Rowing", RuleHome::Google), Some(RulesAt::Google)),
            "Google didn't take the rule Rowing."
        );
        for other in [
            RuleProblem::ChangedElsewhere,
            RuleProblem::TakenDifferently,
            RuleProblem::ChangeRefused,
            RuleProblem::TextUnread,
        ] {
            one.problem = Some(other);
            assert!(!problem(&one, here).is_empty(), "{other:?}");
        }
        one.problem = Some(RuleProblem::FolderInBin);
        assert_eq!(
            problem(&one, here),
            "Its folder is in Deleted Items. New mail still goes there. Choose another folder, or switch the rule off."
        );
        one.rule.actions = vec![
            RuleAction::CopyTo(folder(3, "Travel")),
            RuleAction::MoveTo(folder(4, "Newsletters")),
        ];
        assert_eq!(
            problem(&one, here),
            "The folder Newsletters is in Deleted Items. New mail still goes there. Choose another folder, or switch the rule off."
        );
        one.runs = RuleHome::Google;
        one.problem = Some(RuleProblem::TakenDifferently);
        assert!(problem(&one, here).starts_with("Google"));
    }

    #[test]
    fn under_the_list_stands_when_the_rules_run() {
        use RuleHome::{Google, Here, Microsoft};
        let text = |server, homes: &[RuleHome]| {
            foot(&page(
                server,
                homes.iter().map(|home| row(1, "A", *home)).collect(),
            ))
        };
        let microsoft = Some(RulesAt::Microsoft);
        let google = Some(RulesAt::Google);
        assert_eq!(
            text(microsoft, &[Microsoft]),
            "From top to bottom, for each new message. These run at Microsoft, also when your computer is off."
        );
        assert!(text(microsoft, &[Microsoft, Here]).contains("at Microsoft."));
        assert_eq!(
            text(google, &[Google]),
            "For each new message. These run at Google, also when your computer is off."
        );
        assert!(text(google, &[Google, Here]).contains("marked “on this computer”"));
        assert_eq!(
            text(google, &[Here]),
            "For each new message, while my-mail is running on this computer."
        );
        assert!(text(None, &[Here]).starts_with("From top to bottom"));
        let mut off = page(google, vec![row(1, "A", Google)]);
        assert_eq!(off_note(&off), "");
        off.rules[0].is_on = false;
        assert!(off_note(&off).starts_with("Rules that are off"));
        off.rules[0].runs = Here;
        assert_eq!(off_note(&off), "", "it is here anyway");
    }

    #[test]
    fn the_toasts_are_the_designs() {
        let travel = rule("Travel", vec![RuleAction::MoveTo(folder(3, "Travel"))]);
        assert_eq!(
            made(&travel, 18, 0),
            "Rule made. 18 messages moved to Travel"
        );
        assert_eq!(made(&travel, 1, 0), "Rule made. 1 message moved to Travel");
        assert_eq!(made(&travel, 0, 0), "Rule made.");
        assert_eq!(made(&travel, 0, 2), "Rule made. 2 couldn't be read.");
        assert_eq!(sorting(1240, 38), "Sorting 1,240 messages… 38%");
        assert_eq!(sorted(1238, 0), "Sorted 1,238 messages");
        assert_eq!(
            sorted(1238, 2),
            "Sorted 1,238 messages. 2 couldn't be read."
        );
        assert_eq!(sorted(0, 0), phrases::NOTHING_FITS);
        for action in [
            RuleAction::CopyTo(folder(3, "Travel")),
            RuleAction::Delete,
            RuleAction::MarkRead,
            RuleAction::Flag,
            RuleAction::Categorise(vec!["A".to_owned()]),
        ] {
            let rule = rule("A", vec![action]);
            assert_eq!(made(&rule, 2, 0), "Rule made. Sorted 2 messages");
        }
        // Where they went says more than what else was done.
        let both = rule(
            "A",
            vec![
                RuleAction::MarkRead,
                RuleAction::MoveTo(folder(3, "Travel")),
            ],
        );
        assert_eq!(did(2, &both), "2 messages moved to Travel");
    }

    #[test]
    fn places_are_said_in_words() {
        assert_eq!(moved("Travel", 1, 5), "Travel is now second of 5");
        assert_eq!(moved("Travel", 11, 12), "Travel is now number 12 of 12");
    }

    #[test]
    fn google_says_what_it_cannot_do() {
        let words = |test: RuleTest| {
            let mut one = rule("A", vec![RuleAction::MarkRead]);
            one.tests = vec![test.clone()];
            one.exceptions = vec![test];
            let why = RuleObstacle::NoSuchTest(RuleLine::Test(0));
            let same = RuleObstacle::NoSuchTest(RuleLine::Exception(0));
            let text = runs_here(RulesAt::Google, &why, &one);
            assert_eq!(text, runs_here(RulesAt::Google, &same, &one));
            text
        };
        let one = || vec!["x".to_owned()];
        assert_eq!(
            words(RuleTest::TextHas(one())),
            (
                "Google can't look only in the text of a message. So this one runs on this computer, while my-mail is running.".to_owned(),
                "Remove this line"
            )
        );
        let starts = |test, start: &str| assert!(words(test).0.starts_with(start), "{start}");
        starts(
            RuleTest::InCategory(one()),
            "Google's rules don't know categories.",
        );
        starts(
            RuleTest::OfImportance(my_mail_core::Importance::High),
            "Google's rules don't know how important a message is.",
        );
        starts(
            RuleTest::OfKind(my_mail_core::RuleMailKind::Signed),
            "Google's rules don't know kinds of mail.",
        );
        starts(
            RuleTest::ToMe(RuleToMe::Only),
            "Google's rules can't tell whether a message is only to you.",
        );
        starts(
            RuleTest::HeadersHave(one()),
            "Google's rules can't do this.",
        );
        let labels = RuleObstacle::OneLabel(vec![RuleLine::Action(0), RuleLine::Action(1)]);
        let labelled = rule("A", vec![]);
        assert_eq!(
            runs_here(RulesAt::Google, &labels, &labelled),
            (
                "Google can give only one label in a rule. So this one runs on this computer, while my-mail is running.".to_owned(),
                "Take one label away"
            )
        );
        assert_eq!(line_of(&labels), Some(RuleLine::Action(1)));
        assert_eq!(
            runs_here(RulesAt::Google, &RuleObstacle::AllTooLong, &labelled).1,
            "",
            "no single line is in the way"
        );
        let flag = RuleObstacle::NoSuchAction(RuleLine::Action(0));
        assert!(
            runs_here(RulesAt::Microsoft, &flag, &labelled)
                .0
                .starts_with(phrases::MICROSOFT_CANT)
        );
    }

    #[test]
    fn a_rule_nobody_can_run_says_so() {
        assert_eq!(
            nowhere(Some(RulesAt::Google)),
            "Neither Google nor this computer can do this, so the rule can't be saved."
        );
        assert!(nowhere(Some(RulesAt::Microsoft)).starts_with("Neither Microsoft nor"));
        assert_eq!(nowhere(None), phrases::NOT_HERE);
    }

    #[test]
    fn numbers_stand_where_they_are_known() {
        assert_eq!(also(None), "Also for the messages already in the Inbox");
        assert_eq!(
            also(Some(18)),
            "Also for the 18 messages already in the Inbox"
        );
        assert_eq!(already_here(Some(18)), "And the 18 already here");
        assert_eq!(already_here(None), "And those already here");
        assert_eq!(fitting(18), "Fitting now: 18 in the Inbox");
        assert_eq!(
            (more(14), more(0)),
            ("and 14 more".to_owned(), String::new())
        );
    }
}
