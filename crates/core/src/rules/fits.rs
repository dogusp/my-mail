//! Which rules of this computer fit a message, and what comes of several: pure.
//!
//! What cannot be told is neither a yes nor a no: when nobody can say whether a rule fits, nothing is done from there on, as that rule might have
//! kept the message from those after it.

use my_mail_model::{
    MeetingMessage, Rule, RuleAction, RuleFolder, RuleMailKind, RulePerson, RuleTest, RuleToMe,
    rule_address, rule_address_read, rule_text,
};
use my_mail_store::RuleMail;

/// The text of a message, as far as it is known.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Text {
    /// Nobody asked for it.
    NotAsked,
    /// As rules compare it; `false`: there is more of it than was looked at.
    Is(String, bool),
    /// It could not be had.
    Unreadable,
}

/// A message as it is looked at, its words as rules compare them.
pub(super) struct Seen<'a> {
    mail: &'a RuleMail,
    from: Named,
    /// To and Cc.
    to: Vec<Named>,
    subject: String,
    categories: Vec<String>,
    text: Text,
}

/// Somebody a message names.
#[derive(Debug, Default)]
struct Named {
    name: String,
    /// The address as it is sent, and as it is read.
    address: String,
    read: String,
    /// What says whose it is.
    key: String,
}

impl Named {
    fn new(one: &my_mail_model::Mailbox) -> Self {
        Self {
            name: rule_text(one.name.as_str()),
            address: rule_address(one.address.as_str()),
            read: rule_address_read(one.address.as_str()),
            key: one.address.key(),
        }
    }

    fn has(&self, words: &[String]) -> bool {
        // "@münchen.example" stands in the address as it is read, and as it is sent, whichever way the word was written.
        let sent = |word: &String| word.contains('@') && self.address.contains(&rule_address(word));
        [&self.name, &self.address, &self.read]
            .into_iter()
            .any(|text| has(text, words))
            || words.iter().any(sent)
    }

    fn is_one_of(&self, people: &[RulePerson]) -> bool {
        !self.key.is_empty() && people.iter().any(|one| one.key() == self.key)
    }
}

/// Whether something holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Yes,
    No,
    /// Only the text could say.
    AskText,
    /// Nothing here can say.
    Unknown,
}

impl From<bool> for Holds {
    fn from(holds: bool) -> Self {
        if holds { Self::Yes } else { Self::No }
    }
}

/// Whether this computer can tell what `test` asks.
pub(super) fn can_tell(test: &RuleTest) -> bool {
    match test {
        // A message says who somebody is with their address on the internet.
        RuleTest::From(people) | RuleTest::SentTo(people) => {
            !people.iter().any(RulePerson::has_exchange_address)
        }
        RuleTest::FromHas(_)
        | RuleTest::SentToHas(_)
        | RuleTest::SubjectHas(_)
        | RuleTest::TextHas(_)
        | RuleTest::SubjectOrTextHas(_)
        | RuleTest::InCategory(_)
        | RuleTest::WithFiles
        | RuleTest::OfImportance(_)
        | RuleTest::ToMe(_)
        | RuleTest::Size { .. } => true,
        RuleTest::OfKind(kind) => matches!(
            kind,
            RuleMailKind::MeetingRequest | RuleMailKind::MeetingResponse
        ),
        RuleTest::HeadersHave(_) | RuleTest::OfPrivacy(_) | RuleTest::FlaggedFor(_) => false,
    }
}

impl<'a> Seen<'a> {
    pub(super) fn new(mail: &'a RuleMail, text: Text) -> Self {
        Self {
            mail,
            from: mail.from.as_ref().map(Named::new).unwrap_or_default(),
            to: mail.to.iter().chain(&mail.cc).map(Named::new).collect(),
            subject: rule_text(mail.subject.as_str()),
            categories: mail
                .categories
                .iter()
                .map(|name| rule_text(name.as_str()))
                .collect(),
            text,
        }
    }

    fn text_has(&self, words: &[String]) -> Holds {
        match &self.text {
            Text::NotAsked => Holds::AskText,
            Text::Is(text, is_whole) if *is_whole || has(text, words) => has(text, words).into(),
            Text::Is(..) | Text::Unreadable => Holds::Unknown,
        }
    }

