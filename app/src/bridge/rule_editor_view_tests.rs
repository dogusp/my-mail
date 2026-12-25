use proptest::prelude::*;

use my_mail_core::{Problem, ProblemReason, RulePerson, RuleTest};

use super::super::acting::tests::{acting, message};
use super::super::rules_text::tests::folder;
use super::*;

fn no_network() -> Problem {
    Problem {
        reason: ProblemReason::Offline,
        details: String::new(),
    }
}

struct Written {
    view: EditorView,
    acting: Acting,
    account: AccountId,
}

fn written() -> Written {
    let (acting, work, _) = acting();
    Written {
        view: EditorView::default(),
        acting,
        account: work.id,
    }
}

impl Written {
    fn told(&mut self, event: RulesEvent) -> Vec<Effect> {
        self.view
            .apply(&Event::Rules(event), &self.acting)
            .unwrap_or_default()
    }

    fn face(&self) -> Face {
        self.view.face(&self.acting)
    }

    fn checked(&mut self, change: impl FnOnce(&mut RuleChecked)) -> Vec<Effect> {
        let mut checked = RuleChecked {
            server: Some(RulesAt::Microsoft),
            runs: Some(RuleHome::Microsoft),
            obstacles: Vec::new(),
            not_here: Vec::new(),
            mistakes: Vec::new(),
            sentence: "From Green Line Travel · move to Travel".to_owned(),
        };
        change(&mut checked);
        let request = self.view.checking;
        self.told(RulesEvent::Checked {
            request,
            checked: Box::new(checked),
        })
    }

    /// The rule Travel, in the editor and checked.
    fn travel() -> Self {
        let mut one = written();
        let mut rule = one.a_rule();
        rule.tests
            .push(RuleTest::SubjectHas(vec!["booking".to_owned()]));
        one.view
            .edit(one.account, (RuleId::from_raw(4).unwrap(), 2), &rule);
        one.checked(|_| {});
        one
    }

    fn a_rule(&self) -> Rule<RuleFolder> {
        Rule {
            name: "Travel".to_owned(),
            tests: vec![RuleTest::From(vec![RulePerson {
                name: "Green Line Travel".to_owned(),
                address: "booking@example.com".to_owned(),
            }])],
            one_is_enough: false,
            exceptions: Vec::new(),
            actions: vec![RuleAction::MoveTo(folder(8, "Projects"))],
            stops: false,
        }
    }
}

fn asks(effects: &[Effect]) -> (usize, usize) {
    let count = |is: fn(&RulesCommand) -> bool| {
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Send(Command::Rules(command)) if is(command)))
            .count()
    };
    (
        count(|command| matches!(command, RulesCommand::Check { .. })),
        count(|command| matches!(command, RulesCommand::Find { .. })),
    )
}

#[test]
fn a_new_rule_has_a_line_of_each_kind() {
    let mut one = written();
    let effects = one.view.start(one.account);
    assert_eq!(effects.last(), Some(&Effect::Opened));
    assert_eq!(asks(&effects), (1, 0), "an empty condition finds nothing");
    let face = one.face();
    assert_eq!(face.page, "editor");
    assert!(face.title.starts_with("New rule for "));
    assert_eq!((face.tests.0.len(), face.actions.0.len()), (1, 1));
    assert_eq!(face.tests.0[0].field, "text");
    assert_eq!(face.actions.0[0].field, "folder");
    assert_eq!(face.runs_text, "");
    assert_eq!(face.also_text, "Also for the messages already in the Inbox");
    assert!(!face.can_show_found);
    // Nothing was written: nothing is to be brought back.
    assert_eq!(one.view.close(), []);
    assert_eq!(one.face(), Face::default());
}

