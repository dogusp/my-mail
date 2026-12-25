use my_mail_gmail::fake::{FakeGmail, Fault};
use serde_json::json;

use super::*;
use crate::client::Client;
use crate::gmail::tests::mailbox;

/// Nobody asks Microsoft here.
struct NotMicrosoft;

impl AccessTokens for NotMicrosoft {
    fn access_token(
        &self,
    ) -> impl Future<Output = Result<my_mail_auth::AccessToken, graph::TokenUnavailable>> {
        std::future::pending()
    }

    fn reject(&self, _: &my_mail_auth::AccessToken) -> impl Future<Output = ()> {
        std::future::pending()
    }
}

type Known = HashSet<ServerId>;

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn id(id: &str) -> ServerId {
    id.parse().unwrap()
}

fn rule(tests: Vec<RuleTest>, actions: Vec<RuleAction<ServerId>>) -> Rule<ServerId> {
    Rule {
        tests,
        actions,
        ..nothing()
    }
}

fn subject(word: &str) -> RuleTest {
    RuleTest::SubjectHas(words(&[word]))
}

/// One of everything there is to say.
fn every() -> Rule<ServerId> {
    let person = |address: &str| RulePerson {
        name: "Ada".to_owned(),
        address: address.to_owned(),
    };
    let mut tests = vec![
        RuleTest::From(vec![person("ada@example.com")]),
        RuleTest::FromHas(words(&["a"])),
        RuleTest::SentTo(vec![person("bob@example.com")]),
        RuleTest::SentToHas(words(&["b"])),
        subject("c"),
        RuleTest::TextHas(words(&["d"])),
        RuleTest::SubjectOrTextHas(words(&["e"])),
        RuleTest::HeadersHave(words(&["f"])),
        RuleTest::InCategory(words(&["Trips"])),
        RuleTest::WithFiles,
        RuleTest::FlaggedFor("any".to_owned()),
        RuleTest::Size {
            least: Some(1),
            most: Some(9),
        },
    ];
    tests.extend(KINDS.map(|(here, _)| RuleTest::OfKind(here)));
    tests.extend(
        [Importance::Low, Importance::Normal, Importance::High].map(RuleTest::OfImportance),
    );
    tests.extend(
        [
            RulePrivacy::Normal,
            RulePrivacy::Personal,
            RulePrivacy::Private,
            RulePrivacy::Confidential,
        ]
        .map(RuleTest::OfPrivacy),
    );
    tests.extend(
        [
            RuleToMe::To,
            RuleToMe::Cc,
            RuleToMe::ToOrCc,
            RuleToMe::Only,
            RuleToMe::Not,
        ]
        .map(RuleTest::ToMe),
    );
    Rule {
        name: "Everything".to_owned(),
        exceptions: tests.clone(),
        tests,
        one_is_enough: true,
        actions: vec![
            RuleAction::MoveTo(id("f1")),
            RuleAction::CopyTo(id("f2")),
            RuleAction::Delete,
            RuleAction::MarkRead,
            RuleAction::SetImportance(Importance::High),
            RuleAction::Categorise(words(&["Trips"])),
            RuleAction::Flag,
        ],
        stops: true,
    }
}

#[test]
fn a_domain_with_two_forms_is_looked_for_here() {
    let person = |address: &str| RulePerson {
        name: String::new(),
        address: address.to_owned(),
    };
    for server in [RulesAt::Microsoft, RulesAt::Google] {
        let mut one = rule(vec![subject("a")], vec![RuleAction::MoveTo(id("f1"))]);
        for test in [
            RuleTest::From(vec![person("ada@münchen.example")]),
            RuleTest::SentTo(vec![
                person("ada@example.com"),
                person("ada@xn--mnchen-3ya.example"),
            ]),
            RuleTest::FromHas(vec!["@münchen".to_owned()]),
        ] {
            one.exceptions = vec![test];
            let found = rule_obstacles(server, &one);
            assert_eq!(found, [RuleObstacle::NoSuchTest(RuleLine::Exception(0))]);
        }
        one.exceptions = vec![
            RuleTest::From(vec![person("ada@example.com")]),
            RuleTest::FromHas(vec!["Münch".to_owned()]),
        ];
        assert_eq!(rule_obstacles(server, &one), []);
    }
}

#[test]
fn everything_comes_back_as_it_was() {
    let (back, is_whole) = read(&wish_of(&every()).unwrap());
    assert!(is_whole);
    assert_eq!(back, every());
    // Each kind of mail has one word there, and none is said by another's.
    for (here, there) in KINDS {
        assert_eq!(
            test_there(&RuleTest::OfKind(here)),
            GraphTest::OfKind(there)
        );
    }
}