    /// `mine`: the user's addresses, by what they are compared by ([`address_key`](my_mail_model::address_key)).
    fn holds(&self, test: &RuleTest, mine: &[String]) -> Holds {
        let or_unknown = |people: &[RulePerson], is_there: bool| {
            if !is_there && people.iter().any(RulePerson::has_exchange_address) {
                Holds::Unknown
            } else {
                is_there.into()
            }
        };
        match test {
            RuleTest::From(people) => or_unknown(people, self.from.is_one_of(people)),
            RuleTest::FromHas(words) => self.from.has(words).into(),
            RuleTest::SentTo(people) => {
                or_unknown(people, self.to.iter().any(|one| one.is_one_of(people)))
            }
            RuleTest::SentToHas(words) => self.to.iter().any(|one| one.has(words)).into(),
            RuleTest::SubjectHas(words) => has(&self.subject, words).into(),
            RuleTest::TextHas(words) => self.text_has(words),
            RuleTest::SubjectOrTextHas(words) => {
                if has(&self.subject, words) {
                    Holds::Yes
                } else {
                    self.text_has(words)
                }
            }
            RuleTest::InCategory(names) => {
                let is_in = |name: &String| self.categories.contains(&rule_text(name));
                names.iter().any(is_in).into()
            }
            RuleTest::WithFiles => self.mail.has_files.into(),
            RuleTest::OfImportance(importance) => (self.mail.importance == *importance).into(),
            RuleTest::ToMe(how) => self.to_me(*how, mine).into(),
            RuleTest::OfKind(RuleMailKind::MeetingRequest) => {
                (self.mail.meeting == Some(MeetingMessage::Request)).into()
            }
            RuleTest::OfKind(RuleMailKind::MeetingResponse) => {
                (self.mail.meeting == Some(MeetingMessage::Response)).into()
            }
            RuleTest::Size { least, most } => self.mail.size.map_or(Holds::Unknown, |size| {
                let limit = |kilobytes: u32| u64::from(kilobytes) * 1024;
                let is_large = least.is_none_or(|least| size >= limit(least));
                (is_large && most.is_none_or(|most| size <= limit(most))).into()
            }),
            RuleTest::OfKind(_)
            | RuleTest::HeadersHave(_)
            | RuleTest::OfPrivacy(_)
            | RuleTest::FlaggedFor(_) => Holds::Unknown,
        }
    }

    fn to_me(&self, how: RuleToMe, mine: &[String]) -> bool {
        let is_me = |one: &my_mail_model::Mailbox| mine.contains(&one.address.key());
        let to = self.mail.to.iter().any(is_me);
        let cc = self.mail.cc.iter().any(is_me);
        match how {
            RuleToMe::To => to,
            RuleToMe::Cc => cc,
            RuleToMe::ToOrCc => to || cc,
            RuleToMe::Only => to && self.mail.cc.is_empty() && self.mail.to.iter().all(is_me),
            RuleToMe::Not => !(to || cc),
        }
    }
}

fn has(text: &str, words: &[String]) -> bool {
    words
        .iter()
        .map(|word| rule_text(word))
        .any(|word| !word.is_empty() && text.contains(&word))
}

/// Whether a rule fits a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    Yes,
    No,
    /// Its text has to be read first.
    AskText,
    /// Nobody can tell.
    Unknown,
}

pub(super) fn fits(rule: &Rule<RuleFolder>, seen: &Seen<'_>, mine: &[String]) -> Fit {
    let all = |tests: &[RuleTest]| -> Vec<Holds> {
        tests.iter().map(|test| seen.holds(test, mine)).collect()
    };
    let tests = all(&rule.tests);
    let is_met = if tests.is_empty() {
        Fit::Yes
    } else if rule.one_is_enough {
        if tests.contains(&Holds::Yes) {
            Fit::Yes
        } else if tests.contains(&Holds::AskText) {
            Fit::AskText
        } else if tests.contains(&Holds::Unknown) {
            Fit::Unknown
        } else {
            Fit::No
        }
    } else if tests.contains(&Holds::No) {
        Fit::No
    } else if tests.contains(&Holds::AskText) {
        Fit::AskText
    } else if tests.contains(&Holds::Unknown) {
        Fit::Unknown
    } else {
        Fit::Yes
    };
    if is_met == Fit::No {
        return Fit::No;
    }
    let exceptions = all(&rule.exceptions);
    if exceptions.contains(&Holds::Yes) {
        Fit::No
    } else if is_met == Fit::AskText || exceptions.contains(&Holds::AskText) {
        Fit::AskText
    } else if exceptions.contains(&Holds::Unknown) {
        Fit::Unknown
    } else {
        is_met
    }
}

