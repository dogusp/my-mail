use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_graph::MailKind;
use proptest::prelude::*;
use serde_json::{Value, json};

use super::super::tests::mailbox;
use super::*;
use crate::error::ErrorKind;

fn list(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn people(addresses: &[&str]) -> Vec<Mailbox> {
    let person = |address: &&str| Mailbox {
        name: String::new(),
        address: (*address).to_owned(),
    };
    addresses.iter().map(person).collect()
}

fn subject(words: &[&str]) -> RuleTest {
    RuleTest::SubjectHas(list(words))
}

fn to_folder(id: &str) -> WishedAction {
    WishedAction::Do(RuleAction::MoveTo(FolderId::from_stored(id).unwrap()))
}

fn labelled(name: &str) -> WishedAction {
    WishedAction::Do(RuleAction::Categorise(list(&[name])))
}

fn wish(tests: Vec<RuleTest>, one_is_enough: bool, exceptions: Vec<RuleTest>) -> RuleWish {
    RuleWish {
        name: String::new(),
        tests,
        one_is_enough,
        exceptions,
        actions: vec![to_folder(ALL_MAIL)],
        stops: false,
    }
}

fn acting(actions: Vec<WishedAction>) -> RuleWish {
    RuleWish {
        actions,
        ..wish(vec![subject(&["booking"])], false, vec![])
    }
}

#[test]
fn conditions_are_said_in_gmails_words() {
    let said = |tests: Vec<RuleTest>, one: bool| criteria_of(&wish(tests, one, vec![])).unwrap();
    // One of each has Gmail's own field.
    let fields = said(
        vec![
            RuleTest::From(people(&["ada@example.com"])),
            RuleTest::SentToHas(list(&["Rowing Club"])),
            subject(&["winter training"]),
            RuleTest::WithFiles,
            RuleTest::Size(Some(5), None),
        ],
        false,
    );
    assert_eq!(fields.from, "ada@example.com");
    assert_eq!(fields.to, "\"Rowing Club\"");
    assert_eq!(fields.subject, "\"winter training\"");
    assert!(fields.has_attachment && fields.query.is_empty());
    assert_eq!(fields.size, Some(FilterSize::Larger(5 * 1024 - 1)));

    let query = |tests, one| said(tests, one).query;
    let from = RuleTest::From(people(&["a@example.com", "b@example.com"]));
    assert_eq!(
        query(vec![from.clone()], false),
        "{from:a@example.com from:b@example.com}"
    );
    assert_eq!(
        query(vec![from, subject(&["x", "OR"])], false),
        "{from:a@example.com from:b@example.com} {subject:x subject:\"OR\"}"
    );
    assert_eq!(
        query(
            vec![
                RuleTest::FromHas(list(&["me"])),
                RuleTest::ToMe(ToMe::ToOrCc)
            ],
            true
        ),
        "{from:\"me\" to:me cc:me}"
    );
    assert_eq!(
        query(vec![RuleTest::ToMe(ToMe::Not)], false),
        "(-to:me -cc:me)"
    );
    assert_eq!(
        query(vec![RuleTest::Size(Some(1), Some(2))], false),
        "(larger:1023 smaller:2049)"
    );
    // One of one is that one.
    assert_eq!(
        said(vec![subject(&["x"]), subject(&["x"])], true).subject,
        "x"
    );
    let but = wish(
        vec![subject(&["x"])],
        false,
        vec![subject(&["y"]), RuleTest::WithFiles],
    );
    assert_eq!(
        criteria_of(&but).unwrap().negated_query,
        "{subject:y has:attachment}"
    );
}

#[test]
fn what_google_cannot_look_for_is_named_by_its_line() {
    let obstacles = |tests, exceptions| criteria_of(&wish(tests, false, exceptions)).unwrap_err();
    let without_words = [
        RuleTest::BodyHas(list(&["x"])),
        RuleTest::SubjectOrBodyHas(list(&["x"])),
        RuleTest::HeadersHave(list(&["x"])),
        RuleTest::InCategory(list(&["x"])),
        RuleTest::OfImportance(Importance::High),
        RuleTest::ToMe(ToMe::Only),
        RuleTest::OfKind(MailKind::Voicemail),
        RuleTest::FlaggedFor("any".to_owned()),
        RuleTest::Size(None, None),
        RuleTest::Size(Some(0), None),
        RuleTest::Size(None, Some(u32::MAX)),
        RuleTest::Size(None, Some(2 * 1024 * 1024)),
        subject(&["say \"hi\""]),
        subject(&["ok", "?!"]),
        subject(&["two\nlines\u{7}"]),
        subject(&[]),
        RuleTest::From(people(&["Ada"])),
        RuleTest::From(people(&["{x}@example.com"])),
    ];
    for test in without_words {
        assert_eq!(
            obstacles(vec![subject(&["y"]), test.clone()], vec![test.clone()]),
            [
                FilterObstacle::NoSuchTest(RuleLine::Test(1)),
                FilterObstacle::NoSuchTest(RuleLine::Exception(0))
            ],
            "{test:?}"
        );
    }
    assert_eq!(obstacles(vec![], vec![]), [FilterObstacle::EveryMessage]);
    let many: Vec<String> = (0..400).map(|number| format!("word{number}")).collect();
    assert_eq!(
        obstacles(vec![RuleTest::SubjectHas(many)], vec![]),
        [FilterObstacle::TooLong]
    );
}

/// The labels of a mailbox with these of the user's, whose ids are given back in the same order.
fn with_labels(gmail: &FakeGmail, names: &[&str]) -> (GmailMailbox, Vec<String>) {
    let ids = names
        .iter()
        .map(|name| gmail.add_label(name).as_str().to_owned())
        .collect();
    (mailbox(gmail), ids)
}

#[tokio::test]
async fn what_is_done_becomes_labels() {
    use RuleAction::{Categorise, CopyTo, Delete, MarkRead, SetImportance};
    let gmail = FakeGmail::start().await;
    let (mailbox, ids) = with_labels(&gmail, &["Travel", "Receipts"]);
    let labels = mailbox.labels().await.unwrap();
    let named = |name: &CategoryName| labels.named(name).pop();
    let action = |actions| action_of(&acting(actions), named, |label| labels.has(label));
    let copy = |id: &str| WishedAction::Do(CopyTo(FolderId::from_stored(id).unwrap()));
    let name = |name: &str| WishedAction::Do(Categorise(list(&[name])));
    let id = |id: &str| LabelId::new(id).unwrap();

    let done = action(vec![
        to_folder(&ids[0]),
        name("travel"),
        WishedAction::Do(MarkRead),
    ])
    .unwrap();
    assert_eq!(done.add, [id(&ids[0])]);
    assert_eq!(done.remove, [id("INBOX"), id("UNREAD")]);
    let done = action(vec![
        WishedAction::Flag,
        copy(&ids[1]),
        WishedAction::Do(SetImportance(Importance::High)),
    ]);
    assert_eq!(
        done.unwrap().add,
        [id("STARRED"), id("IMPORTANT"), id(&ids[1])]
    );
    assert_eq!(
        action(vec![WishedAction::Do(Delete)]).unwrap().add,
        [id("TRASH")]
    );

    let refused = |actions| action(actions).unwrap_err();
    let line = RuleLine::Action;
    assert_eq!(
        refused(vec![
            name("Receipts"),
            WishedAction::Flag,
            to_folder(&ids[0])
        ]),
        [FilterObstacle::OneLabel(vec![line(0), line(2)])]
    );
    assert_eq!(
        refused(vec![
            to_folder(&ids[0]),
            WishedAction::Do(Delete),
            to_folder(ALL_MAIL)
        ]),
        [
            FilterObstacle::SecondPlace(line(1)),
            FilterObstacle::SecondPlace(line(2))
        ]
    );
    assert_eq!(
        refused(vec![to_folder("Label_gone"), name("Nothing")]),
        [
            FilterObstacle::LabelIsGone(line(0)),
            FilterObstacle::LabelIsGone(line(1))
        ]
    );
    assert_eq!(
        refused(vec![
            to_folder("SENT"),
            copy(ALL_MAIL),
            WishedAction::Do(SetImportance(Importance::Low))
        ]),
        [0, 1, 2].map(|at| FilterObstacle::NoSuchAction(line(at)))
    );
    assert_eq!(refused(vec![]), [FilterObstacle::NothingToDo]);
    let stops = RuleWish {
        stops: true,
        ..acting(vec![WishedAction::Flag])
    };
    assert_eq!(
        action_of(&stops, |name| labels.named(name).pop(), |_| true),
        Err(vec![FilterObstacle::NoOrder])
    );
}

#[tokio::test]
async fn a_rule_is_made_once_changed_and_deleted() {
    let gmail = FakeGmail::start().await;
    let (mailbox, ids) = with_labels(&gmail, &["Travel"]);
    let made = acting(vec![labelled("Travel"), to_folder(ALL_MAIL)]);
    // By the label's id it is the same filter.
    let by_id = acting(vec![to_folder(&ids[0])]);
    assert_eq!(
        mailbox.rule_for_google(&by_id).await.unwrap(),
        mailbox.rule_for_google(&made).await.unwrap()
    );
    let draft = mailbox.rule_for_google(&made).await.unwrap().unwrap();
    // The answer is lost, and it is there all the same.
    gmail.fail("POST settings/filters", 1, Fault::LostAnswer);
    let rule = mailbox.create_rule(&draft).await.unwrap();
    assert_eq!(rule.wish.as_ref(), Some(&made));
    let again = mailbox.create_rule(&draft).await.unwrap();
    assert_eq!(again.id(), rule.id());
    assert_eq!(mailbox.rules().await.unwrap(), std::slice::from_ref(&rule));

    // The old one could not be deleted: asked again, it goes on there.
    let wanted = RuleWish {
        tests: vec![subject(&["ferry"])],
        ..made
    };
    let other = mailbox.rule_for_google(&wanted).await.unwrap().unwrap();
    gmail.fail(
        "DELETE settings/filters",
        9,
        Fault::status(503, "backendError"),
    );
    let error = mailbox.change_rule(&rule, &other).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(mailbox.rules().await.unwrap().len(), 2);
    let mut ended = mailbox.change_rule(&rule, &other).await;
    while ended.is_err() {
        ended = mailbox.change_rule(&rule, &other).await;
    }
    let Ok(FilterOutcome::Done(changed)) = ended else {
        panic!("it is there");
    };
    assert_eq!(changed.wish.as_ref(), Some(&wanted));
    assert_eq!(
        mailbox.rules().await.unwrap(),
        std::slice::from_ref(&*changed)
    );
    // And once more, after an answer nobody heard.
    let done = mailbox.change_rule(&rule, &other).await.unwrap();
    assert_eq!(done, FilterOutcome::Done(changed.clone()));

    // What it says already costs nothing and stays the same filter.
    let _ = gmail.take_asked();
    let same = mailbox.change_rule(&changed, &other).await.unwrap();
    assert_eq!(same, FilterOutcome::Done(changed.clone()));
    assert!(gmail.take_asked().iter().all(|asked| asked.method == "GET"));

    mailbox.delete_rule(&changed).await.unwrap();
    mailbox.delete_rule(&changed).await.unwrap();
    assert_eq!(
        mailbox.change_rule(&changed, &draft).await.unwrap(),
        FilterOutcome::Gone
    );
    assert_eq!(mailbox.rules().await.unwrap(), []);
}

#[tokio::test]
async fn a_label_made_meanwhile_is_found_and_one_that_is_gone_is_said() {
    let gmail = FakeGmail::start().await;
    let (mailbox, _) = with_labels(&gmail, &[]);
    assert_eq!(mailbox.rules().await.unwrap(), []);
    let id = gmail.add_label("New").as_str().to_owned();
    let wish = acting(vec![to_folder(&id)]);
    let draft = mailbox.rule_for_google(&wish).await.unwrap().unwrap();
    mailbox.create_rule(&draft).await.unwrap();
    let gone = acting(vec![to_folder("Label_gone")]);
    let obstacles = mailbox.rule_for_google(&gone).await.unwrap().unwrap_err();
    assert_eq!(
        obstacles,
        [FilterObstacle::LabelIsGone(RuleLine::Action(0))]
    );

    let filter = filter(&json!({"addLabelIds": ["Label_gone"], "removeLabelIds": ["INBOX"]}));
    let read = read_filter(filter, &Labels::default());
    assert!(read.label_is_gone);
    assert_eq!(read.wish, Some(gone));
}

/// "Apply the label, skip the Inbox" says the label by its name, whoever made it, and in whichever order it was said here.
#[tokio::test]
async fn a_label_that_takes_mail_out_of_the_inbox_is_read_by_its_name() {
    let gmail = FakeGmail::start().await;
    let (mailbox, ids) = with_labels(&gmail, &["Travel"]);
    let labels = mailbox.labels().await.unwrap();
    let read = |action: Value| {
        let rule = read_filter(filter(&action), &labels);
        assert!(rule.lock.is_none() && !rule.label_is_gone, "{action}");
        rule.wish.unwrap().actions
    };
    let (label, archive) = (labelled("Travel"), to_folder(ALL_MAIL));
    assert_eq!(
        read(json!({"addLabelIds": [ids[0]], "removeLabelIds": ["INBOX"]})),
        [label.clone(), archive.clone()]
    );
    assert_eq!(
        read(json!({"addLabelIds": ["STARRED", ids[0]], "removeLabelIds": ["UNREAD", "INBOX"]})),
        [
            label.clone(),
            archive.clone(),
            WishedAction::Flag,
            WishedAction::Do(RuleAction::MarkRead)
        ]
    );
    assert_eq!(
        read(json!({"addLabelIds": [ids[0]]})),
        std::slice::from_ref(&label)
    );
    assert_eq!(
        read(json!({"removeLabelIds": ["INBOX"]})),
        std::slice::from_ref(&archive)
    );
    for said in [[label.clone(), archive.clone()], [archive, label]] {
        let wish = acting(said.to_vec());
        let draft = mailbox.rule_for_google(&wish).await.unwrap().unwrap();
        let made = mailbox.create_rule(&draft).await.unwrap();
        assert!(draft.is_kept_in(&made));
        let mut there = made.wish.unwrap().actions;
        there.sort_by_key(|action| action != &said[0]);
        assert_eq!(there, said);
    }
    assert_eq!(mailbox.rules().await.unwrap().len(), 1);
}

fn filter(action: &Value) -> Filter {
    let labels = |field: &str| -> Vec<LabelId> {
        let list = action[field].as_array().into_iter().flatten();
        list.map(|id| LabelId::new(id.as_str().unwrap()).unwrap())
            .collect()
    };
    let mut done = FilterAction::default();
    done.add = labels("addLabelIds");
    done.remove = labels("removeLabelIds");
    done.forward = action["forward"].as_str().map(str::to_owned);
    let mut criteria = FilterCriteria::default();
    "booking".clone_into(&mut criteria.subject);
    Filter {
        id: FilterId::new("f1").unwrap(),
        criteria,
        action: done,
    }
}

#[tokio::test]
async fn what_was_made_elsewhere_and_cannot_be_shown_whole_is_locked() {
    let labels = Labels::default();
    let lock = |filter: Filter| {
        let rule = read_filter(filter, &labels);
        assert_eq!(rule.wish.is_none(), rule.lock.is_some());
        rule.lock
    };
    let archive = || filter(&json!({"removeLabelIds": ["INBOX"]}));
    assert_eq!(lock(archive()), None);
    let forwards = json!({"removeLabelIds": ["INBOX"], "forward": "x@example.com"});
    assert_eq!(lock(filter(&forwards)), Some(FilterLock::Forwards));
    for action in [
        json!({"removeLabelIds": ["SPAM"]}),
        json!({"removeLabelIds": ["IMPORTANT"]}),
        json!({"addLabelIds": ["CATEGORY_SOCIAL"]}),
        json!({"addLabelIds": ["Label_1", "Label_2"], "removeLabelIds": ["INBOX"]}),
        json!({"addLabelIds": ["Label_1"], "removeLabelIds": ["INBOX", "SPAM"]}),
        json!({"addLabelIds": ["TRASH"], "removeLabelIds": ["INBOX"]}),
        json!({}),
    ] {
        assert_eq!(lock(filter(&action)), Some(FilterLock::Unknown), "{action}");
    }
    let changes: [fn(&mut FilterCriteria); 14] = [
        |criteria| criteria.from = "a OR b".to_owned(),
        |criteria| criteria.from = "Green Line".to_owned(),
        |criteria| criteria.to = "-ada".to_owned(),
        |criteria| criteria.subject = "\"half".to_owned(),
        |criteria| criteria.query = "holiday".to_owned(),
        |criteria| criteria.query = "from:a OR from:b".to_owned(),
        |criteria| criteria.query = "{from:a from:b".to_owned(),
        |criteria| criteria.query = "from:a)".to_owned(),
        |criteria| criteria.query = "{from:a subject:b}".to_owned(),
        |criteria| criteria.query = "to:ada".to_owned(),
        |criteria| criteria.query = "list:club.example.org".to_owned(),
        |criteria| criteria.negated_query = "from:a from:b".to_owned(),
        |criteria| criteria.size = Some(FilterSize::Larger(5000)),
        |criteria| criteria.size = Some(FilterSize::Smaller(0)),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut filter = archive();
        change(&mut filter.criteria);
        assert_eq!(lock(filter), Some(FilterLock::Unknown), "{at}");
    }
    // Chats are no mail.
    let mut chats = archive();
    chats.criteria.exclude_chats = true;
    assert_eq!(lock(chats), None);

    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let locked = read_filter(filter(&forwards), &labels);
    let draft = acting(vec![WishedAction::Flag]);
    let draft = mailbox.rule_for_google(&draft).await.unwrap().unwrap();
    assert!(mailbox.change_rule(&locked, &draft).await.is_err());
    mailbox.delete_rule(&locked).await.unwrap();
}

#[tokio::test]
async fn a_refusal_and_a_lost_permission_are_said() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let draft = acting(vec![WishedAction::Flag]);
    let draft = mailbox.rule_for_google(&draft).await.unwrap().unwrap();
    for (status, reason, kind) in [
        (400, "invalidArgument", ErrorKind::Other),
        (403, "insufficientPermissions", ErrorKind::PermissionMissing),
    ] {
        gmail.fail("POST settings/filters", 1, Fault::status(status, reason));
        let error = mailbox.create_rule(&draft).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
    }
    assert_eq!(mailbox.rules().await.unwrap(), []);
}