#[test]
fn where_it_runs_is_said_when_it_changes() {
    let mut one = Written::travel();
    let face = one.face();
    assert_eq!(
        face.runs_text,
        "Runs at Microsoft, also when your computer is off."
    );
    assert!(face.runs_at_server);
    assert_eq!(face.sentence, "From Green Line Travel · move to Travel");
    // An answer to an older question says nothing.
    let old = one.view.checking;
    one.view.add(Group::Actions);
    let late = RulesEvent::Checked {
        request: old,
        checked: Box::new(RuleChecked {
            server: None,
            runs: None,
            obstacles: Vec::new(),
            not_here: Vec::new(),
            mistakes: Vec::new(),
            sentence: String::new(),
        }),
    };
    assert_eq!(one.told(late), []);
    assert!(one.face().runs_at_server);
    let said = one.checked(|checked| {
        checked.runs = Some(RuleHome::Here);
        checked.obstacles = vec![RuleObstacle::NoSuchAction(RuleLine::Action(1))];
    });
    let face = one.face();
    assert_eq!(
        face.runs_text,
        "Runs on this computer, while my-mail is running."
    );
    assert_eq!(face.notice_action, "Remove this line");
    assert_eq!(said, [Effect::Announce(face.notice)]);
    assert_eq!(asks(&one.view.settle()).0, 1);
    assert_eq!(one.face().actions.0.len(), 1);
}

#[test]
fn a_rule_nobody_can_carry_out() {
    let mut one = Written::travel();
    // Unchanged it would only be closed: nothing is written then.
    one.view.set_one_is_enough(true);
    one.checked(|checked| {
        checked.runs = None;
        checked.not_here = vec![RuleLine::Test(1)];
        checked.mistakes = vec![RuleMistake::RunsNowhere];
    });
    let face = one.face();
    assert_eq!(
        face.notice,
        "Neither Microsoft nor this computer can do this, so the rule can't be saved."
    );
    assert_eq!(face.notice_action, "Remove this line");
    assert_eq!(one.view.save(), [Effect::Refused]);
    one.view.settle();
    assert_eq!(one.face().tests.0.len(), 1);
}

#[test]
fn at_google_there_is_no_order() {
    let mut one = written();
    one.view.start(one.account);
    // Before the core said whose rules these are.
    one.view.set_stops(true);
    let again = one.checked(|checked| checked.server = Some(RulesAt::Google));
    assert_eq!(asks(&again).0, 1, "without it");
    let face = one.face();
    assert!(!face.can_stop && !face.stops);

    // One that runs on this computer ends the others here: the next ones would do more without it.
    let mut rule = one.a_rule();
    rule.stops = true;
    one.view
        .edit(one.account, (RuleId::from_raw(4).unwrap(), 1), &rule);
    let again = one.checked(|checked| checked.server = Some(RulesAt::Google));
    assert_eq!(asks(&again).0, 0);
    let face = one.face();
    assert!(face.can_stop && face.stops);
    assert_eq!(saved(&mut one), rule);
    one.view.not_sent();
    one.view.set_stops(false);
    assert!(one.face().can_stop, "it can be taken back");
    assert!(!saved(&mut one).stops);
}

/// What Save gives the core.
fn saved(one: &mut Written) -> Rule<RuleFolder> {
    let effects = one.view.save();
    let [Effect::Change(RulesCommand::Save { rule, .. })] = &effects[..] else {
        panic!("{effects:?}");
    };
    rule.clone()
}

#[test]
fn a_rule_that_is_wrong_is_closed_as_it_was() {
    let mut one = written();
    let mut rule = one.a_rule();
    rule.name = " Travel ".to_owned();
    rule.tests = vec![RuleTest::FromHas(vec!["Green <g@example.com>".to_owned()])];
    one.view
        .edit(one.account, (RuleId::from_raw(4).unwrap(), 2), &rule);
    let wrong = |checked: &mut RuleChecked| {
        checked.runs = None;
        checked.mistakes = vec![RuleMistake::CannotMatch(RuleLine::Test(0))];
    };
    one.checked(wrong);
    assert_eq!(saved(&mut one), rule);
    one.view.not_sent();
    assert_eq!(
        one.face().tests.0[0].mistake,
        "Write a part of a name or of one address, like Green Line or @example.com."
    );
    // With a change it is said, and nothing is written.
    one.view.set_one_is_enough(true);
    one.checked(wrong);
    assert_eq!(one.view.save(), [Effect::Refused]);
    assert!(one.face().tests.0[0].is_wrong);
}

