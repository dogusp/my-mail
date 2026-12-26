use my_mail_core::{AccountKind, AccountSummary, Problem, ProblemReason, RuleAction, RuleLock};

use super::super::mail_data::tests::account;
use super::super::rules_text::tests::{folder, row, rule};
use super::*;

fn no_network() -> Problem {
    Problem {
        reason: ProblemReason::Offline,
        details: String::new(),
    }
}

struct Shown {
    view: RulesView,
    work: AccountSummary,
    home: AccountSummary,
}

/// The page of the first of two accounts, open and still reading.
fn shown() -> Shown {
    let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
    let home = account(AccountKind::Personal, "alex.morgan@example.org");
    let mut view = RulesView::default();
    let accounts = Event::Accounts(vec![work.clone(), home.clone()]);
    assert_eq!(view.apply(&accounts), Some(Vec::new()), "nobody sees it");
    assert_eq!(view.open(), [send(RulesCommand::Open { account: work.id })]);
    Shown { view, work, home }
}

fn page(account: AccountId, server: Option<RulesAt>, rules: Vec<RuleRow>) -> RulesPage {
    RulesPage {
        account,
        server,
        state: RulesState::Ready,
        rules,
        is_offline: false,
        is_forbidden: false,
    }
}

fn told(view: &mut RulesView, event: RulesEvent) -> Vec<Effect> {
    view.apply(&Event::Rules(event)).expect("it is about this")
}

/// Travel and Club at the server, Files on this computer.
fn with_rules(server: Option<RulesAt>) -> Shown {
    let mut shown = shown();
    let at = match server {
        Some(RulesAt::Google) => RuleHome::Google,
        _ => RuleHome::Microsoft,
    };
    let rules = vec![
        row(1, "Travel", at),
        row(2, "Club", at),
        row(3, "Files", RuleHome::Here),
    ];
    let page = page(shown.work.id, server, rules);
    told(&mut shown.view, RulesEvent::Page(Box::new(page)));
    shown
}

fn change(shown: &mut Shown, change: impl FnOnce(&mut RulesPage)) {
    let mut page = shown.view.page.clone().expect("a page");
    change(&mut page);
    told(&mut shown.view, RulesEvent::Page(Box::new(page)));
}

fn titles(view: &RulesView) -> Vec<String> {
    view.lines().into_iter().map(|line| line.title).collect()
}

fn toasts(effects: &[Effect]) -> Vec<(&str, bool)> {
    let toast = |effect: &'_ Effect| matches!(effect, Effect::Tell(_) | Effect::Progress(..));
    effects
        .iter()
        .filter(|effect| toast(effect))
        .map(|effect| match effect {
            Effect::Tell(notice) | Effect::Progress(notice, _) => {
                (notice.text.as_str(), notice.error)
            }
            _ => unreachable!("filtered"),
        })
        .collect()
}

fn id(raw: i64) -> RuleId {
    RuleId::from_raw(raw).expect("a rule's id")
}

#[test]
fn the_page_follows_the_accounts() {
    let mut shown = shown();
    let face = shown.view.face();
    assert_eq!(face.state, "reading");
    assert_eq!((face.account, face.account_titles.len()), (0, 2));
    assert!(!face.can_add);
    assert_eq!(
        shown.view.select_account(1),
        [send(RulesCommand::Open {
            account: shown.home.id
        })]
    );
    assert_eq!(shown.view.select_account(1), [], "it is shown already");
    assert_eq!(shown.view.select_account(7), []);
    // What comes late is about the other account.
    let late = page(shown.work.id, None, vec![row(1, "Travel", RuleHome::Here)]);
    told(&mut shown.view, RulesEvent::Page(Box::new(late)));
    assert_eq!(shown.view.face().state, "reading");
    // The account leaves: the page goes to the first there is.
    let gone = shown
        .view
        .apply(&Event::Accounts(vec![shown.work.clone()]))
        .unwrap();
    assert_eq!(
        gone,
        [send(RulesCommand::Open {
            account: shown.work.id
        })]
    );
    // Opened anew before the page it replaces has gone.
    shown.view.open();
    assert_eq!(shown.view.close(), []);
    assert_eq!(shown.view.close(), [send(RulesCommand::Close)]);
}