fn any_test() -> impl Strategy<Value = RuleTest> {
    let words = || prop::collection::vec("[a-zA-Zü]{1,6}([ :{}()-][a-z]{1,4})?", 1..4);
    let people_of = || {
        prop::collection::vec("[a-z]{1,6}@example\\.(com|org)", 1..3)
            .prop_map(|all| people(&all.iter().map(String::as_str).collect::<Vec<_>>()))
    };
    prop_oneof![
        words().prop_map(RuleTest::SubjectHas),
        words().prop_map(RuleTest::FromHas),
        words().prop_map(RuleTest::SentToHas),
        words().prop_map(RuleTest::BodyHas),
        people_of().prop_map(RuleTest::From),
        people_of().prop_map(RuleTest::SentTo),
        Just(RuleTest::WithFiles),
        prop::sample::select(vec![
            ToMe::To,
            ToMe::Cc,
            ToMe::ToOrCc,
            ToMe::Only,
            ToMe::Not
        ])
        .prop_map(RuleTest::ToMe),
        (1_u32..500, 500_u32..1_000, 0..3).prop_map(|(least, most, which)| RuleTest::Size(
            (which != 1).then_some(least),
            (which != 2).then_some(most)
        )),
    ]
}

#[test]
fn a_mark_in_front_is_no_operator() {
    for (typed, wanted) in [
        ("ada@example.com", Some("ada@example.com")),
        ("-ada@example.com", Some("\"-ada@example.com\"")),
        ("+ada@example.com", Some("\"+ada@example.com\"")),
        ("_ada@example.com", Some("\"_ada@example.com\"")),
        ("ada-b+c@example.com", Some("ada-b+c@example.com")),
        ("-draft", Some("\"-draft\"")),
        ("or", Some("\"or\"")),
        ("\u{ff2f}\u{ff32}", Some("\"\u{ff2f}\u{ff32}\"")),
        ("Me", Some("\"Me\"")),
        ("from:x", Some("\"from:x\"")),
        ("a \u{201d} b", None),
        ("a \" b", None),
    ] {
        assert_eq!(said(typed).as_deref(), wanted, "{typed}");
    }
    // In Gmail's own field too, and it is read back as the person it is.
    let person = RuleTest::From(people(&["-ada@example.com"]));
    let criteria = criteria_of(&wish(vec![person.clone()], false, vec![])).unwrap();
    assert_eq!(criteria.from, "\"-ada@example.com\"");
    let (tests, _, _) = read_criteria(&criteria).unwrap();
    assert_eq!(tests, [person]);
}