#[test]
fn what_a_server_cannot_do_is_said_with_its_line() {
    use RuleLine::{Action, Exception, Test};
    let move_to = |folder: &str| RuleAction::MoveTo(id(folder));
    let at = |server, rule: &Rule<ServerId>| rule_obstacles(server, rule);
    let plain = rule(vec![subject("a")], vec![move_to("f1")]);
    for server in [RulesAt::Microsoft, RulesAt::Google] {
        assert_eq!(at(server, &plain), []);
        let idle = rule(vec![subject("a")], vec![]);
        assert_eq!(at(server, &idle), [RuleObstacle::NothingToDo]);
    }
    let flagged = rule(vec![subject("a")], vec![RuleAction::Flag]);
    assert_eq!(
        at(RulesAt::Microsoft, &flagged),
        [RuleObstacle::NoSuchAction(Action(0))]
    );
    assert_eq!(at(RulesAt::Google, &flagged), []);
    let mut mixed = plain.clone();
    mixed.tests.push(RuleTest::WithFiles);
    mixed.one_is_enough = true;
    assert_eq!(
        at(RulesAt::Microsoft, &mixed),
        [RuleObstacle::OneOfDifferentFields(vec![Test(1)])]
    );
    assert_eq!(at(RulesAt::Google, &mixed), []);
    let mut twice = plain.clone();
    twice.tests.push(subject("b"));
    assert_eq!(
        at(RulesAt::Microsoft, &twice),
        [RuleObstacle::FieldTwice(vec![Test(1)])]
    );
    let mut text = plain.clone();
    text.exceptions = vec![RuleTest::TextHas(words(&["x"]))];
    text.stops = true;
    assert_eq!(at(RulesAt::Microsoft, &text), []);
    assert_eq!(
        at(RulesAt::Google, &text),
        [
            RuleObstacle::NoSuchTest(Exception(0)),
            RuleObstacle::NoOrder
        ]
    );
    let two = rule(
        vec![subject("a")],
        vec![move_to("f1"), RuleAction::Categorise(words(&["Trips"]))],
    );
    assert_eq!(at(RulesAt::Microsoft, &two), []);
    assert_eq!(
        at(RulesAt::Google, &two),
        [RuleObstacle::OneLabel(vec![Action(0), Action(1)])]
    );
    let places = rule(vec![subject("a")], vec![move_to("f1"), RuleAction::Delete]);
    for server in [RulesAt::Microsoft, RulesAt::Google] {
        assert_eq!(
            at(server, &places),
            [RuleObstacle::SecondOfItsKind(Action(1))]
        );
    }
    let all = rule(vec![], vec![RuleAction::MarkRead]);
    assert_eq!(at(RulesAt::Microsoft, &all), []);
    assert_eq!(at(RulesAt::Google, &all), [RuleObstacle::EveryMessage]);
    let many: Vec<String> = (0..400).map(|at| format!("word{at}")).collect();
    let long = rule(vec![RuleTest::SubjectHas(many)], vec![RuleAction::MarkRead]);
    assert_eq!(at(RulesAt::Google, &long), [RuleObstacle::AllTooLong]);
}

async fn start() -> (FakeGmail, Client<NotMicrosoft>) {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    (gmail, Client::from(mailbox))
}