#[test]
fn the_page_says_what_there_is() {
    let mut shown = shown();
    let work = shown.work.id;
    let empty = page(work, Some(RulesAt::Microsoft), Vec::new());
    told(&mut shown.view, RulesEvent::Page(Box::new(empty.clone())));
    let face = shown.view.face();
    assert_eq!((face.state, face.can_add), ("none", true));
    assert!(face.page_title.starts_with("No rules for "));
    let offline = no_network;
    let failed = RulesPage {
        state: RulesState::Unavailable(offline()),
        ..empty
    };
    told(&mut shown.view, RulesEvent::Page(Box::new(failed)));
    let face = shown.view.face();
    assert_eq!((face.state, face.notice_kind), ("failed", ""));
    assert_ne!(face.page_note, "");
    assert_eq!(
        shown.view.try_again(),
        [send(RulesCommand::Reload { account: work })]
    );

    // Those known before stay, and the bar says it.
    let mut shown = with_rules(Some(RulesAt::Microsoft));
    change(&mut shown, |page| {
        page.state = RulesState::Unavailable(offline());
    });
    let face = shown.view.face();
    assert_eq!((face.state, face.notice_kind), ("rules", "failed"));
    // Whoever has the account is named.
    change(&mut shown, |page| {
        page.state = RulesState::Unavailable(Problem {
            reason: ProblemReason::NoAnswer,
            details: String::new(),
        });
    });
    for (kind, name) in [
        (AccountKind::WorkOrSchool, "Microsoft"),
        (AccountKind::GoogleWorkspace, "Google"),
        (AccountKind::MailServer, "The server"),
    ] {
        let account = AccountSummary {
            kind,
            ..shown.work.clone()
        };
        shown.view.apply(&Event::Accounts(vec![account]));
        let notice = shown.view.face().notice;
        let words = format!(". {name} didn't answer as expected. Trying again usually helps.");
        assert!(notice.ends_with(&words), "{notice}");
    }
    change(&mut shown, |page| {
        page.state = RulesState::Ready;
        page.is_offline = true;
    });
    assert_eq!(
        shown.view.face().notice,
        "You're offline. Changes to rules at Microsoft are sent when you're back."
    );
    // Rules that run here wait for no server.
    change(&mut shown, |page| page.server = None);
    assert_eq!(shown.view.face().notice_kind, "");
}

#[test]
fn a_company_can_forbid_changes_at_its_server() {
    let mut shown = with_rules(Some(RulesAt::Microsoft));
    change(&mut shown, |page| page.is_forbidden = true);
    let face = shown.view.face();
    assert_eq!((face.notice_kind, face.can_add), ("forbidden", false));
    let lines = shown.view.lines();
    assert!(!lines[0].can_edit && !lines[0].can_switch && !lines[0].can_delete);
    assert!(!lines[0].can_move);
    assert!(
        lines[2].can_edit && lines[2].can_delete,
        "this one runs here"
    );
    assert_eq!(shown.view.switch(0, false), []);
    assert_eq!(shown.view.edit(0), []);
    let said = told(
        &mut shown.view,
        RulesEvent::Forbidden {
            account: shown.work.id,
        },
    );
    assert_eq!(toasts(&said).len(), 1);
    assert!(toasts(&said)[0].1);
}