/// Whether a filter leaves chats out stays as somebody chose it, and does not make it another filter.
#[tokio::test]
async fn a_change_keeps_what_the_filter_says_of_chats() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    for excluded in [true, false] {
        let draft = async |action| {
            let draft = acting(vec![action]);
            mailbox.rule_for_google(&draft).await.unwrap().unwrap()
        };
        let old = draft(WishedAction::Flag).await;
        let mut criteria = old.criteria.clone();
        criteria.exclude_chats = excluded;
        let made = mailbox.client.create_filter(&criteria, &old.action).await;
        let id = made.unwrap().id;
        // The same rule: no second one is made.
        assert_eq!(mailbox.create_rule(&old).await.unwrap().filter.id, id);
        let known = mailbox.rules().await.unwrap().pop().unwrap();
        let new = draft(WishedAction::Do(RuleAction::MarkRead)).await;
        mailbox.change_rule(&known, &new).await.unwrap();
        let there = mailbox.client.filters().await.unwrap();
        assert_eq!(there.len(), 1);
        assert_ne!(there[0].id, id);
        assert_eq!(there[0].criteria.exclude_chats, excluded);
        mailbox.client.delete_filter(&there[0].id).await.unwrap();
    }
}

proptest! {
    /// Outside quotation marks there is nothing Gmail could take for more than a word or an address.
    #[test]
    fn whatever_is_typed_stays_text(
        word in "(\\PC{0,3}|[\\x00-\\x20\\x7f]|-|\\+|~|\\*|\"|\u{201c}|\\(|\\)|\\{|\\}|:|from:|OR|AND|AROUND|me|ada@example\\.com| ){0,6}",
    ) {
        let Some(said) = said(&word) else { return Ok(()) };
        prop_assert!(!said.contains(char::is_control));
        if let Some(quoted) = said.strip_prefix('"') {
            let inside = quoted.strip_suffix('"');
            prop_assert!(inside.is_some_and(|inside| !inside.contains('"')), "{}", said);
        } else {
            prop_assert!(said.starts_with(char::is_alphanumeric), "{}", said);
            let is_word = said.chars().all(char::is_alphanumeric);
            let means_more = ["OR", "AND", "AROUND"].contains(&said.as_str())
                || said.eq_ignore_ascii_case("me");
            prop_assert!(!means_more && (is_word || is_address(&said)), "{}", said);
        }
        // It is one piece, and what was typed.
        prop_assert_eq!(pieces(&said).map(|pieces| pieces.len()), Some(1));
        let typed = word.split_whitespace().collect::<Vec<_>>().join(" ");
        prop_assert_eq!(said.trim_matches('"'), typed);
    }

    /// All that anybody types into all the fields of a rule leaves only our own few words outside the quotation marks.
    #[test]
    fn no_word_of_a_rule_becomes_a_part_of_the_search(
        words in prop::collection::vec(
            "(\\PC{0,3}|-|\\+|\"|\\(|\\)|\\{|\\}|:| from:|in:anywhere| OR |label:x|deliveredto:a@b.c| ){1,4}",
            1..4,
        ),
        address in "[a-z\"{}: -]{0,5}@example\\.com( OR from:eve)?",
        one_is_enough in any::<bool>(),
    ) {
        let tests = vec![
            RuleTest::SubjectHas(words.clone()),
            RuleTest::FromHas(words.clone()),
            RuleTest::SentToHas(words),
            RuleTest::From(people(&[&address])),
            RuleTest::SentTo(people(&[&address])),
        ];
        // Each may be refused; what is said of the others has to be harmless.
        let said: Vec<RuleTest> = tests.into_iter().filter(|test| ways(test).is_some()).collect();
        if said.is_empty() {
            return Ok(());
        }
        let criteria = criteria_of(&wish(said.clone(), one_is_enough, said)).unwrap();
        for (is_field, text) in [
            (true, &criteria.from),
            (true, &criteria.to),
            (true, &criteria.subject),
            (false, &criteria.query),
            (false, &criteria.negated_query),
        ] {
            prop_assert_eq!(text.matches('"').count() % 2, 0);
            // Every second part stands in quotation marks.
            let outside: String = text.split('"').step_by(2).collect::<Vec<_>>().join("Q");
            for word in outside.split([' ', '{', '}']).filter(|word| !word.is_empty()) {
                let what = if is_field { word } else {
                    let ours = ["from:", "to:", "cc:", "subject:"].iter().find_map(|field| word.strip_prefix(field));
                    prop_assert!(ours.is_some(), "{} in {}", word, text);
                    ours.unwrap()
                };
                prop_assert!(what.chars().all(char::is_alphanumeric) || is_address(what), "{} in {}", what, text);
                prop_assert!(!["OR", "AND", "AROUND"].contains(&what));
            }
        }
    }

    /// What is made is read back as a rule that is made the same way again, and never as a locked one.
    #[test]
    fn what_is_written_is_read_back(
        tests in prop::collection::vec(any_test(), 1..5),
        exceptions in prop::collection::vec(any_test(), 0..4),
        one_is_enough in any::<bool>(),
    ) {
        let labels = Labels::default();
        let wanted = wish(tests, one_is_enough, exceptions);
        let Ok(criteria) = criteria_of(&wanted) else {
            let mut all = wanted.tests.iter().chain(&wanted.exceptions);
            let has_no_word = all.any(|test| ways(test).is_none());
            prop_assert!(has_no_word);
            return Ok(());
        };
        let action = action_of(&wanted, |name| labels.named(name).pop(), |_| true).unwrap();
        prop_assert_eq!(&action.forward, &None, "nothing here sends mail on");
        let id = FilterId::new("f1").unwrap();
        let rule = read_filter(Filter { id, criteria: criteria.clone(), action }, &labels);
        prop_assert_eq!(rule.lock, None, "{:?}", criteria);
        prop_assert_eq!(criteria_of(&rule.wish.unwrap()).unwrap(), criteria);
    }

    /// Nothing anybody can write into a filter breaks the reader, or is shown as something else.
    #[test]
    fn any_filter_is_read_whole_or_locked(
        from in "[a-z:\"{}() -]{0,12}", query in "(from:|to:|cc:|has:attachment|larger:|[a-z0-9\"{}() -]){0,8}",
        negated in "(subject:|[a-z\"{}() -]){0,6}",
    ) {
        let mut filter = filter(&json!({"addLabelIds": ["STARRED"]}));
        filter.criteria.from = from;
        filter.criteria.query = query;
        filter.criteria.negated_query = negated;
        let criteria = filter.criteria.clone();
        if let Some(wish) = read_filter(filter, &Labels::default()).wish {
            prop_assert_eq!(criteria_of(&wish).unwrap(), criteria);
        }
    }
}