#[test]
fn categories_that_were_given_together_stay_together() {
    let mut one = written();
    let give = |names: &[&str]| {
        RuleAction::Categorise(names.iter().map(|name| (*name).to_owned()).collect())
    };
    let mut rule = one.a_rule();
    rule.actions = vec![
        RuleAction::Flag,
        give(&["a", "b", "c"]),
        give(&["d"]),
        RuleAction::MarkRead,
    ];
    let open = |one: &mut Written, rule: &Rule<RuleFolder>| {
        one.view
            .edit(one.account, (RuleId::from_raw(4).unwrap(), 2), rule);
        one.checked(|_| {});
        assert_eq!(one.face().actions.0.len(), 6);
    };
    open(&mut one, &rule);
    one.view.remove(Group::Actions, 2);
    let without = [
        RuleAction::Flag,
        give(&["a", "c"]),
        give(&["d"]),
        RuleAction::MarkRead,
    ];
    assert_eq!(saved(&mut one).actions, without);
    // What the core says of an action is said at the category it is about.
    let long = "x".repeat(300);
    let mut odd = rule.clone();
    odd.actions[1] = give(&["a", &long, "c"]);
    open(&mut one, &odd);
    one.view.set_one_is_enough(true);
    one.checked(|checked| {
        checked.mistakes = vec![RuleMistake::TooLong(RuleLine::Action(1))];
    });
    assert_eq!(one.view.save(), [Effect::Refused]);
    let lines = one.face().actions.0;
    let wrong: Vec<bool> = lines.iter().map(|line| line.is_wrong).collect();
    assert_eq!(wrong, [false, false, true, false, false, false]);
    // "Remove this line" is about the whole action, "Take one label away" about one label.
    open(&mut one, &rule);
    one.checked(|checked| {
        checked.runs = None;
        checked.not_here = vec![RuleLine::Action(1)];
    });
    one.view.settle();
    one.checked(|_| {});
    let left = [RuleAction::Flag, give(&["d"]), RuleAction::MarkRead];
    assert_eq!(saved(&mut one).actions, left);
    open(&mut one, &rule);
    for (lines, wanted) in [(vec![1, 2], vec!["a", "b", "c"]), (vec![1], vec!["a", "b"])] {
        one.checked(|checked| {
            checked.server = Some(RulesAt::Google);
            checked.runs = Some(RuleHome::Here);
            let lines = lines.into_iter().map(RuleLine::Action).collect();
            checked.obstacles = vec![RuleObstacle::OneLabel(lines)];
        });
        assert_eq!(one.face().notice_action, "Take one label away");
        one.view.settle();
        one.checked(|_| {});
        let left = [RuleAction::Flag, give(&wanted), RuleAction::MarkRead];
        assert_eq!(saved(&mut one).actions, left);
        one.view.not_sent();
    }
    // The same thing chosen again changes nothing.
    open(&mut one, &rule);
    let same = one.face().actions.0[1].what;
    assert_eq!(one.view.set_what(Group::Actions, 1, same), []);
    assert_eq!(saved(&mut one), rule);
}

#[test]
fn what_is_wrong_is_said_after_save() {
    let mut one = written();
    one.view.start(one.account);
    one.checked(|checked| {
        checked.runs = None;
        checked.mistakes = vec![
            RuleMistake::Empty(RuleLine::Test(0)),
            RuleMistake::NoFolder(RuleLine::Action(0)),
        ];
    });
    assert!(
        !one.face().tests.0[0].is_wrong,
        "not while one still writes"
    );
    assert_eq!(one.view.save(), [Effect::Refused]);
    let face = one.face();
    assert!(face.tests.0[0].is_wrong && !face.tests.0[0].mistake.is_empty());
    assert!(face.actions.0[0].is_wrong);
    // A name alone is no address.
    one.view.set_text(Group::Tests, 0, "Green Line");
    one.checked(|_| {});
    assert_eq!(one.view.save(), [Effect::Refused]);
    assert_ne!(one.face().tests.0[0].mistake, "");
    // Looked for as a word it is right.
    one.view.set_how(Group::Tests, 0, 1);
    one.checked(|_| {});
    assert!(!one.face().tests.0[0].is_wrong);
    one.checked(|checked| checked.mistakes = vec![RuleMistake::TooLong(RuleLine::Test(0))]);
    let line = one.face().tests.0.remove(0);
    assert_eq!(
        (line.is_wrong, line.mistake),
        (
            true,
            "This is longer than 255 characters. Shorten it, or remove the line."
        )
    );
    // Nothing is done.
    one.view.remove(Group::Actions, 0);
    one.checked(|checked| checked.mistakes = vec![RuleMistake::NoAction]);
    assert_ne!(one.face().action_mistake, "");
}