#[test]
fn what_can_be_done_with_a_rule() {
    let mut shown = with_rules(Some(RulesAt::Microsoft));
    let view = &mut shown.view;
    assert_eq!(
        view.switch(0, false),
        [send(RulesCommand::Switch {
            id: id(1),
            is_on: false
        })]
    );
    assert_eq!(view.switch(0, true), [], "it is on");
    assert_eq!(view.delete(1), [send(RulesCommand::Delete { id: id(2) })]);
    assert_eq!(view.run_now(2), [send(RulesCommand::RunNow { id: id(3) })]);
    for row in [-1, 3] {
        assert_eq!(view.delete(row), []);
        assert_eq!(view.edit(row), []);
        assert_eq!(view.move_row(row, 0), []);
    }
    let edit = view.edit(0);
    assert!(
        matches!(&edit[..], [Effect::Edit(account, (rule, 1), _)]
            if *account == shown.work.id && *rule == id(1)),
        "with its version"
    );
    // One made elsewhere only stands there.
    change(&mut shown, |page| {
        page.rules[0].lock = Some(RuleLock::Forwards);
        page.rules[0].can_delete = false;
        page.rules[0].can_run_now = false;
    });
    let line = &shown.view.lines()[0];
    assert!(line.is_locked && !line.can_switch && !line.can_move && !line.can_edit);
    assert_eq!(shown.view.switch(0, false), []);
    assert_eq!(shown.view.run_now(0), []);
    assert_eq!(shown.view.delete(0), []);
}

#[test]
fn a_moved_rule_is_there_at_once_and_goes_back() {
    let mut shown = with_rules(Some(RulesAt::Microsoft));
    let lines = shown.view.lines();
    assert!(!lines[0].can_move_up && lines[0].can_move_down);
    assert!(
        lines[1].can_move_up && !lines[1].can_move_down,
        "before those that run here"
    );
    assert!(!lines[2].can_move, "the only one here");
    let moved = shown.view.move_row(0, 2);
    assert_eq!(
        moved,
        [
            send(RulesCommand::Move { id: id(1), to: 1 }),
            Effect::Announce("Travel is now second of 3".to_owned()),
        ]
    );
    assert_eq!(titles(&shown.view), ["Club", "Travel", "Files"]);
    assert_eq!(shown.view.move_row(1, 1), []);
    told(&mut shown.view, RulesEvent::Gone);
    assert_eq!(titles(&shown.view), ["Travel", "Club", "Files"]);
    // What the core says next stands.
    shown.view.move_row(0, 1);
    change(&mut shown, |_| {});
    told(&mut shown.view, RulesEvent::Failed(no_network()));
    assert_eq!(titles(&shown.view), ["Club", "Travel", "Files"]);

    let mut google = with_rules(Some(RulesAt::Google));
    assert!(google.view.lines().iter().all(|line| !line.can_move));
    assert_eq!(google.view.move_row(0, 1), []);
}

#[test]
fn the_first_change_at_microsoft_is_asked_about() {
    let mut shown = with_rules(Some(RulesAt::Microsoft));
    let account = shown.work.id;
    shown.view.move_row(0, 1);
    let warn = || RulesEvent::Warn { account };
    assert_eq!(told(&mut shown.view, warn()), [Effect::AskWarning]);
    assert_eq!(titles(&shown.view)[0], "Travel", "it is not moved yet");
    assert_eq!(
        shown.view.answer(true),
        [
            send(RulesCommand::ConfirmWarning { account }),
            send(RulesCommand::Move { id: id(1), to: 1 }),
        ]
    );
    assert_eq!(shown.view.answer(true), [], "answered once");

    shown.view.delete(0);
    told(&mut shown.view, warn());
    assert_eq!(shown.view.answer(false), [Effect::NotSent]);
    assert_eq!(told(&mut shown.view, warn()), [], "nothing was sent");
}

#[test]
fn a_rule_the_server_did_not_take() {
    let mut shown = with_rules(Some(RulesAt::Google));
    change(&mut shown, |page| {
        page.rules[1].problem = Some(RuleProblem::Refused);
    });
    let face = shown.view.face();
    assert_eq!(face.notice_kind, "refused");
    assert_eq!(face.notice, "Google didn't take the rule Club.");
    assert_eq!(
        shown.view.try_again(),
        [send(RulesCommand::TryAgain { id: id(2) })]
    );
    assert!(matches!(
        &shown.view.edit_refused()[..],
        [Effect::Edit(_, (rule, _), _)] if *rule == id(2)
    ));
    change(&mut shown, |page| page.rules[1].problem = None);
    assert_eq!(shown.view.edit_refused(), []);
}