fn done(outcome: RuleOutcome) -> ServerRule {
    match outcome {
        RuleOutcome::Done(rule) => *rule,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_filter_is_made_changed_and_deleted() {
    let (gmail, client) = start().await;
    gmail.add_label("Travel");
    let rules = client.rules().unwrap();
    assert_eq!(rules.at(), RulesAt::Google);
    let wanted = rule(
        vec![subject("booking")],
        vec![
            RuleAction::Categorise(words(&["Travel"])),
            RuleAction::MoveTo(id("all-mail")),
        ],
    );
    // Its answer is lost, and asking again makes no second one.
    gmail.fail("POST settings/filters", 1, Fault::LostAnswer);
    let made = done(rules.create(&wanted, &[], false).await.unwrap());
    assert!(made.rule == wanted && made.lock.is_none() && made.is_on && !made.is_broken);
    let again = done(rules.create(&wanted, &[], true).await.unwrap());
    assert_eq!(again.id, made.id);
    let listed = rules.list(&Known::new()).await.unwrap();
    assert_eq!(listed, vec![made.clone()]);

    let mut other = wanted.clone();
    other.tests = vec![subject("ticket")];
    let elsewhere = rules.change(&made.id, "something else", &other).await;
    assert!(matches!(
        elsewhere.unwrap(),
        RuleOutcome::ChangedElsewhere(there) if there.id == made.id
    ));
    let changed = done(rules.change(&made.id, &made.said, &other).await.unwrap());
    assert!(changed.rule == other && changed.id != made.id);
    // Asked again as if nobody had heard of it: it is found by what it says.
    let again = done(rules.change(&made.id, &made.said, &other).await.unwrap());
    assert_eq!(again.id, changed.id);
    // Whichever way it is said.
    let mut turned = other.clone();
    turned.actions.reverse();
    let again = rules.change(&made.id, &made.said, &turned).await;
    assert_eq!(done(again.unwrap()).id, changed.id);
    let gone = rules.change(&made.id, &made.said, &wanted).await.unwrap();
    assert_eq!(gone, RuleOutcome::Gone);
    for refused in [
        rules.switch(&changed.id, &changed.said, false).await.err(),
        rules.order(&[]).await.err(),
    ] {
        assert_eq!(refused.unwrap().kind(), ErrorKind::Unsupported);
    }
    // Another than the user saw is not deleted.
    let kept = rules.delete(&changed.id, "something else", None).await;
    assert!(
        matches!(kept.unwrap(), RuleOutcome::ChangedElsewhere(there) if there.id == changed.id)
    );
    let kept = rules.delete(&changed.id, &changed.said, Some(false)).await;
    assert!(matches!(kept.unwrap(), RuleOutcome::ChangedElsewhere(_)));
    for _ in 0..2 {
        let deleted = rules.delete(&changed.id, &changed.said, Some(true)).await;
        assert_eq!(deleted.unwrap(), RuleOutcome::Gone);
    }
    assert_eq!(rules.list(&Known::new()).await.unwrap(), []);
}

/// It answers with a filter that has one condition less.
#[tokio::test]
async fn a_condition_google_leaves_out_is_said() {
    let (gmail, client) = start().await;
    let rules = client.rules().unwrap();
    let wanted = rule(
        vec![subject("booking"), RuleTest::WithFiles],
        vec![RuleAction::MarkRead],
    );
    let less = json!({"id": "f9", "criteria": {"subject": "booking"}, "action": {"removeLabelIds": ["UNREAD"]}});
    gmail.fail("POST settings/filters", 1, Fault::Body(less.to_string()));
    let made = rules.create(&wanted, &[], false).await.unwrap();
    assert!(
        matches!(&made, RuleOutcome::Differently(there) if there.rule.tests == [subject("booking")]),
        "{made:?}"
    );
}

/// Google's search passes over such signs, so the filter would catch more than the rule says.
#[test]
fn what_google_would_look_for_without_its_signs_runs_here() {
    let wide = |test: RuleTest| {
        let mut one = rule(vec![test.clone()], vec![RuleAction::MarkRead]);
        let found = rule_obstacles(RulesAt::Google, &one);
        one.tests = vec![subject("x")];
        one.exceptions = vec![test];
        let excepted = rule_obstacles(RulesAt::Google, &one);
        assert_eq!(found.is_empty(), excepted.is_empty());
        if !found.is_empty() {
            assert_eq!(found, [RuleObstacle::NoSuchTest(RuleLine::Test(0))]);
            assert_eq!(excepted, [RuleObstacle::NoSuchTest(RuleLine::Exception(0))]);
        }
        !found.is_empty()
    };
    for word in ["[urgent]", "$100", "-50%", "C++", "Ada & Bob", "Re:"] {
        assert!(wide(subject(word)), "{word}");
        assert!(wide(RuleTest::FromHas(words(&["x", word]))), "{word}");
    }
    for word in [
        "booking",
        "winter training",
        "follow-up",
        "2.5",
        "@example.com",
        "O'Neill",
    ] {
        assert!(!wide(subject(word)), "{word}");
    }
    let person = RulePerson {
        name: String::new(),
        address: "ada+news@example.com".to_owned(),
    };
    assert!(!wide(RuleTest::From(vec![person])));
}

#[tokio::test]
async fn a_label_that_is_gone_makes_no_rule() {
    let (_gmail, client) = start().await;
    let rules = client.rules().unwrap();
    let wanted = rule(
        vec![subject("booking")],
        vec![RuleAction::MoveTo(id("Label_77"))],
    );
    let error = rules.create(&wanted, &[], false).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    let text = rule(
        vec![RuleTest::TextHas(words(&["x"]))],
        vec![RuleAction::MarkRead],
    );
    let error = rules.create(&text, &[], false).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
}

#[tokio::test]
async fn a_filter_that_forwards_is_locked_and_can_be_deleted() {
    let (gmail, client) = start().await;
    let one = gmail.add_filter(&json!({
        "criteria": {"from": "bank@example.com"}, "action": {"forward": "eve@example.net"}
    }));
    let rules = client.rules().unwrap();
    let listed = rules.list(&Known::new()).await.unwrap();
    assert_eq!(listed[0].lock, Some(RuleLock::Forwards));
    assert!(!format!("{listed:?}").contains("eve@"));
    rules.delete(&one, &listed[0].said, None).await.unwrap();
    assert_eq!(rules.list(&Known::new()).await.unwrap(), []);
}