#[test]
fn saving_waits_for_the_core() {
    let mut one = Written::travel();
    one.view.set_also(true);
    let saved = one.view.save();
    let [
        Effect::Change(RulesCommand::Save {
            id: Some((_, 2)),
            also_inbox: true,
            rule,
            ..
        }),
    ] = &saved[..]
    else {
        panic!("{saved:?}");
    };
    assert_eq!(rule.name, "Travel");
    assert!(!one.face().can_save);
    assert_eq!(one.view.save(), [], "once");
    // The question was answered with Cancel.
    one.view.not_sent();
    assert!(one.face().can_save);
    one.view.save();
    let account = one.account;
    let not_saved = RulesEvent::NotSaved {
        account,
        mistakes: vec![RuleMistake::Empty(RuleLine::Test(1))],
    };
    assert_eq!(one.told(not_saved), [Effect::Refused]);
    assert!(one.face().tests.0[1].is_wrong);
    one.checked(|_| {});
    one.view.save();
    one.told(RulesEvent::Failed(no_network()));
    assert!(one.face().can_save, "what was written stays");
    one.view.save();
    let saved = RulesEvent::Saved {
        account,
        id: RuleId::from_raw(4).unwrap(),
        is_new: false,
    };
    assert_eq!(one.told(saved), [Effect::Finished]);
    assert_eq!(one.face().page, "");
}

#[test]
fn another_s_save_leaves_what_is_written() {
    let mut one = Written::travel();
    let saved = RulesEvent::Saved {
        account: one.account,
        id: RuleId::from_raw(9).unwrap(),
        is_new: true,
    };
    assert_eq!(one.told(saved), []);
    assert_eq!(one.face().page, "editor");
}

#[test]
fn discarded_changes_come_back() {
    let mut one = Written::travel();
    one.view.set_text(Group::Tests, 1, "ticket");
    let effects = one.view.close();
    assert!(matches!(
        &effects[..],
        [Effect::Tell(Notice { text, offer: Some(("Undo", Offer::RuleEditor)), .. })]
            if text == "Changes discarded"
    ));
    let effects = one.view.bring_back();
    assert_eq!(effects.last(), Some(&Effect::Opened));
    assert_eq!(one.face().tests.0[1].text, "ticket");
    assert_eq!(one.view.bring_back(), [], "once");
    // Its account leaves.
    let gone = one
        .view
        .apply(&Event::Accounts(Vec::new()), &one.acting)
        .unwrap();
    assert_eq!(gone, [Effect::Finished]);
}

#[test]
fn one_question_about_the_inbox_at_a_time() {
    let mut one = written();
    let rule = one.a_rule();
    let effects = one
        .view
        .edit(one.account, (RuleId::from_raw(4).unwrap(), 1), &rule);
    assert_eq!(asks(&effects), (1, 1));
    let (request, _) = one.view.finding.unwrap();
    assert_eq!(asks(&one.view.set_one_is_enough(true)), (1, 0));
    assert_eq!(asks(&one.view.set_stops(true)), (1, 0));
    let found = |request, count: i64| RulesEvent::Found {
        request,
        messages: (1..=count).map(message).collect(),
        first: vec![RuleFound {
            from: "Green Line Travel".to_owned(),
            subject: my_mail_core::Subject::new(""),
        }],
        unread: 0,
    };
    let effects = one.told(found(request, 3));
    assert_eq!(asks(&effects), (0, 1), "about the rule as it is now");
    assert!(!one.face().can_show_found);
    let (request, _) = one.view.finding.unwrap();
    assert_eq!(one.told(found(request, 18)), []);
    one.view.show_found(true);
    let face = one.face();
    assert_eq!(
        face.also_text,
        "Also for the 18 messages already in the Inbox"
    );
    assert_eq!(face.found_title, "Fitting now: 18 in the Inbox");
    assert_eq!(
        face.found.0,
        [("Green Line Travel".to_owned(), "(No subject)".to_owned())]
    );
    assert_eq!(face.found_more, "and 17 more");
}

#[test]
fn a_name_is_no_question() {
    let mut one = Written::travel();
    let before = one.view.checking;
    one.view.set_name("Trips");
    assert_eq!(one.view.checking, before);
    assert_eq!(one.face().name, "Trips");
}