fn save(shown: &mut Shown, also_inbox: bool) {
    let command = RulesCommand::Save {
        account: shown.work.id,
        id: None,
        rule: rule("Travel", vec![RuleAction::MoveTo(folder(3, "Travel"))]),
        also_inbox,
    };
    assert_eq!(shown.view.change(command.clone()), [send(command)]);
}

#[test]
fn a_new_rule_has_one_toast() {
    let mut shown = with_rules(None);
    let account = shown.work.id;
    let saved = |id, is_new| RulesEvent::Saved {
        account,
        id,
        is_new,
    };
    let ran = |id, messages| RulesEvent::Ran {
        id,
        messages,
        step: None,
        unread: 0,
    };
    save(&mut shown, false);
    let said = told(&mut shown.view, saved(id(4), true));
    assert_eq!(toasts(&said), [("Rule made.", false)]);
    // With the messages in the Inbox it waits for what became of them.
    save(&mut shown, true);
    assert_eq!(told(&mut shown.view, saved(id(5), true)), []);
    let other = told(&mut shown.view, ran(id(1), 2));
    assert_eq!(toasts(&other), [("Sorted 2 messages", false)]);
    let said = told(&mut shown.view, ran(id(5), 18));
    assert_eq!(
        toasts(&said),
        [("Rule made. 18 messages moved to Travel", false)]
    );
    assert!(matches!(
        &said[..],
        [Effect::Tell(Notice {
            offer: Some((
                "Undo",
                Offer::Send(Command::Rules(RulesCommand::UndoMade { .. }))
            )),
            ..
        })]
    ));
    // Stopped: the rule is made all the same.
    save(&mut shown, true);
    told(&mut shown.view, saved(id(6), true));
    let said = told(&mut shown.view, RulesEvent::Stopped { id: id(6) });
    assert_eq!(toasts(&said), [("Rule made.", false)]);
    // Another wording of one that is there says nothing.
    save(&mut shown, false);
    assert_eq!(told(&mut shown.view, saved(id(6), false)), []);
    // It was changed elsewhere: a later one is not this one.
    save(&mut shown, false);
    told(
        &mut shown.view,
        RulesEvent::ChangedElsewhere { account, id: id(6) },
    );
    assert_eq!(told(&mut shown.view, saved(id(7), true)), []);
}

#[test]
fn how_far_it_is_is_said_of_many() {
    let mut shown = with_rules(None);
    let running = |messages, percent| RulesEvent::Running {
        id: id(1),
        messages,
        percent,
    };
    assert_eq!(told(&mut shown.view, running(40, 10)), []);
    let first = told(&mut shown.view, running(1240, 38));
    assert_eq!(toasts(&first), [("Sorting 1,240 messages… 38%", false)]);
    assert!(matches!(&first[..], [Effect::Progress(_, true)]));
    let next = told(&mut shown.view, running(1240, 60));
    assert!(matches!(&next[..], [Effect::Progress(_, false)]));
    let stopped = RulesEvent::Stopped { id: id(1) };
    assert_eq!(told(&mut shown.view, stopped), [Effect::ProgressOver]);
    let ran = RulesEvent::Ran {
        id: id(1),
        messages: 0,
        step: None,
        unread: 2,
    };
    let said = told(&mut shown.view, ran);
    assert_eq!(toasts(&said).len(), 1);
    assert!(matches!(
        &said[..],
        [Effect::Tell(Notice { offer: None, .. })]
    ));
}

#[test]
fn a_deleted_rule_can_come_back() {
    let mut shown = with_rules(None);
    let deleted = RulesEvent::Deleted {
        id: id(1),
        name: "Old newsletter".to_owned(),
    };
    let said = told(&mut shown.view, deleted);
    assert_eq!(toasts(&said), [("Deleted the rule Old newsletter", false)]);
    assert!(matches!(
        &said[..],
        [Effect::Tell(Notice {
            offer: Some((
                "Undo",
                Offer::Send(Command::Rules(RulesCommand::UndoDelete { .. }))
            )),
            ..
        })]
    ));
}