/// What the rules do with one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Course {
    /// Its text has to be read first.
    AskText,
    /// What is done.
    Does {
        /// These rules, by their places in the list; `true`: with the action that takes it out of the Inbox.
        rules: Vec<(usize, bool)>,
        /// The rule of which nobody can tell whether it fits: nothing after it was looked at.
        unsure: Option<usize>,
    },
}

/// A rule as it is gone through.
#[derive(Debug, Clone, Copy)]
pub(super) struct Turn<'a> {
    pub(super) rule: &'a Rule<RuleFolder>,
    /// Mail from before this is not its business.
    pub(super) since: my_mail_model::Timestamp,
    /// It can do nothing, as its folder is gone: mail that fits it stays in the Inbox.
    pub(super) is_broken: bool,
}

/// Goes through `rules` from top to bottom. The first one that moves or deletes a message settles where it goes; those after it still flag,
/// categorise or mark it, until one of them ends it.
pub(super) fn course(rules: &[Turn<'_>], seen: &Seen<'_>, mine: &[String]) -> Course {
    let mut does = Vec::new();
    // Where it goes is settled.
    let mut is_away = false;
    for (at, turn) in rules.iter().enumerate() {
        let rule = turn.rule;
        if seen.mail.received_at < turn.since {
            continue;
        }
        match fits(rule, seen, mine) {
            Fit::No => continue,
            Fit::AskText => return Course::AskText,
            Fit::Unknown => {
                return Course::Does {
                    rules: does,
                    unsure: Some(at),
                };
            }
            Fit::Yes => {}
        }
        if turn.is_broken {
            is_away = true;
            if rule.stops {
                break;
            }
            continue;
        }
        let takes_away = rule.actions.iter().any(RuleAction::takes_away);
        let has_more = rule.actions.iter().any(|action| !action.takes_away());
        if has_more || !is_away {
            does.push((at, takes_away && !is_away));
        }
        is_away |= takes_away;
        if rule.stops {
            break;
        }
    }
    Course::Does {
        rules: does,
        unsure: None,
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{
        CategoryName, ClaimedAddress, DisplayName, FlagStatus, FolderId, FolderName, Importance,
        Mailbox, MessageId, RulePrivacy, Subject, Timestamp,
    };

    use proptest::prelude::*;

    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn box_of(name: &str, address: &str) -> Mailbox {
        Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
        }
    }

    fn mail() -> RuleMail {
        RuleMail {
            id: MessageId::from_raw(1).unwrap(),
            server_id: "m".parse().unwrap(),
            tries: 0,
            from: Some(box_of("Green Line Travel", "Green@Example.com")),
            sender: None,
            to: vec![box_of("Me", "me@example.com")],
            cc: vec![box_of("Bob", "bob@example.com")],
            subject: Subject::new("Your  BOOKING İstanbul"),
            received_at: at(100),
            has_files: true,
            importance: Importance::High,
            categories: vec![CategoryName::new("Trips").unwrap()],
            size: Some(2048),
            meeting: None,
            is_read: false,
            flag: FlagStatus::NotFlagged,
            text_revision: 0,
            is_in_inbox: true,
        }
    }

    fn words(word: &str) -> Vec<String> {
        vec![word.to_owned()]
    }

    fn person(address: &str) -> Vec<RulePerson> {
        vec![RulePerson {
            name: "Anybody".to_owned(),
            address: address.to_owned(),
        }]
    }

    fn rule(tests: Vec<RuleTest>) -> Rule<RuleFolder> {
        Rule {
            name: String::new(),
            tests,
            one_is_enough: false,
            exceptions: Vec::new(),
            actions: vec![RuleAction::Flag],
            stops: false,
        }
    }

    fn mine() -> Vec<String> {
        words("me@example.com")
    }

    fn holds(test: &RuleTest) -> Holds {
        let mail = mail();
        Seen::new(&mail, Text::Is(rule_text("Gate 12"), true)).holds(test, &mine())
    }

    #[test]
    fn each_condition_is_told() {
        use RuleTest as T;
        let yes = [
            T::From(person("GREEN@example.com")),
            T::FromHas(words("line")),
            T::FromHas(words("@example.com")),
            T::SentTo(person("bob@example.com")),
            T::SentToHas(words("bob")),
            T::SubjectHas(words("your booking istanbul")),
            T::TextHas(words("GATE")),
            T::SubjectOrTextHas(words("gate")),
            T::SubjectOrTextHas(words("booking")),
            T::InCategory(words("trips")),
            T::WithFiles,
            T::OfImportance(Importance::High),
            T::ToMe(RuleToMe::To),
            T::ToMe(RuleToMe::ToOrCc),
            T::Size {
                least: Some(2),
                most: Some(2),
            },
        ];
        for test in &yes {
            assert_eq!(holds(test), Holds::Yes, "{test:?}");
            assert!(can_tell(test));
        }
        let no = [
            T::From(person("example.com")),
            T::FromHas(words("blue")),
            T::SentTo(person("green@example.com")),
            T::SentToHas(words("green")),
            T::SubjectHas(words("gate")),
            T::SubjectHas(words(" ")),
            T::TextHas(words("booking")),
            T::InCategory(words("trip")),
            T::OfImportance(Importance::Low),
            T::ToMe(RuleToMe::Cc),
            T::ToMe(RuleToMe::Only),
            T::ToMe(RuleToMe::Not),
            T::OfKind(RuleMailKind::MeetingRequest),
            T::OfKind(RuleMailKind::MeetingResponse),
            T::Size {
                least: Some(3),
                most: None,
            },
            T::Size {
                least: None,
                most: Some(1),
            },
        ];
        for test in &no {
            assert_eq!(holds(test), Holds::No, "{test:?}");
            assert!(can_tell(test));
        }
        for test in [
            T::HeadersHave(words("x")),
            T::OfPrivacy(RulePrivacy::Private),
            T::FlaggedFor("any".to_owned()),
            T::OfKind(RuleMailKind::Signed),
            T::From(person("/O=EXAMPLE/CN=RECIPIENTS/CN=BOSS")),
            T::SentTo(person("/o=example/cn=recipients/cn=boss")),
        ] {
            assert_eq!(holds(&test), Holds::Unknown);
            assert!(!can_tell(&test));
        }
    }

    /// A domain with letters of its own comes in two forms, from the server, in the message and from the user.
    #[test]
    fn an_international_domain_is_the_same_in_both_forms() {
        const FORMS: [&str; 4] = [
            "me@münchen.example",
            "Me@MU\u{308}NCHEN.example",
            "me@xn--mnchen-3ya.example",
            "ME@XN--MNCHEN-3YA.EXAMPLE",
        ];
        for written in FORMS {
            let mut mail = mail();
            mail.from = Some(box_of("", written));
            mail.to = vec![box_of("Me", written)];
            mail.cc.clear();
            let seen = Seen::new(&mail, Text::NotAsked);
            for asked in FORMS {
                let mine = super::super::sort::mine(&[asked.to_owned()]);
                let holds = |test: &RuleTest| seen.holds(test, &mine);
                let domain = asked.split_once('@').unwrap().1;
                for test in [
                    RuleTest::ToMe(RuleToMe::To),
                    RuleTest::ToMe(RuleToMe::ToOrCc),
                    RuleTest::ToMe(RuleToMe::Only),
                    RuleTest::From(person(asked)),
                    RuleTest::SentTo(person(asked)),
                    RuleTest::FromHas(words(asked)),
                    RuleTest::SentToHas(words(&format!("@{domain}"))),
                    RuleTest::FromHas(words(domain)),
                ] {
                    assert_eq!(holds(&test), Holds::Yes, "{written} {asked} {test:?}");
                }
                assert_eq!(holds(&RuleTest::ToMe(RuleToMe::Not)), Holds::No);
                // Everything but what is to me is deleted.
                let mut deletes = rule(vec![]);
                deletes.exceptions = vec![RuleTest::ToMe(RuleToMe::ToOrCc)];
                deletes.actions = vec![RuleAction::Delete];
                assert_eq!(fits(&deletes, &seen, &mine), Fit::No, "{written} {asked}");
            }
        }
    }

    #[test]
    fn who_only_looks_like_somebody_is_not_them() {
        for (real, looks) in [
            ("kim@example.com", "\u{212a}im@example.com"),
            ("ali@example.com", "AL\u{130}@example.com"),
            ("ann@m\u{fc}nchen.example", "ann@munchen.example"),
        ] {
            let mut mail = mail();
            mail.from = Some(box_of("", looks));
            mail.to = vec![box_of("", looks)];
            mail.cc.clear();
            let seen = Seen::new(&mail, Text::NotAsked);
            let mine = super::super::sort::mine(&[real.to_owned()]);
            for test in [
                RuleTest::From(person(real)),
                RuleTest::SentTo(person(real)),
                RuleTest::ToMe(RuleToMe::ToOrCc),
            ] {
                assert_eq!(seen.holds(&test, &mine), Holds::No, "{looks} {test:?}");
            }
        }
    }

    #[test]
    fn a_message_from_nobody_is_from_nobody_one_named() {
        let mut mail = mail();
        mail.from = None;
        mail.size = None;
        mail.meeting = Some(MeetingMessage::Request);
        mail.cc.clear();
        let seen = Seen::new(&mail, Text::NotAsked);
        let holds = |test: &RuleTest| seen.holds(test, &mine());
        assert_eq!(holds(&RuleTest::From(person(""))), Holds::No);
        assert_eq!(holds(&RuleTest::ToMe(RuleToMe::Only)), Holds::Yes);
        assert_eq!(
            holds(&RuleTest::OfKind(RuleMailKind::MeetingRequest)),
            Holds::Yes
        );
        let size = RuleTest::Size {
            least: Some(1),
            most: None,
        };
        // Nobody knows its size, so nobody knows whether the rule fits.
        assert_eq!(
            fits(&rule(vec![size.clone()]), &seen, &mine()),
            Fit::Unknown
        );
        let mut but = rule(vec![]);
        but.exceptions = vec![size];
        assert_eq!(fits(&but, &seen, &mine()), Fit::Unknown);
    }

    #[test]
    fn the_text_is_asked_for_only_when_it_decides() {
        let mail = mail();
        let text = || RuleTest::TextHas(words("gate"));
        let (yes, no) = (RuleTest::WithFiles, RuleTest::SubjectHas(words("nothing")));
        let ask = |rule: &Rule<RuleFolder>| fits(rule, &Seen::new(&mail, Text::NotAsked), &mine());
        assert_eq!(ask(&rule(vec![yes.clone(), text()])), Fit::AskText);
        assert_eq!(ask(&rule(vec![no.clone(), text()])), Fit::No);
        let any = |tests| Rule {
            one_is_enough: true,
            ..rule(tests)
        };
        assert_eq!(ask(&any(vec![text(), yes.clone()])), Fit::Yes);
        assert_eq!(ask(&any(vec![text(), no.clone()])), Fit::AskText);
        assert_eq!(ask(&any(vec![no.clone()])), Fit::No);
        let except = |tests, exceptions| Rule {
            exceptions,
            ..rule(tests)
        };
        assert_eq!(ask(&except(vec![yes.clone()], vec![text()])), Fit::AskText);
        assert_eq!(
            ask(&except(vec![yes.clone()], vec![text(), yes.clone()])),
            Fit::No
        );
        assert_eq!(ask(&except(vec![text()], vec![yes.clone()])), Fit::No);
        assert_eq!(ask(&except(vec![yes.clone()], vec![no])), Fit::Yes);
        // It cannot be had, or not all of it: that is no answer, unless something else settles it.
        let part = |text: &str| Seen::new(&mail, Text::Is(rule_text(text), false));
        for blind in [Seen::new(&mail, Text::Unreadable), part("lunch")] {
            let fit = |rule: &Rule<RuleFolder>| fits(rule, &blind, &mine());
            assert_eq!(fit(&rule(vec![text()])), Fit::Unknown);
            assert_eq!(fit(&except(vec![yes.clone()], vec![text()])), Fit::Unknown);
            assert_eq!(
                fit(&except(vec![yes.clone()], vec![text(), yes.clone()])),
                Fit::No
            );
            assert_eq!(fit(&any(vec![text(), yes.clone()])), Fit::Yes);
        }
        assert_eq!(
            fits(&rule(vec![text()]), &part("a gate"), &mine()),
            Fit::Yes
        );
    }

    #[test]
    fn the_first_that_moves_wins_and_one_can_end_it() {
        let mail = mail();
        let seen = Seen::new(&mail, Text::NotAsked);
        let travel = RuleFolder {
            id: FolderId::from_raw(3),
            server: None,
            name: FolderName::new("Travel"),
        };
        let moves = |more: Vec<RuleAction<RuleFolder>>, stops| Rule {
            actions: std::iter::once(RuleAction::MoveTo(travel.clone()))
                .chain(more)
                .collect(),
            stops,
            ..rule(vec![])
        };
        let flags = rule(vec![]);
        let never = rule(vec![RuleTest::SubjectHas(words("nothing"))]);
        let does = |rules: &[&Rule<RuleFolder>]| {
            let rules: Vec<_> = rules.iter().map(|rule| turn(rule, false)).collect();
            course(&rules, &seen, &mine())
        };
        let done = |rules| Course::Does {
            rules,
            unsure: None,
        };
        let (plain, both) = (
            moves(vec![], false),
            moves(vec![RuleAction::MarkRead], false),
        );
        assert_eq!(
            does(&[&never, &plain, &flags, &both, &plain]),
            done(vec![(1, true), (2, false), (3, false)])
        );
        let last = moves(vec![], true);
        assert_eq!(
            does(&[&flags, &last, &flags]),
            done(vec![(0, false), (1, true)])
        );
        let text = rule(vec![RuleTest::TextHas(words("x"))]);
        assert_eq!(does(&[&last, &text]), done(vec![(0, true)]));
        assert_eq!(does(&[&flags, &text]), Course::AskText);
        // Mail from before the rule is not its business.
        let young = [Turn {
            since: at(101),
            ..turn(&flags, false)
        }];
        assert_eq!(course(&young, &seen, &mine()), done(vec![]));
    }

    fn turn(rule: &Rule<RuleFolder>, is_broken: bool) -> Turn<'_> {
        Turn {
            rule,
            since: at(100),
            is_broken,
        }
    }

    /// The first rule keeps mail with "invoice" in its text from the second, which deletes everything. Nobody can read the text.
    #[test]
    fn after_a_rule_nobody_can_tell_of_nothing_is_done() {
        let mail = mail();
        let keep = Rule {
            stops: true,
            ..rule(vec![RuleTest::TextHas(words("invoice"))])
        };
        let deletes = Rule {
            actions: vec![RuleAction::Delete],
            ..rule(vec![])
        };
        let flags = rule(vec![]);
        let does = |rules: &[Turn<'_>], text| course(rules, &Seen::new(&mail, text), &mine());
        let rules = [
            turn(&flags, false),
            turn(&keep, false),
            turn(&deletes, false),
        ];
        let blind = Course::Does {
            rules: vec![(0, false)],
            unsure: Some(1),
        };
        assert_eq!(does(&rules, Text::Unreadable), blind);
        assert_eq!(does(&rules, Text::Is("lunch".to_owned(), false)), blind);
        assert_eq!(
            does(&rules, Text::Is("lunch".to_owned(), true)),
            Course::Does {
                rules: vec![(0, false), (2, true)],
                unsure: None
            }
        );
    }

    /// Its folder is gone, so the mail it would have moved stays in the Inbox, as the page says: the next rule does not get it.
    #[test]
    fn what_a_broken_rule_would_move_is_not_left_to_the_next() {
        let mail = mail();
        let seen = Seen::new(&mail, Text::NotAsked);
        let deletes = Rule {
            actions: vec![RuleAction::Delete, RuleAction::Flag],
            ..rule(vec![])
        };
        let ends = Rule {
            stops: true,
            ..rule(vec![])
        };
        let does = |first| course(&[first, turn(&deletes, false)], &seen, &mine());
        let done = |rules| Course::Does {
            rules,
            unsure: None,
        };
        assert_eq!(does(turn(&deletes, true)), done(vec![(1, false)]));
        assert_eq!(does(turn(&ends, true)), done(vec![]));
        let never = rule(vec![RuleTest::SubjectHas(words("nothing"))]);
        assert_eq!(does(turn(&never, true)), done(vec![(1, true)]));
    }

    fn any_rule() -> impl Strategy<Value = (Rule<RuleFolder>, bool)> {
        let test = || {
            prop_oneof![
                3 => prop::sample::select(vec!["gate", "seat"])
                    .prop_map(|word| RuleTest::TextHas(words(word))),
                1 => Just(RuleTest::WithFiles),
                1 => Just(RuleTest::SubjectHas(words("nothing"))),
                1 => prop::sample::select(vec!["booking", "seat"])
                    .prop_map(|word| RuleTest::SubjectOrTextHas(words(word))),
            ]
        };
        let action = prop::sample::select(vec![
            RuleAction::Flag,
            RuleAction::MarkRead,
            RuleAction::Delete,
        ]);
        (
            prop::collection::vec(test(), 0..3),
            prop::collection::vec(test(), 0..2),
            prop::collection::vec(action, 1..3),
            any::<(bool, bool)>(),
            prop::bool::weighted(0.2),
        )
            .prop_map(
                |(tests, exceptions, actions, (one_is_enough, stops), is_broken)| {
                    let rule = Rule {
                        one_is_enough,
                        exceptions,
                        actions,
                        stops,
                        ..rule(tests)
                    };
                    (rule, is_broken)
                },
            )
    }

    /// The three that were saved and never found anything, and others like them.
    #[test]
    fn what_no_message_can_have_is_told() {
        use RuleTest as T;
        let size = |least, most| T::Size { least, most };
        for test in [
            T::From(person("*@example.com")),
            T::SentTo(person("gr?en@example.com")),
            T::From(person("Green Line")),
            T::FromHas(words("Green Line <green@example.com>")),
            T::FromHas(words("a@example.com; b@example.com")),
            T::SentToHas(words("a@example.com b@example.com")),
            T::FromHas(words("Green Line green@example.com")),
            T::FromHas(words("*@example.com")),
            T::FromHas(words("mailto:green@example.com")),
            T::FromHas(words("/O=EXAMPLE/CN=BOSS")),
            T::FromHas(vec!["green".to_owned(), "a@b@c".to_owned()]),
            size(None, Some(0)),
            size(Some(5_000_000), None),
            size(Some(9), Some(5)),
        ] {
            assert!(!test.can_match(), "{test:?}");
        }
        for test in [
            T::From(person("green@example.com")),
            T::FromHas(words("@example.com")),
            T::FromHas(words("Sam @ Work")),
            T::FromHas(words("O'Brien; Ltd.")),
            T::SubjectHas(words("*** a@b; c@d <e>")),
            size(Some(5000), None),
            size(Some(0), Some(1)),
        ] {
            assert!(test.can_match(), "{test:?}");
        }
    }

    #[test]
    fn a_domain_is_the_same_as_it_is_sent_and_as_it_is_read() {
        let mut mail = mail();
        for address in ["green@xn--mnchen-3ya.example", "green@MÜNCHEN.example"] {
            mail.from = Some(box_of("Green", address));
            let seen = Seen::new(&mail, Text::NotAsked);
            for test in [
                RuleTest::From(person("green@münchen.example")),
                RuleTest::From(person("green@xn--mnchen-3ya.example")),
                RuleTest::FromHas(words("@münchen")),
                RuleTest::FromHas(words("xn--mnchen")),
            ] {
                assert_eq!(seen.holds(&test, &[]), Holds::Yes, "{address} {test:?}");
            }
        }
    }

    /// What the user writes in one field, as the kinds of values there are, and many that are none.
    fn any_word() -> impl Strategy<Value = String> {
        prop_oneof![
            "[a-zäßğİ0-9]{1,8}([._+-][a-z0-9]{1,5})?@[a-zü0-9]{1,8}[.](com|example)",
            "[a-z]{0,5}@[a-zü0-9]{0,8}([.][a-z]{1,3})?",
            "[A-Za-zİıßé'&.]{1,9}( [A-Za-z@&]{1,9}){0,2}",
            "[a-z<>*?;:@,. \"]{1,12}",
            "[a-z]{200,255}",
            "\\PC{1,12}",
        ]
    }

    /// A message that has `word` in one person's name or address, where one can.
    fn from_somebody_with(word: &str) -> Vec<Mailbox> {
        let mut all = vec![box_of(word, "somebody@example.com")];
        if let Some((local, domain)) = word.trim().split_once('@') {
            let local = if local.is_empty() || local.starts_with('.') {
                format!("a{local}")
            } else {
                local.to_owned()
            };
            for (before, after) in [("", ""), ("a", ""), ("", "a"), ("", "a.example")] {
                all.push(box_of("", &format!("{before}{local}@{domain}{after}")));
            }
        }
        all
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2_000))]

        /// For each value a rule can be saved with there is a message it finds; and as an exception it keeps that message where it is.
        #[test]
        fn every_value_that_is_saved_finds_a_message(word in any_word(), least in 0..5_000_000_u32, most in 0..5_000_000_u32) {
            use RuleTest as T;
            let people = person(&word);
            let one = || words(&word);
            let tests = [
                T::From(people.clone()), T::SentTo(people), T::FromHas(one()), T::SentToHas(one()),
                T::SubjectHas(one()), T::TextHas(one()), T::SubjectOrTextHas(one()), T::InCategory(one()),
                T::Size { least: Some(least), most: None }, T::Size { least: None, most: Some(most) },
                T::Size { least: Some(least), most: Some(most) },
            ];
            for test in tests {
                let checked = super::super::form::check(
                    &rule(vec![test.clone()]),
                    None,
                    &super::super::form::FolderIds::new(),
                );
                if !checked.mistakes.is_empty() || matches!(&test, T::InCategory(_)) && CategoryName::new(&word).is_none() {
                    continue;
                }
                let mut mails = Vec::new();
                match &test {
                    T::From(people) => mails.extend(people.iter().map(|one| {
                        RuleMail { from: Some(box_of("", &one.address)), ..mail() }
                    })),
                    T::SentTo(people) => mails.extend(people.iter().map(|one| {
                        RuleMail { to: vec![box_of("", &one.address)], ..mail() }
                    })),
                    T::FromHas(_) => mails.extend(from_somebody_with(&word).into_iter().map(|from| {
                        RuleMail { from: Some(from), ..mail() }
                    })),
                    T::SentToHas(_) => mails.extend(from_somebody_with(&word).into_iter().map(|to| {
                        RuleMail { cc: vec![to], ..mail() }
                    })),
                    T::InCategory(_) => mails.push(RuleMail {
                        categories: CategoryName::new(&word).into_iter().collect(), ..mail()
                    }),
                    T::Size { least, most } => mails.push(RuleMail {
                        size: Some(u64::from(least.or(*most).unwrap_or(0)) * 1024), ..mail()
                    }),
                    _ => mails.push(RuleMail { subject: Subject::new(&word), ..mail() }),
                }
                let found = mails.iter().find(|mail| {
                    let seen = Seen::new(mail, Text::Is(rule_text(&word), true));
                    fits(&rule(vec![test.clone()]), &seen, &mine()) == Fit::Yes
                });
                prop_assert!(found.is_some(), "{word:?} {test:?} is saved and finds nothing");
                let seen = Seen::new(found.unwrap(), Text::Is(rule_text(&word), true));
                let mut deletes = rule(Vec::new());
                deletes.actions = vec![RuleAction::Delete];
                prop_assert_eq!(fits(&deletes, &seen, &mine()), Fit::Yes);
                deletes.exceptions = vec![test];
                prop_assert_eq!(fits(&deletes, &seen, &mine()), Fit::No, "it is kept");
            }
        }

        /// Whatever a text nobody could read says, nothing was done that would have been wrong: it is the beginning of what is right for
        /// every text, and all of it where the text makes no difference.
        #[test]
        fn nothing_is_done_that_a_text_would_forbid(
            rules in prop::collection::vec(any_rule(), 1..5),
        ) {
            let mail = mail();
            let turns: Vec<_> = rules.iter().map(|(rule, is_broken)| turn(rule, *is_broken)).collect();
            let does = |text| match course(&turns, &Seen::new(&mail, text), &mine()) {
                Course::Does { rules, unsure } => (rules, unsure),
                Course::AskText => panic!("it was asked for"),
            };
            for (part, wholes) in [
                (Text::Unreadable, vec!["", "gate", "seat", "gate seat"]),
                (Text::Is("gate".to_owned(), false), vec!["gate", "gate seat"]),
            ] {
                let (blind, unsure) = does(part);
                for whole in wholes {
                    let (right, is_sure) = does(Text::Is(whole.to_owned(), true));
                    prop_assert_eq!(is_sure, None);
                    prop_assert!(right.starts_with(&blind), "{:?} is no part of {:?}", blind, right);
                    prop_assert!(unsure.is_some() || right == blind);
                }
            }
        }

        /// A message goes to one place at most, and to none when the first rule that would say so is broken.
        #[test]
        fn the_first_place_counts(rules in prop::collection::vec(any_rule(), 1..5), text in "(gate|seat| ){0,2}") {
            let mail = mail();
            let seen = Seen::new(&mail, Text::Is(rule_text(&text), true));
            let turns: Vec<_> = rules.iter().map(|(rule, is_broken)| turn(rule, *is_broken)).collect();
            let Course::Does { rules: does, .. } = course(&turns, &seen, &mine()) else { panic!() };
            let places: Vec<usize> = does.iter().filter(|(_, goes)| *goes).map(|(at, _)| *at).collect();
            prop_assert!(places.len() <= 1);
            let first = turns.iter().position(|turn| {
                fits(turn.rule, &seen, &mine()) == Fit::Yes
                    && (turn.is_broken || turn.rule.stops || turn.rule.actions.iter().any(RuleAction::takes_away))
            });
            if let (Some(place), Some(first)) = (places.first(), first) {
                prop_assert_eq!(*place, first);
                prop_assert!(!turns[first].is_broken);
            }
        }
    }
}