fn like(one: &mut Written, from: bool, word: Option<&str>) -> Vec<Effect> {
    let effects = one.view.ask_like(message(3));
    let request = one.view.liking.unwrap();
    assert_eq!(
        effects,
        [send(RulesCommand::Like {
            request,
            message: message(3)
        })]
    );
    let like = RuleLike {
        account: one.account,
        from: from.then(|| RulePerson {
            name: "Green Line Travel".to_owned(),
            address: "booking@example.com".to_owned(),
        }),
        word: word.map(str::to_owned),
    };
    one.told(RulesEvent::Like {
        request,
        like: Some(Box::new(like)),
    })
}

#[test]
fn mail_like_this_one() {
    let mut one = written();
    let effects = like(&mut one, true, Some("booking"));
    assert_eq!(effects.last(), Some(&Effect::Opened));
    let face = one.face();
    assert_eq!((face.page, face.also), ("like", true));
    assert_eq!(
        (face.from_text.as_str(), face.from_on),
        ("From Green Line Travel", true)
    );
    assert_eq!(
        (face.word_text.as_str(), face.word_on),
        ("Subject has “booking”", false)
    );
    one.view.tick("word", true);
    assert_eq!(one.face().tests.0.len(), 2);
    one.view.tick("word", false);
    one.view.tick("from", false);
    assert!(!one.face().can_save, "it would be about every message");
    one.view.tick("from", true);
    one.view.choose_folder(0);
    let folder = super::super::mail_data::tests::folder_id(8);
    one.view.folder_chosen(folder, "Projects");
    assert_eq!(one.face().folder_text, "Projects");
    one.checked(|_| {});
    let saved = one.view.save();
    assert!(
        matches!(&saved[..], [Effect::Change(RulesCommand::Save { id: None, also_inbox: true, rule, .. })]
            if rule.name == "Projects"),
        "called after its folder"
    );
    one.view.not_sent();
    assert_eq!(one.view.more(), [Effect::Opened]);
    assert_eq!(one.face().page, "editor");
    assert_eq!(one.view.more(), []);
}

#[test]
fn a_message_that_tells_little() {
    let mut one = written();
    like(&mut one, false, Some("booking"));
    let face = one.face();
    assert_eq!((face.from_text.as_str(), face.word_on), ("", true));
    one.view.close();
    like(&mut one, false, None);
    assert_eq!(one.face().page, "editor", "all is to be written");
    one.view.close();
    one.view.ask_like(message(3));
    let request = one.view.liking.unwrap();
    let gone = one.told(RulesEvent::Like {
        request,
        like: None,
    });
    assert!(matches!(&gone[..], [Effect::Tell(notice)]
        if notice.error && notice.text == "This message was moved or deleted in another app."));
    assert_eq!(one.face().page, "");
}

#[test]
fn the_fields_of_a_line_follow_each_other() {
    let mut one = Written::travel();
    let whats = one.face().tests.0[1].whats.clone();
    let place = |word| index(whats.iter().position(|one| *one == word).unwrap());
    // Words stay words.
    one.view.set_what(Group::Tests, 1, place("Text"));
    assert_eq!(one.face().tests.0[1].text, "booking");
    one.view.set_what(Group::Tests, 1, place("Importance"));
    let line = one.face().tests.0.remove(1);
    assert_eq!((line.field, line.text.as_str()), ("choice", ""));
    one.view.set_choice(Group::Tests, 1, 1, &one.acting);
    one.view.set_choice(Group::Tests, 1, 9, &one.acting);
    assert_eq!(one.face().tests.0[1].choice, 1);
    one.view.set_what(Group::Tests, 1, 99);
    one.view.set_how(Group::Tests, 1, 5);
    one.view.remove(Group::Tests, -1);
    one.view.remove(Group::Tests, 7);
    assert_eq!(one.face().tests.0.len(), 2);
    // A second action does something else than move.
    one.view.add(Group::Actions);
    assert_eq!(one.face().actions.0[1].field, "none");
    one.view.add(Group::Exceptions);
    assert_eq!(one.face().exceptions.0.len(), 1);
}

#[test]
fn a_size_nobody_can_be_sure_of_is_marked_and_not_saved() {
    let mut one = Written::travel();
    one.view.write_numbers_with(",".to_owned());
    let whats = one.face().tests.0[1].whats.clone();
    let size = whats.iter().position(|one| *one == "Size").unwrap();
    one.view.set_what(Group::Tests, 1, index(size));
    for (text, is_known) in [
        ("5.000", false),
        ("5 GB", false),
        ("5,000", true),
        ("5 MB", true),
    ] {
        one.view.set_text(Group::Tests, 1, text);
        // What the core says of a line without a size.
        let mistakes = if is_known {
            Vec::new()
        } else {
            vec![RuleMistake::Empty(RuleLine::Test(1))]
        };
        one.checked(|checked| checked.mistakes = mistakes);
        let effects = one.view.save();
        let line = one.face().tests.0.remove(1);
        let said = "Write a number in KB or MB, like 5000 KB or 5 MB.";
        let said = if is_known { "" } else { said };
        assert_eq!((line.is_wrong, line.mistake), (!is_known, said), "{text}");
        if !is_known {
            assert_eq!(effects, [Effect::Refused], "{text}");
            continue;
        }
        let [Effect::Change(RulesCommand::Save { rule, .. })] = &effects[..] else {
            panic!("{effects:?}");
        };
        let least = if text == "5 MB" { 5120 } else { 5000 };
        let wanted = RuleTest::Size {
            least: Some(least),
            most: None,
        };
        assert!(rule.tests[1] == wanted, "{text}");
        one.view.not_sent();
    }
}

#[test]
fn a_rule_about_somebody_with_exchange_s_own_address_is_saved_untouched() {
    let mut one = written();
    let mut rule = one.a_rule();
    let boss = RulePerson {
        name: "Oskar Falk".to_owned(),
        address: "/O=EXAMPLE/OU=FIRST GROUP/CN=RECIPIENTS/CN=BOSS".to_owned(),
    };
    rule.tests = vec![RuleTest::From(vec![boss])];
    one.view
        .edit(one.account, (RuleId::from_raw(4).unwrap(), 2), &rule);
    one.checked(|_| {});
    assert_eq!(one.face().tests.0[0].text, "Oskar Falk");
    let effects = one.view.save();
    let [Effect::Change(RulesCommand::Save { rule: saved, .. })] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(saved.tests, rule.tests);
}

fn odd_words() -> impl Strategy<Value = Vec<String>> {
    let word = prop_oneof![
        prop::sample::select(vec![
            "Green <g@example.com>",
            "a, b",
            " sale ",
            "say \"x\"",
            "“so",
            "a; b",
            "",
            " ",
            "x\u{200b}y",
            "ÄÖ  Ü",
            "@example.com",
            "*@example.com",
            "booking",
            "/o=a/cn=b",
            "\"",
            "<",
            "a\nb",
        ])
        .prop_map(str::to_owned),
        "\\PC{0,8}",
    ];
    prop::collection::vec(word, 0..4)
}

fn odd_people() -> impl Strategy<Value = Vec<RulePerson>> {
    let person = (odd_words(), odd_words()).prop_map(|(name, address)| RulePerson {
        name: name.concat(),
        address: address.concat(),
    });
    prop::collection::vec(person, 0..4)
}

fn any_test() -> impl Strategy<Value = RuleTest> {
    prop_oneof![
        odd_people().prop_map(RuleTest::From),
        odd_people().prop_map(RuleTest::SentTo),
        odd_words().prop_map(RuleTest::FromHas),
        odd_words().prop_map(RuleTest::SentToHas),
        odd_words().prop_map(RuleTest::SubjectHas),
        odd_words().prop_map(RuleTest::TextHas),
        odd_words().prop_map(RuleTest::SubjectOrTextHas),
        odd_words().prop_map(RuleTest::HeadersHave),
        odd_words().prop_map(RuleTest::InCategory),
        any::<(Option<u32>, Option<u32>)>()
            .prop_map(|(least, most)| RuleTest::Size { least, most }),
        "\\PC{0,8}".prop_map(RuleTest::FlaggedFor),
        prop::sample::select(vec![
            RuleTest::WithFiles,
            RuleTest::OfImportance(my_mail_core::Importance::Low),
            RuleTest::OfPrivacy(my_mail_core::RulePrivacy::Private),
            RuleTest::ToMe(my_mail_core::RuleToMe::Not),
            RuleTest::OfKind(my_mail_core::RuleMailKind::Voicemail),
        ]),
    ]
}

fn any_action() -> impl Strategy<Value = RuleAction<RuleFolder>> {
    prop_oneof![
        odd_words().prop_map(RuleAction::Categorise),
        prop::sample::select(vec![
            RuleAction::MoveTo(folder(8, "Projects")),
            RuleAction::CopyTo(folder(9, " Projects ")),
            RuleAction::Delete,
            RuleAction::MarkRead,
            RuleAction::Flag,
            RuleAction::SetImportance(my_mail_core::Importance::Normal),
        ]),
    ]
}

fn any_rule() -> impl Strategy<Value = Rule<RuleFolder>> {
    let lines = || prop::collection::vec(any_test(), 0..4);
    let actions = prop::collection::vec(any_action(), 0..4);
    (
        odd_words(),
        lines(),
        lines(),
        actions,
        any::<(bool, bool)>(),
    )
        .prop_map(
            |(name, tests, exceptions, actions, (one_is_enough, stops))| Rule {
                name: name.concat(),
                tests,
                one_is_enough,
                exceptions,
                actions,
                stops,
            },
        )
}

proptest! {
    #[test]
    fn any_rule_that_is_opened_and_saved_is_the_same(rule in any_rule(), at_google in any::<bool>()) {
        let mut one = written();
        one.view.edit(one.account, (RuleId::from_raw(4).unwrap(), 2), &rule);
        one.checked(|checked| {
            if at_google {
                checked.server = Some(RulesAt::Google);
            }
            checked.mistakes = vec![RuleMistake::NoAction];
        });
        prop_assert!(saved(&mut one) == rule);
    }

    /// The text of one line is written on, or another value is chosen: that line says something else, and nothing but that line.
    #[test]
    fn one_line_is_changed_and_no_other(rule in any_rule(), is_exception in any::<bool>(), at in 0..4_usize) {
        let mut one = written();
        one.view.write_numbers_with(",".to_owned());
        one.view.edit(one.account, (RuleId::from_raw(4).unwrap(), 2), &rule);
        one.checked(|_| {});
        let (group, lines) = if is_exception {
            (Group::Exceptions, one.face().exceptions.0)
        } else {
            (Group::Tests, one.face().tests.0)
        };
        prop_assume!(at < lines.len());
        let is_size = matches!(
            if is_exception { &rule.exceptions[at] } else { &rule.tests[at] },
            RuleTest::Size { .. }
        );
        let line = index(at);
        match lines[at].field {
            "text" if is_size => drop(one.view.set_text(group, line, "7")),
            "text" => {
                let text = format!("{}, blue@example.com", lines[at].text);
                one.view.set_text(group, line, &text);
            }
            "choice" => {
                let other = i32::from(lines[at].choice == 0);
                one.view.set_choice(group, line, other, &one.acting);
            }
            _ => {}
        }
        let mut now = one.view.open.as_ref().unwrap().draft.rule();
        let changed = if is_exception { &mut now.exceptions[at] } else { &mut now.tests[at] };
        let was = if is_exception { &rule.exceptions[at] } else { &rule.tests[at] };
        if lines[at].field == "text" && !is_size {
            // What stood there stands there still, before what is new.
            let kept = was.words().iter().filter(|word| !word.is_empty());
            prop_assert!(changed.words().iter().rev().skip(1).rev().eq(kept) || was.words().is_empty());
            let kept = was.people().iter().filter(|one| !(one.name.is_empty() && one.address.is_empty()));
            prop_assert!(changed.people().iter().rev().skip(1).rev().eq(kept) || was.people().is_empty());
        }
        changed.clone_from(was);
        prop_assert!(now == rule);
    }

    #[test]
    fn one_action_is_taken_out_and_no_other(rule in any_rule(), at in 0..4_usize) {
        prop_assume!(at < rule.actions.len());
        let mut one = written();
        one.view.edit(one.account, (RuleId::from_raw(4).unwrap(), 2), &rule);
        let first = one.view.open.as_ref().unwrap().draft.lines_of(at).unwrap().0;
        one.view.remove(Group::Actions, index(first));
        let mut wanted = rule.clone();
        match &mut wanted.actions[at] {
            RuleAction::Categorise(names) if names.len() > 1 => drop(names.remove(0)),
            _ => drop(wanted.actions.remove(at)),
        }
        prop_assert!(one.view.open.as_ref().unwrap().draft.rule() == wanted);
    }
}
