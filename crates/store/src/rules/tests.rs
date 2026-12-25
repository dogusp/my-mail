use my_mail_model::{DeltaCursor, InternetId, Place, RemoteMessage, RuleTest, Whereabouts};
use proptest::prelude::*;
use rusqlite::Connection;

use super::*;
use crate::actions::{self, queue, steps, transaction};
use crate::folders::{FolderChange, FolderPage};
use crate::mailbox_sync::{MailboxChange, MailboxPage};
use crate::messages::{MessageChange, MessagePage};
use crate::testing::{
    add_account, add_folders, add_messages, database, path, remote_folder, remote_message,
};

const NOW: i64 = 1_700_000_000_000;
const HOUR: i64 = 3_600_000;

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

struct Bench {
    connection: Connection,
    account: AccountId,
    inbox: FolderId,
    travel: FolderId,
}

fn words(word: &str) -> Vec<RuleTest> {
    vec![RuleTest::SubjectHas(vec![word.to_owned()])]
}

fn rule<F>(name: &str, word: &str, actions: Vec<RuleAction<F>>) -> Rule<F> {
    Rule {
        name: name.to_owned(),
        tests: words(word),
        one_is_enough: false,
        exceptions: Vec::new(),
        actions,
        stops: false,
    }
}

fn there(id: &str, name: &str, word: &str, folder: &str) -> ServerRule {
    let rule = rule(
        name,
        word,
        vec![RuleAction::MoveTo(folder.parse::<ServerId>().unwrap())],
    );
    ServerRule {
        id: id.to_owned(),
        name: name.to_owned(),
        said: format!("{word} to {folder}"),
        rule,
        lock: None,
        is_on: true,
        is_broken: false,
        is_folder_gone: false,
    }
}

impl Bench {
    /// An Inbox and "travel" at Microsoft.
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let folders = add_folders(
            &mut connection,
            account,
            vec![
                remote_folder("inbox", FolderRole::Inbox),
                remote_folder("travel", FolderRole::Regular),
                remote_folder("trash", FolderRole::DeletedItems),
            ],
        );
        Self {
            connection,
            account,
            inbox: folders[0],
            travel: folders[1],
        }
    }

    fn at(access: &str) -> Self {
        let bench = Self::new();
        bench
            .connection
            .execute(
                "UPDATE accounts SET provider = 'google', kind = NULL, tenant_id = NULL, object_id = NULL, \
                 identity = 'me', access = ?1",
                [access],
            )
            .unwrap();
        bench
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn moves(&self) -> Vec<RuleAction<RuleFolder>> {
        vec![RuleAction::MoveTo(RuleFolder {
            id: Some(self.travel),
            server: None,
            name: FolderName::new("travel"),
        })]
    }

    fn save(&mut self, at_server: bool, name: &str, word: &str) -> RuleId {
        let rule = rule(name, word, self.moves());
        let account = self.account;
        self.db(|db| save(db, account, None, at_server, rule, at(NOW)))
            .unwrap()
    }

    fn list(&mut self) -> Vec<KeptRule> {
        let account = self.account;
        self.db(|db| list(db, account))
    }

    fn names(&mut self) -> Vec<String> {
        let rules = self.list();
        rules.into_iter().map(|rule| rule.rule.name).collect()
    }

    fn next(&mut self) -> Option<RuleWork> {
        self.next_at(NOW)
    }

    fn next_at(&mut self, now: i64) -> Option<RuleWork> {
        let account = self.account;
        self.db(|db| next(db, account, at(now)))
    }

    fn sent(&mut self, id: RuleId, version: i64, outcome: &RuleSent) -> bool {
        self.db(|db| sent(db, id, version, outcome))
    }

    fn listed(&mut self, rules: &[ServerRule]) -> bool {
        let account = self.account;
        self.db(|db| listed(db, account, rules, at(NOW)))
    }

    fn switch(&mut self, id: RuleId, is_on: bool) {
        assert!(self.db(|db| switch(db, id, is_on, at(NOW))));
    }

    /// A rule the server has.
    fn known(&mut self, id: &str, name: &str) -> RuleId {
        let mut all = vec![there(id, name, name, "travel")];
        let account = self.account.to_string();
        for row in self.db(|db| rows(db, &account)) {
            let (id, ..) = row.server.unwrap();
            all.push(there(&id, &row.name, &row.name, "travel"));
        }
        self.listed(&all);
        let listed = self.list();
        listed
            .iter()
            .find(|rule| rule.rule.name == name)
            .unwrap()
            .id
    }

    fn page(&mut self, folder: FolderId, changes: Vec<MessageChange>) {
        let page = MessagePage {
            changes,
            cursor: DeltaCursor::Done("c".parse().unwrap()),
        };
        messages::apply(&mut self.connection, path(), folder, page, at(NOW)).unwrap();
    }

    fn arrives(&mut self, message: RemoteMessage) {
        let inbox = self.inbox;
        let internet = InternetId::new(&format!("<{}@example.com>", message.subject.as_str()));
        self.page(
            inbox,
            vec![MessageChange::UpsertNamed(message, internet.into())],
        );
    }

    fn waiting(&mut self) -> Vec<String> {
        self.db(|db| {
            db.all(
                "SELECT m.server_id FROM rule_mail JOIN messages AS m ON m.id = message_id ORDER BY m.id",
                [],
                |row| row.get(0),
            )
        })
    }

    fn id(&mut self, server: &str) -> MessageId {
        let id = self.db(|db| {
            db.first(
                "SELECT id FROM messages WHERE server_id = ?1",
                [server],
                |row| row.get::<_, i64>(0),
            )
        });
        MessageId::from_raw(id.unwrap()).unwrap()
    }

    /// These as they are now.
    fn look(&mut self, messages: &[MessageId]) -> RuleLook {
        let account = self.account;
        self.db(|db| {
            let mut mails = Vec::new();
            for id in messages {
                mails.extend(mail(db, id.raw(), 0)?);
            }
            Ok(RuleLook {
                addresses: crate::writing::addresses(db, account)?,
                mails,
            })
        })
    }

    fn did(&mut self, rule: RuleId, server: &[&str]) -> Touched {
        let messages: Vec<MessageId> = server.iter().map(|id| self.id(id)).collect();
        let kept = self.list();
        let kept = kept.iter().find(|kept| kept.id == rule).unwrap();
        let does = [RuleDoes {
            rule,
            actions: mail_actions(&kept.rule).unwrap(),
            messages: messages.clone(),
        }];
        let account = self.account;
        let rules = self.db(|db| sorting(db, account));
        let look = self.look(&messages);
        self.db(|db| did(db, account, &rules, &does, &[], &look, at(NOW)))
            .unwrap()
    }

    fn folder_of(&mut self, server: &str) -> FolderId {
        let id = self.id(server);
        let read = messages::summary(&self.connection, path(), id).unwrap();
        read.unwrap().folder
    }
}

fn kept(saved: RuleSaved) -> RuleId {
    match saved {
        RuleSaved::Kept(id) => id,
        other => panic!("{other:?}"),
    }
}

fn message(server: &str, subject: &str, received: i64) -> RemoteMessage {
    RemoteMessage {
        subject: Subject::new(subject),
        ..remote_message(server, received)
    }
}

fn boxed(rule: ServerRule) -> Box<ServerRule> {
    Box::new(rule)
}

// ----- To the server -----

#[test]
fn a_new_rule_is_made_once() {
    let mut bench = Bench::new();
    let id = bench.save(true, "Travel", "booking");
    let kept = &bench.list()[0];
    assert!(kept.is_on && !kept.is_sent && kept.at_server);
    let Some(RuleWork::Create {
        id: asked,
        version,
        rule,
        before: None,
    }) = bench.next()
    else {
        panic!()
    };
    assert_eq!(asked, id);
    assert_eq!(rule.actions[0].folder().unwrap().as_str(), "travel");
    // The ids of now are noted, my-mail is closed, and it asks again with the same ones.
    bench
        .connection
        .execute("UPDATE rules SET before = '[\"old\"]'", [])
        .unwrap();
    let Some(RuleWork::Create { before, .. }) = bench.next() else {
        panic!()
    };
    assert_eq!(before, Some(vec!["old".to_owned()]));
    // The list has one that may be it: no second row is shown meanwhile.
    bench.listed(&[
        there("old", "Old", "x", "travel"),
        there("new", "Travel", "booking", "travel"),
    ]);
    assert_eq!(bench.names(), ["Old", "Travel"]);
    let made = RuleSent::Done(boxed(there("new", "Travel", "BOOKING", "travel")));
    assert!(bench.sent(id, version, &made));
    assert_eq!(bench.next(), None);
    let rules = bench.list();
    let kept = rules.iter().find(|rule| rule.id == id).unwrap();
    // The user's own spelling stays.
    assert!(kept.is_sent && kept.rule.tests == words("booking"));
}

#[test]
fn what_was_changed_meanwhile_is_sent_too() {
    let mut bench = Bench::new();
    let id = bench.save(true, "Travel", "booking");
    let account = bench.account;
    let other = rule("Travel", "ticket", bench.moves());
    let saved = bench.db(|db| save(db, account, Some(id), true, other, at(NOW)));
    assert_eq!(saved, Some(id));
    // The answer to the first wording comes after the second was written.
    let made = there("r", "Travel", "booking", "travel");
    bench.sent(id, 0, &RuleSent::Done(boxed(made.clone())));
    let Some(RuleWork::Change {
        version,
        server,
        seen,
        rule: wanted,
        ..
    }) = bench.next()
    else {
        panic!()
    };
    assert_eq!((server.as_str(), seen), ("r", made.said));
    assert_eq!(wanted.tests, words("ticket"));
    let now = there("r", "Travel", "ticket", "travel");
    bench.sent(id, version, &RuleSent::Done(boxed(now)));
    assert_eq!(bench.next(), None);
    // Saved as it is: nothing to send.
    let same = rule("Travel", "TICKET", bench.moves());
    bench.db(|db| save(db, account, Some(id), true, same, at(NOW)));
    assert_eq!(bench.next(), None);
}

#[test]
fn a_change_elsewhere_wins_and_is_said() {
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    let account = bench.account;
    let other = rule("Travel", "ticket", bench.moves());
    bench.db(|db| save(db, account, Some(id), true, other, at(NOW)));
    // While it is not sent, the list does not write over it.
    bench.listed(&[there("r", "Theirs", "theirs", "travel")]);
    assert_eq!(bench.names(), ["Travel"]);
    let theirs = there("r", "Theirs", "theirs", "travel");
    bench.sent(id, 1, &RuleSent::ChangedElsewhere(boxed(theirs)));
    let kept = &bench.list()[0];
    assert_eq!(kept.problem, Some(RuleProblem::ChangedElsewhere));
    assert!(kept.rule.name == "Theirs" && kept.is_sent);
    assert_eq!(bench.next(), None);
    // What the server makes of a wish is shown as well.
    let other = rule("Mine", "ticket", bench.moves());
    bench.db(|db| save(db, account, Some(id), true, other, at(NOW)));
    let less = there("r", "Mine", "less", "travel");
    // What was taken over from the server counts as another version, too.
    bench.sent(id, 3, &RuleSent::Differently(boxed(less)));
    let kept = &bench.list()[0];
    assert_eq!(kept.problem, Some(RuleProblem::TakenDifferently));
    assert!(kept.rule.tests == words("less") && kept.is_sent);
}

#[test]
fn a_switch_is_one_wish() {
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    bench.switch(id, false);
    let Some(RuleWork::Switch {
        is_on: false,
        version,
        ..
    }) = bench.next()
    else {
        panic!()
    };
    // Taken back before it was sent: nothing is.
    bench.switch(id, true);
    assert_eq!(bench.next(), None);
    bench.switch(id, false);
    let off = ServerRule {
        is_on: false,
        ..there("r", "Travel", "Travel", "travel")
    };
    // The answer to an older wish: the switch stands as the user left it.
    bench.sent(id, version, &RuleSent::Done(boxed(off.clone())));
    assert!(!bench.list()[0].is_on);
    let kept = bench.next();
    // It was read under another version, so its words are compared once more.
    assert!(matches!(kept, Some(RuleWork::Change { .. })), "{kept:?}");
    bench.sent(id, version + 2, &RuleSent::Done(boxed(off)));
    assert_eq!(bench.next(), None);
}

#[test]
fn a_deletion_waits_for_undo_and_then_goes() {
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    let delete = |bench: &mut Bench| {
        bench
            .connection
            .execute("UPDATE rules SET held_until = ?1", [NOW + 5])
            .unwrap();
    };
    delete(&mut bench);
    assert_eq!(bench.list(), []);
    assert_eq!(bench.next(), None);
    bench
        .connection
        .execute("UPDATE rules SET held_until = NULL", [])
        .unwrap();
    assert_eq!((bench.list().len(), bench.next()), (1, None));
    delete(&mut bench);
    let work = bench.next_at(NOW + 5);
    assert!(matches!(work, Some(RuleWork::Delete { server, .. }) if server == "r"));
    // Read again before the server heard of it: it does not come back.
    bench.listed(&[there("r", "Travel", "Travel", "travel")]);
    assert_eq!(bench.list(), []);
    assert!(bench.sent(id, 0, &RuleSent::Deleted));
    assert_eq!(
        bench
            .connection
            .query_row("SELECT count(*) FROM rules", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(bench.next_at(NOW + 5), None);
    // One the server never had goes by itself.
    bench.save(false, "Here", "x");
    delete(&mut bench);
    assert_eq!(bench.next_at(NOW + 5), None);
    let left = bench.db(|db| db.count("SELECT count(*) FROM rules", []));
    assert_eq!(left, 0);
}

#[test]
fn a_refusal_is_asked_again_only_when_the_user_says_so() {
    let mut bench = Bench::new();
    let id = bench.save(true, "Travel", "booking");
    bench.sent(id, 0, &RuleSent::Refused(RuleProblem::Refused));
    assert_eq!(bench.next(), None);
    assert_eq!(bench.list()[0].problem, Some(RuleProblem::Refused));
    // The others go on.
    let second = bench.save(true, "Work", "report");
    assert!(matches!(bench.next(), Some(RuleWork::Create { id, .. }) if id == second));
    bench.sent(second, 0, &RuleSent::Refused(RuleProblem::Refused));
    bench.db(|db| problem(db, id, None));
    assert!(matches!(bench.next(), Some(RuleWork::Create { id: asked, .. }) if asked == id));
}

#[test]
fn a_rule_waits_for_its_folder_and_says_when_it_is_gone() {
    let mut bench = Bench::new();
    let id = bench.save(true, "Travel", "booking");
    let name = |bench: &Bench, server: &str| {
        bench
            .connection
            .execute(
                "UPDATE folders SET server_id = ?1 WHERE name = 'travel'",
                [server],
            )
            .unwrap();
    };
    name(&bench, "my-mail:new:1");
    assert_eq!(bench.next(), None);
    assert_eq!(bench.list()[0].problem, None);
    // The server made it, under an id of its own: the rule follows the folder.
    name(&bench, "made");
    let Some(RuleWork::Create { rule, .. }) = bench.next() else {
        panic!()
    };
    assert_eq!(rule.actions[0].folder().unwrap().as_str(), "made");
    bench
        .connection
        .execute("DELETE FROM folders WHERE name = 'travel'", [])
        .unwrap();
    assert_eq!(bench.next(), None);
    let kept = &bench.list()[0];
    assert_eq!((kept.id, kept.problem), (id, Some(RuleProblem::FolderGone)));
    assert_eq!(
        kept.rule.actions[0].folder().unwrap().name.as_str(),
        "travel"
    );
}

#[test]
fn an_order_is_sent_when_every_rule_is_there() {
    let mut bench = Bench::new();
    let one = bench.known("1", "One");
    let two = bench.known("2", "Two");
    bench.listed(&[
        there("1", "One", "One", "travel"),
        there("2", "Two", "Two", "travel"),
    ]);
    let three = bench.save(true, "Three", "three");
    assert_eq!(bench.names(), ["One", "Two", "Three"]);
    assert!(bench.db(|db| move_to(db, three, 0)));
    assert!(!bench.db(|db| move_to(db, three, 0)));
    assert!(bench.db(|db| move_to(db, one, 9)));
    assert_eq!(bench.names(), ["Three", "Two", "One"]);
    // The list of the server has the old order still.
    bench.listed(&[
        there("1", "One", "One", "travel"),
        there("2", "Two", "Two", "travel"),
    ]);
    assert_eq!(bench.names(), ["Three", "Two", "One"]);
    assert!(matches!(bench.next(), Some(RuleWork::Create { .. })));
    let made = there("3", "Three", "three", "travel");
    bench.sent(three, 0, &RuleSent::Done(boxed(made)));
    let order = ["3", "2", "1"].map(str::to_owned).to_vec();
    assert_eq!(bench.next(), Some(RuleWork::Order(order)));
    let _ = two;
}

#[test]
fn a_rule_that_is_not_there_holds_no_order_up_and_gets_its_place_later() {
    let mut bench = Bench::new();
    let one = bench.known("1", "One");
    bench.known("2", "Two");
    let ordered = |bench: &mut Bench| {
        let account = bench.account.to_string();
        bench.db(|db| account_flag(db, &account, "to_order", false));
        assert_eq!(bench.next(), None);
    };
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    let new = bench.save(true, "New", "new");
    bench.sent(new, 0, &RuleSent::Refused(RuleProblem::Refused));
    assert!(bench.db(|db| move_to(db, new, 0)));
    assert!(bench.db(|db| move_to(db, one, 1)));
    assert_eq!(bench.names(), ["New", "One", "Two"]);
    assert_eq!(bench.next(), Some(RuleWork::Order(ids(&["1", "2"]))));
    ordered(&mut bench);
    // Tried again and made: the server has it last, and it is wanted first.
    bench.db(|db| problem(db, new, None));
    let Some(RuleWork::Create { version, .. }) = bench.next() else {
        panic!()
    };
    bench.sent(
        new,
        version,
        &RuleSent::Done(boxed(there("3", "New", "new", "travel"))),
    );
    assert_eq!(bench.next(), Some(RuleWork::Order(ids(&["3", "1", "2"]))));
    ordered(&mut bench);
    // One that is the last anyway asks for no order.
    let last = bench.save(true, "Last", "last");
    bench.sent(
        last,
        0,
        &RuleSent::Done(boxed(there("4", "Last", "last", "travel"))),
    );
    assert_eq!(bench.next(), None);
}

#[test]
fn a_locked_rule_is_shown_and_not_written() {
    let mut bench = Bench::new();
    let locked = |lock| ServerRule {
        lock: Some(lock),
        ..there("r", "Boss", "x", "elsewhere")
    };
    bench.listed(&[locked(RuleLock::Forwards)]);
    let kept = bench.list().remove(0);
    assert_eq!(kept.lock, Some(RuleLock::Forwards));
    let folder = kept.rule.actions[0].folder().unwrap();
    assert_eq!(
        (folder.id, folder.server.as_deref()),
        (None, Some("elsewhere"))
    );
    let account = bench.account;
    let mine = rule("Mine", "x", bench.moves());
    let saved = bench.db(|db| save(db, account, Some(kept.id), true, mine, at(NOW)));
    assert_eq!(saved, None);
    // One that sends mail on can be stopped; one that is read-only cannot even be that.
    bench.switch(kept.id, false);
    assert!(matches!(bench.next(), Some(RuleWork::Switch { .. })));
    bench.switch(kept.id, true);
    bench.listed(&[ServerRule {
        said: "now".to_owned(),
        ..locked(RuleLock::ReadOnly)
    }]);
    assert!(!bench.db(|db| switch(db, kept.id, false, at(NOW))));
}

#[test]
fn what_the_server_does_not_let_go_of_is_shown_again() {
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    let refused = RuleSent::Refused(RuleProblem::Refused);
    bench.switch(id, false);
    bench.sent(id, 1, &refused);
    assert!(bench.list()[0].is_on);
    bench.db(|db| problem(db, id, None));
    bench
        .connection
        .execute("UPDATE rules SET held_until = 1", [])
        .unwrap();
    assert!(matches!(bench.next(), Some(RuleWork::Delete { .. })));
    bench.sent(id, 1, &refused);
    let kept = &bench.list()[0];
    assert!(kept.is_on && kept.at_server && kept.problem == Some(RuleProblem::Refused));
    assert_eq!(bench.next(), None);
}

#[test]
fn a_locked_filter_is_never_switched_off() {
    let mut bench = Bench::at("gmail");
    let locked = ServerRule {
        lock: Some(RuleLock::Forwards),
        ..there("f", "", "x", "travel")
    };
    bench.listed(&[locked]);
    let id = bench.list()[0].id;
    assert!(!bench.db(|db| switch(db, id, false, at(NOW))));
    assert_eq!(bench.next(), None);
}

#[test]
fn where_changing_is_not_allowed_the_server_is_right() {
    let mut bench = Bench::new();
    let (one, two) = (bench.known("1", "One"), bench.known("2", "Two"));
    let three = bench.known("3", "Three");
    bench.save(true, "New", "new");
    let here = bench.save(false, "Here", "x");
    let account = bench.account;
    let other = rule("Mine", "mine", bench.moves());
    bench.db(|db| save(db, account, Some(one), true, other, at(NOW)));
    bench.switch(two, false);
    let away = rule("Three", "Three", bench.moves());
    bench.db(|db| save(db, account, Some(three), false, away, at(NOW)));
    bench.db(|db| move_to(db, two, 0));
    bench.db(|db| drop_changes(db, &account.to_string()));
    assert_eq!(bench.next(), None);
    let all = ["1 One", "2 Two", "3 Three"].map(|one| {
        let (id, name) = one.split_once(' ').unwrap();
        there(id, name, name, "travel")
    });
    bench.listed(&all);
    assert_eq!(bench.names(), ["One", "Two", "Three", "Here"]);
    let rules = bench.list();
    assert!(rules.iter().all(|rule| rule.is_on && rule.is_sent));
    assert_eq!(rules[3].id, here);
}

#[test]
fn what_the_server_has_is_taken_over() {
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    assert!(!bench.listed(&[there("r", "Travel", "Travel", "travel")]));
    let changed = ServerRule {
        is_on: false,
        is_broken: true,
        ..there("r", "Trips", "trip", "travel")
    };
    assert!(bench.listed(&[changed]));
    let kept = bench.list().remove(0);
    assert_eq!((kept.id, kept.is_on), (id, false));
    assert!(kept.rule.name == "Trips" && kept.rule.tests == words("trip"));
    assert_eq!(kept.problem, Some(RuleProblem::FolderGone));
    // Gone at the server: gone here, but not what the user is changing.
    let here = bench.save(false, "Here", "x");
    let new = bench.save(true, "New", "x");
    bench.switch(id, true);
    bench.listed(&[]);
    let ids: Vec<RuleId> = bench.list().iter().map(|rule| rule.id).collect();
    assert_eq!(ids, [id, new, here]);
    bench.sent(id, 9, &RuleSent::Gone);
    assert_eq!(bench.names(), ["New", "Here"]);
}

#[test]
fn at_google_a_rule_that_is_off_is_not_there() {
    let mut bench = Bench::at("gmail");
    let id = bench.save(true, "Rowing", "rowing");
    let filter = |id: &str| ServerRule {
        name: String::new(),
        ..there(id, "", "rowing", "travel")
    };
    bench.sent(id, 0, &RuleSent::Done(boxed(filter("f1"))));
    bench.switch(id, false);
    assert!(matches!(bench.next(), Some(RuleWork::Delete { server, .. }) if server == "f1"));
    assert!(bench.sent(id, 1, &RuleSent::Deleted));
    let kept = &bench.list()[0];
    assert!(!kept.is_on && kept.is_sent && kept.rule.name == "Rowing");
    bench.listed(&[]);
    assert_eq!(
        (bench.names(), bench.next()),
        (vec!["Rowing".to_owned()], None)
    );
    // On again; Google does not take it, and the switch goes back.
    bench.switch(id, true);
    assert!(matches!(bench.next(), Some(RuleWork::Create { .. })));
    bench.sent(id, 2, &RuleSent::Refused(RuleProblem::Refused));
    let kept = &bench.list()[0];
    assert!(!kept.is_on && kept.problem == Some(RuleProblem::Refused));
    // Changed on another computer: another filter that says the same is the same rule, with its name.
    bench.switch(id, true);
    bench.sent(id, 3, &RuleSent::Done(boxed(filter("f2"))));
    bench.listed(&[filter("f3")]);
    let kept = &bench.list()[0];
    assert!(kept.id == id && kept.rule.name == "Rowing" && kept.is_sent);
    // A new name is nobody's business but ours.
    let account = bench.account;
    let named = rule("Boats", "rowing", bench.moves());
    bench.db(|db| save(db, account, Some(id), true, named, at(NOW)));
    assert_eq!(
        (bench.names(), bench.next()),
        (vec!["Boats".to_owned()], None)
    );
    assert_eq!(bench.db(|db| waiting(db, &account.to_string())), 0);
}

/// Google knows a label by its id: the filter says the same when the label gets another name, and the rule here says the new one.
#[test]
fn a_rule_at_google_calls_its_label_as_google_does() {
    let mut bench = Bench::at("gmail");
    let labelled = |id: &str, name: &str| {
        let mut rule = there(id, "", "rowing", "travel");
        let given = RuleAction::Categorise(vec![name.to_owned()]);
        rule.rule.actions.insert(0, given);
        // What it says is said by the label's id.
        rule.said = "rowing to label 1".to_owned();
        rule
    };
    let label = |bench: &mut Bench| match &bench.list()[0].rule.actions[..] {
        [RuleAction::Categorise(names), RuleAction::MoveTo(_)] => names.clone(),
        other => panic!("{other:?}"),
    };
    // One that was kept before the label had a name here.
    let mut nameless = labelled("f1", "");
    nameless.rule.actions.remove(0);
    assert!(bench.listed(&[nameless]));
    let id = bench.list()[0].id;
    assert!(bench.listed(&[labelled("f1", "Boats")]));
    assert_eq!(label(&mut bench), ["Boats"]);
    assert!(bench.listed(&[labelled("f1", "Rowing")]));
    assert_eq!(label(&mut bench), ["Rowing"]);
    assert_eq!(bench.list()[0].id, id);
    // The same in other letters is no news, and what is there already neither.
    let version = bench.list()[0].version;
    assert!(!bench.listed(&[labelled("f1", "ROWING")]));
    // One that is gone has no name any more: ours stays, and it is told.
    let mut gone = labelled("f1", "");
    gone.rule.actions.remove(0);
    gone.is_broken = true;
    gone.is_folder_gone = true;
    assert!(bench.listed(&[gone]));
    assert_eq!(label(&mut bench), ["Rowing"]);
    let kept = bench.list().remove(0);
    assert_eq!(kept.problem, Some(RuleProblem::FolderGone));
    assert_eq!(kept.version, version);

    // What the user wants of it and Google has not heard of yet is not written over.
    let mut bench = Bench::at("gmail");
    bench.listed(&[labelled("f1", "Boats")]);
    let (account, id) = (bench.account, bench.list()[0].id);
    let mut wanted = bench.list()[0].rule.clone();
    wanted.tests = words("ferry");
    bench.db(|db| save(db, account, Some(id), true, wanted, at(NOW)));
    bench.listed(&[labelled("f1", "Rowing")]);
    assert_eq!(bench.list()[0].rule.tests, words("ferry"));
    assert_eq!(label(&mut bench), ["Boats"]);
}

/// The server's answer to a deletion comes after the user took the wish back.
#[test]
fn a_rule_wanted_again_while_it_is_deleted_is_made_anew() {
    // Undo at Microsoft.
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    let account = bench.account;
    let undo = |bench: &mut Bench| {
        bench
            .connection
            .execute("UPDATE rules SET held_until = 1", [])
            .unwrap();
        assert!(matches!(bench.next(), Some(RuleWork::Delete { .. })));
        let back = "UPDATE rules SET held_until = NULL, version = version + 1";
        bench.connection.execute(back, []).unwrap();
    };
    undo(&mut bench);
    assert!(bench.sent(id, 0, &RuleSent::Deleted));
    assert!(matches!(bench.next(), Some(RuleWork::Create { id: made, .. }) if made == id));
    assert_eq!(bench.db(|db| waiting(db, &account.to_string())), 1);
    // One that can't be written can't be made again either, and that is said.
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    bench
        .connection
        .execute(
            "UPDATE rules SET lock = ?1",
            [lock_column(RuleLock::Forwards)],
        )
        .unwrap();
    undo(&mut bench);
    assert!(!bench.sent(id, 0, &RuleSent::Deleted));
    assert_eq!(bench.list(), []);
    // Off and on again at Google.
    let mut bench = Bench::at("gmail");
    let id = bench.save(true, "Rowing", "rowing");
    bench.sent(
        id,
        0,
        &RuleSent::Done(boxed(there("f1", "", "rowing", "travel"))),
    );
    bench.switch(id, false);
    assert!(matches!(bench.next(), Some(RuleWork::Delete { .. })));
    bench.switch(id, true);
    assert!(bench.sent(id, 1, &RuleSent::Deleted));
    assert_eq!(bench.names(), ["Rowing"]);
    assert!(matches!(bench.next(), Some(RuleWork::Create { id: made, .. }) if made == id));
}

#[test]
fn a_rule_that_moves_to_this_computer_leaves_the_server() {
    let mut bench = Bench::new();
    let id = bench.known("r", "Travel");
    let account = bench.account;
    let here = rule("Travel", "Travel", bench.moves());
    bench.db(|db| save(db, account, Some(id), false, here, at(NOW)));
    let waits = bench.db(|db| waiting(db, &account.to_string()));
    assert_eq!(waits, 1);
    assert!(matches!(bench.next(), Some(RuleWork::Delete { .. })));
    assert!(bench.sent(id, 1, &RuleSent::Deleted));
    assert_eq!(bench.next(), None);
    let kept = &bench.list()[0];
    assert!(!kept.at_server && kept.is_on && kept.is_sent);
    assert_eq!(kept.since.unix_millis(), NOW - GRACE);
}

// ----- New mail -----

#[test]
fn only_new_mail_waits_and_only_for_a_rule_here() {
    let mut bench = Bench::new();
    bench.arrives(message("before", "1", NOW - HOUR));
    bench.save(true, "There", "x");
    bench.arrives(message("server", "2", NOW));
    assert_eq!(bench.waiting(), Vec::<String>::new());

    let rule = bench.save(false, "Here", "x");
    // The newest mail is of NOW, so what is a little older may still come; what is there has had its chance.
    bench.arrives(message("late", "3", NOW - GRACE / 2));
    bench.arrives(message("old", "4", NOW - HOUR));
    bench.arrives(RemoteMessage {
        draft: true,
        ..message("draft", "5", NOW + 1)
    });
    let travel = bench.travel;
    add_messages(
        &mut bench.connection,
        travel,
        vec![message("sorted", "6", NOW + 2)],
    );
    bench.arrives(message("new", "7", NOW + 3));
    // The page again, as after a restart.
    bench.arrives(message("new", "7", NOW + 3));
    assert_eq!(bench.waiting(), ["late", "new"]);
    // Switched off, nothing waits; what came meanwhile is not looked at when it is on again.
    bench.switch(rule, false);
    bench.arrives(message("meanwhile", "8", NOW + HOUR));
    bench.switch(rule, true);
    bench.arrives(message("meanwhile", "8", NOW + HOUR));
    bench.arrives(message("after", "9", NOW + HOUR + 1));
    assert_eq!(bench.waiting(), ["late", "new", "after"]);
}

#[test]
fn a_rule_acts_once_and_whole() {
    let mut bench = Bench::new();
    let rule = bench.save(false, "Here", "x");
    bench.arrives(message("a", "x", NOW));
    let touched = bench.did(rule, &["a"]);
    assert_eq!(touched.messages.len(), 1);
    assert_eq!(bench.waiting(), Vec::<String>::new());
    let folder = |bench: &mut Bench| {
        let id = bench.id("a");
        let read = messages::summary(&bench.connection, path(), id).unwrap();
        read.unwrap().folder
    };
    assert_eq!(folder(&mut bench), bench.travel);
    // It is no step of the user's.
    assert!(bench.db(|db| actions::undo(db, None)).is_none());
    // Somebody puts it back, and it is not taken away again.
    let changes = vec![MessageChange::Upsert(message("a", "x", NOW))];
    let inbox = bench.inbox;
    bench.page(inbox, changes);
    assert_eq!(bench.waiting(), Vec::<String>::new());
    // Asked again for one that had its turn: nothing.
    let id = bench.id("a");
    let does = [RuleDoes {
        rule,
        actions: vec![MailAction::Delete],
        messages: vec![id],
    }];
    let account = bench.account;
    let rules = bench.db(|db| sorting(db, account));
    let look = bench.look(&[id]);
    let touched = bench.db(|db| did(db, account, &rules, &does, &[], &look, at(NOW)));
    assert!(touched.unwrap().is_empty());
}

/// A text nobody could read is noted with the turn of its message, and not when that waits to be looked at again.
#[test]
fn an_unread_text_is_noted_in_the_same_step() {
    let mut bench = Bench::new();
    let first = bench.save(false, "Here", "x");
    bench.save(false, "Second", "z");
    bench.arrives(message("a", "x", NOW));
    let (account, id) = (bench.account, bench.id("a"));
    let look = bench.look(&[id]);
    let done = bench.db(|db| did(db, account, &[], &[], &[first], &look, at(NOW)));
    assert!(done.is_none(), "by other rules than those of now");
    let problems = |bench: &mut Bench| -> Vec<_> {
        let rules = bench.list();
        rules.iter().map(|rule| rule.problem).collect()
    };
    assert_eq!(problems(&mut bench), [None, None]);
    assert_eq!(bench.waiting(), ["a"]);
    let rules = bench.db(|db| sorting(db, account));
    let done = bench.db(|db| did(db, account, &rules, &[], &[first], &look, at(NOW)));
    assert!(done.is_some_and(|touched| touched.is_empty()));
    assert_eq!(problems(&mut bench), [Some(RuleProblem::TextUnread), None]);
    assert_eq!(bench.waiting(), Vec::<String>::new());
}

/// What the user or the server changed about a message while it was looked at. A rule that deletes may have excepted it.
#[test]
fn nothing_is_done_to_a_message_on_old_knowledge() {
    /// What changes, and how.
    type Change = (&'static str, fn(&mut Bench));
    fn acts(bench: &mut Bench, action: MailAction) {
        let id = bench.id("a");
        bench.db(|db| rule_step(db, &[id], &[action], None, at(NOW)));
    }
    fn hears(bench: &mut Bench, change: fn(&mut RemoteMessage)) {
        let mut now = message("a", "x", NOW);
        change(&mut now);
        let inbox = bench.inbox;
        bench.page(inbox, vec![MessageChange::Upsert(now)]);
    }
    let changes: [Change; 9] = [
        ("a category", |bench| {
            let add = vec![CategoryName::new("Keep").unwrap()];
            let remove = Vec::new();
            acts(bench, MailAction::Categories { add, remove });
        }),
        ("a flag", |bench| {
            acts(bench, MailAction::Flag(my_mail_model::FlagChange::Set));
        }),
        ("unread", |bench| acts(bench, MailAction::Read(false))),
        ("a category elsewhere", |bench| {
            hears(bench, |now| {
                now.categories = vec![CategoryName::new("Keep").unwrap()];
            });
        }),
        ("its importance", |bench| {
            hears(bench, |now| now.importance = Importance::High);
        }),
        ("files", |bench| {
            hears(bench, |now| now.has_attachments = true);
        }),
        ("its subject", |bench| {
            hears(bench, |now| now.subject = Subject::new("Keep"));
        }),
        ("its text", |bench| {
            let raise =
                "UPDATE messages SET body_revision = body_revision + 1 WHERE server_id = 'a'";
            bench.connection.execute(raise, []).unwrap();
        }),
        ("an address of the account", |bench| {
            let add = "INSERT INTO account_addresses (account_id, address_key) VALUES (?1, 'too@example.com')";
            let account = bench.account.to_string();
            bench.connection.execute(add, [account]).unwrap();
        }),
    ];
    for (what, change) in changes {
        let mut bench = Bench::new();
        let rule = bench.save(false, "Here", "x");
        bench.arrives(message("a", "x", NOW));
        bench.arrives(message("b", "x", NOW + 1));
        let (account, a, b) = (bench.account, bench.id("a"), bench.id("b"));
        let does = [RuleDoes {
            rule,
            actions: vec![MailAction::Delete],
            messages: vec![a, b],
        }];
        let stamps = bench.db(|db| sorting(db, account));
        let look = bench.look(&[a, b]);
        change(&mut bench);
        let is_one = !what.contains("address");

        // Run by the user: all of it is one step, so nothing is done yet.
        let ran = bench.db(|db| run(db, stamps[0], &look, &[MailAction::Delete], at(NOW)));
        let again = if is_one { vec![a] } else { vec![a, b] };
        assert_eq!(ran, RuleRun::LookAgain(again), "{what}");
        assert_eq!(bench.folder_of("b"), bench.inbox, "{what}");

        let done = bench.db(|db| did(db, account, &stamps, &does, &[], &look, at(NOW)));
        assert_eq!(done.is_some(), is_one, "{what}");
        assert_eq!(bench.folder_of("a"), bench.inbox, "{what}: it was deleted");
        assert_eq!(bench.folder_of("b") == bench.inbox, !is_one, "{what}");
        let left: &[&str] = if is_one { &["a"] } else { &["a", "b"] };
        assert_eq!(bench.waiting(), left, "{what}: it is looked at again");
        // By what is known now it has its turn.
        let look = bench.look(&[a, b]);
        let done = bench.db(|db| did(db, account, &stamps, &[], &[], &look, at(NOW)));
        assert!(done.is_some(), "{what}");
        assert_eq!(bench.waiting(), Vec::<String>::new(), "{what}");
    }
}

/// Put away while it was looked at, or deleted for good: it is where somebody wants it, and had its turn.
#[test]
fn a_message_that_was_put_away_meanwhile_stays_there() {
    let mut bench = Bench::new();
    let rule = bench.save(false, "Here", "x");
    bench.arrives(message("a", "x", NOW));
    bench.arrives(message("b", "x", NOW + 1));
    let (account, a, b) = (bench.account, bench.id("a"), bench.id("b"));
    let stamps = bench.db(|db| sorting(db, account));
    let look = bench.look(&[a, b]);
    let travel = bench.travel;
    bench.db(|db| rule_step(db, &[a], &[MailAction::MoveTo(travel)], None, at(NOW)));
    let gone = MessageChange::Remove("b".parse().unwrap());
    let inbox = bench.inbox;
    bench.page(inbox, vec![gone]);
    let ran = bench.db(|db| run(db, stamps[0], &look, &[MailAction::Delete], at(NOW)));
    assert_eq!(ran, RuleRun::Done(Box::default()));
    let does = [RuleDoes {
        rule,
        actions: vec![MailAction::Delete],
        messages: vec![a, b],
    }];
    let done = bench.db(|db| did(db, account, &stamps, &does, &[], &look, at(NOW)));
    assert!(done.unwrap().is_empty());
    assert_eq!(bench.folder_of("a"), travel);
    assert_eq!(bench.waiting(), Vec::<String>::new());
}

/// Looking at a message can take seconds, and the user goes on meanwhile. What the rules said then is nothing by now.
#[test]
fn a_rule_that_changed_since_the_look_does_nothing() {
    let changes: [fn(&mut Bench, RuleId); 7] = [
        // Other words, to the server, off, deleted, its folder into the bin, a new one, another order.
        |bench, id| {
            let (account, other) = (bench.account, rule("Here", "other", bench.moves()));
            bench.db(|db| save(db, account, Some(id), false, other, at(NOW)));
        },
        |bench, id| {
            let (account, other) = (bench.account, rule("Here", "x", bench.moves()));
            bench.db(|db| save(db, account, Some(id), true, other, at(NOW)));
        },
        |bench, id| bench.switch(id, false),
        |bench, id| {
            let hold = "UPDATE rules SET held_until = 1 WHERE id = ?1";
            bench.connection.execute(hold, [id.raw()]).unwrap();
        },
        |bench, _| {
            let travel = bench.travel;
            assert!(bench.db(|db| actions::delete_folder(db, travel)).is_ok());
        },
        |bench, _| {
            bench.save(false, "New", "y");
        },
        |bench, id| {
            assert!(bench.db(|db| move_to(db, id, 1)));
        },
    ];
    for (which, change) in changes.into_iter().enumerate() {
        let mut bench = Bench::new();
        let first = bench.save(false, "Here", "x");
        bench.save(false, "Second", "z");
        bench.arrives(message("a", "x", NOW));
        let (account, id) = (bench.account, bench.id("a"));
        let rules = bench.db(|db| sorting(db, account));
        let does = [RuleDoes {
            rule: first,
            actions: vec![MailAction::Delete],
            messages: vec![id],
        }];
        let look = bench.look(&[id]);
        change(&mut bench, first);
        let done = bench.db(|db| did(db, account, &rules, &does, &[], &look, at(NOW)));
        assert!(done.is_none(), "{which}");
        assert_eq!(bench.folder_of("a"), bench.inbox, "{which}");
        assert_eq!(bench.waiting(), ["a"], "{which}: it is looked at again");
        // By the rules of now it has its turn.
        let rules = bench.db(|db| sorting(db, account));
        let done = bench.db(|db| did(db, account, &rules, &[], &[], &look, at(NOW)));
        assert!(done.is_some_and(|touched| touched.is_empty()));
        assert_eq!(bench.waiting(), Vec::<String>::new());
    }
}

#[test]
fn a_run_ends_when_the_rule_is_another_one() {
    let mut bench = Bench::new();
    let id = bench.save(false, "Here", "x");
    bench.arrives(message("a", "x", NOW));
    let (account, mail) = (bench.account, bench.id("a"));
    let seen = bench.list()[0].stamp();
    let other = rule("Here", "other", bench.moves());
    bench.db(|db| save(db, account, Some(id), false, other, at(NOW)));
    let actions = [MailAction::Delete];
    let look = bench.look(&[mail]);
    let mut go = |stamp| bench.db(|db| run(db, stamp, &look, &actions, at(NOW)));
    assert_eq!(go(seen), RuleRun::OtherRule);
    assert_eq!(bench.folder_of("a"), bench.inbox);
    let now = bench.list()[0].stamp();
    let mut go = |stamp| bench.db(|db| run(db, stamp, &look, &actions, at(NOW)));
    assert!(matches!(go(now), RuleRun::Done(acted) if acted.done.is_some()));
    bench.db(|db| db.run("DELETE FROM rules", []).map(|_| ()));
    let ran = bench.db(|db| run(db, now, &look, &actions, at(NOW)));
    assert_eq!(ran, RuleRun::OtherRule);
}

/// A deleted folder is still there, in the bin: mail put into it would be deleted with it.
#[test]
fn a_folder_in_the_bin_is_gone_until_it_comes_back() {
    let mut bench = Bench::at("imap");
    let account = bench.account;
    let travel = bench.travel;
    let trash = "SELECT id FROM folders WHERE role = 'deleted_items'";
    let trash = bench.connection.query_row(trash, [], |row| row.get(0));
    let trash = FolderId::from_raw(trash.unwrap()).unwrap();
    let mut deep = remote_folder("deep", FolderRole::Regular);
    deep.parent = Some("travel".parse().unwrap());
    let deep = add_folders(&mut bench.connection, account, vec![deep])[0];
    let to = |id| {
        vec![RuleAction::MoveTo(RuleFolder {
            id: Some(id),
            server: None,
            name: FolderName::new("before"),
        })]
    };
    for (name, id) in [("Top", travel), ("Deep", deep), ("Bin", trash)] {
        let rule = rule(name, "x", to(id));
        bench.db(|db| save(db, account, None, false, rule, at(NOW)));
    }
    let problems = |bench: &mut Bench| -> Vec<_> {
        let rules = bench.list();
        rules.into_iter().map(|rule| rule.problem).collect()
    };
    assert_eq!(problems(&mut bench), [None, None, None]);
    let acted = bench
        .db(|db| actions::delete_folder(db, travel))
        .ok()
        .unwrap();
    assert!(acted.done.is_some());
    let gone = Some(RuleProblem::FolderGone);
    // Deleted Items itself is a place like any other.
    assert_eq!(problems(&mut bench), [gone, gone, None]);
    let rules = bench.list();
    assert!(rules[0].is_on && rules[0].is_folder_gone());
    assert_eq!(
        rules[0].rule.folders().next().unwrap().name.as_str(),
        "travel"
    );
    assert!(bench.db(|db| actions::undo(db, None)).is_some());
    assert_eq!(problems(&mut bench), [None, None, None]);
}

/// At Microsoft the server goes on putting mail into the deleted folder. Nobody is told that it stays in the Inbox.
#[test]
fn a_rule_at_the_server_says_that_its_folder_is_in_the_bin() {
    let mut bench = Bench::new();
    let (account, travel) = (bench.account, bench.travel);
    let known = bench.known("r", "Travel");
    let new = bench.save(true, "New", "new");
    let other = rule("Travel", "ticket", bench.moves());
    bench.db(|db| save(db, account, Some(known), true, other, at(NOW)));
    assert!(bench.db(|db| actions::delete_folder(db, travel)).is_ok());
    let problem = |bench: &mut Bench, id| {
        let rules = bench.list();
        rules.iter().find(|rule| rule.id == id).unwrap().problem
    };
    assert_eq!(problem(&mut bench, known), Some(RuleProblem::FolderInBin));
    assert_eq!(problem(&mut bench, new), Some(RuleProblem::FolderGone));
    // Nothing is written with such a folder in it, and once it is back everything is.
    assert_eq!(bench.next(), None);
    assert!(bench.db(|db| actions::undo(db, None)).is_some());
    assert_eq!(problem(&mut bench, known), None);
    assert_eq!(problem(&mut bench, new), None);
    assert!(matches!(bench.next(), Some(RuleWork::Change { id, .. }) if id == known));
    // Off or deleted is still possible while it lies there.
    assert!(bench.db(|db| actions::delete_folder(db, travel)).is_ok());
    let hold = "UPDATE rules SET held_until = 1 WHERE id = ?1";
    bench.connection.execute(hold, [known.raw()]).unwrap();
    assert!(matches!(bench.next(), Some(RuleWork::Delete { id, .. }) if id == known));
}

/// A rule that is to run here, or to be deleted, was changed in Outlook since the user saw it.
#[test]
fn what_nobody_saw_is_not_deleted() {
    for is_moved in [true, false] {
        let mut bench = Bench::new();
        bench.known("other", "Other");
        let id = bench.known("r", "Travel");
        let account = bench.account;
        if is_moved {
            let here = rule("Travel", "mine", bench.moves());
            bench.db(|db| save(db, account, Some(id), false, here, at(NOW)));
        } else {
            let hold = "UPDATE rules SET held_until = 1 WHERE id = ?1";
            bench.connection.execute(hold, [id.raw()]).unwrap();
        }
        let Some(RuleWork::Delete {
            version,
            seen,
            seen_on,
            ..
        }) = bench.next()
        else {
            panic!()
        };
        assert_eq!(seen, there("r", "Travel", "Travel", "travel").said);
        // Off in Outlook is no reason to keep a rule the user deleted, but one not to run it here.
        assert_eq!(seen_on, is_moved.then_some(true));
        let theirs = there("r", "Theirs", "theirs", "travel");
        assert!(bench.sent(id, version, &RuleSent::ChangedElsewhere(boxed(theirs))));
        let rules = bench.list();
        let kept = rules.iter().find(|rule| rule.id == id).unwrap();
        assert!(kept.at_server && kept.is_sent && kept.rule.name == "Theirs");
        assert_eq!(kept.problem, Some(RuleProblem::ChangedElsewhere));
        assert_eq!(bench.next(), None, "nothing deletes it afterwards");
    }
}

/// Neither rule nor mail goes round: a rule that puts mail into the Inbox, and two that send it to and fro.
#[test]
fn no_rules_move_a_message_in_a_circle() {
    let mut bench = Bench::at("imap");
    let account = bench.account;
    let inbox = vec![RuleAction::MoveTo(RuleFolder {
        id: Some(bench.inbox),
        server: None,
        name: FolderName::new("inbox"),
    })];
    let back = rule("Back", "x", inbox);
    let back = bench
        .db(|db| save(db, account, None, false, back, at(NOW)))
        .unwrap();
    let away = bench.save(false, "Away", "x");
    bench.arrives(message("1", "x", NOW));
    bench.did(back, &["1"]);
    assert_eq!(bench.waiting(), Vec::<String>::new());
    // Another computer moves it out and in, each time with a new id, as such servers do.
    for turn in 2..6 {
        let old = (turn - 1).to_string();
        let folder = bench.folder_of(&old);
        bench.page(folder, vec![MessageChange::Remove(old.parse().unwrap())]);
        bench.arrives(message(&turn.to_string(), "x", NOW));
        assert_eq!(bench.waiting(), Vec::<String>::new(), "{turn}");
    }
    // Both had their turn: neither the one nor the other touches it again.
    let done = bench.did(away, &["5"]);
    assert!(done.is_empty(), "{done:?}");
}

/// The user moves a message while the rules look at it, which takes seconds when its text has to come first.
#[test]
fn what_left_the_inbox_meanwhile_stays_where_it_is() {
    let mut bench = Bench::new();
    let rule = bench.save(false, "Here", "x");
    bench.arrives(message("a", "x", NOW));
    let id = bench.id("a");
    let trash = bench.db(|db| {
        db.first("SELECT id FROM folders WHERE name = 'trash'", [], |row| {
            row.get::<_, i64>(0)
        })
    });
    let trash = FolderId::from_raw(trash.unwrap()).unwrap();
    let put_away = vec![MessageChange::Upsert(message("a", "x", NOW))];
    bench.page(trash, put_away);
    assert_eq!(bench.waiting(), ["a"]);
    let touched = bench.did(rule, &["a"]);
    assert!(touched.is_empty(), "{touched:?}");
    let read = messages::summary(&bench.connection, path(), id).unwrap();
    assert_eq!(read.unwrap().folder, trash);
    assert_eq!(bench.waiting(), Vec::<String>::new());
}

#[test]
fn what_fails_of_a_rule_is_said_at_the_rule() {
    let mut bench = Bench::new();
    let rule = bench.save(false, "Here", "x");
    bench.arrives(message("a", "x", NOW));
    bench.did(rule, &["a"]);
    let account = bench.account.to_string();
    let Some(queue::Work::Messages(work)) = bench.db(|db| queue::next(db, &account, at(NOW)))
    else {
        panic!()
    };
    let refused = queue::Sent::Refused(my_mail_model::FailureReason::Refused, None);
    let report: Vec<_> = work
        .into_iter()
        .map(|work| {
            let outcomes = vec![refused.clone(); work.sends.len()];
            (work, outcomes)
        })
        .collect();
    bench.db(|db| queue::sent(db, &report, None, at(NOW), &mut Touched::default()));
    assert_eq!(bench.db(steps::failures), []);
    assert_eq!(bench.list()[0].problem, Some(RuleProblem::ChangeRefused));
}

#[test]
fn the_user_can_take_back_a_run_they_asked_for() {
    let mut bench = Bench::new();
    let rule = bench.save(false, "Here", "x");
    for (id, subject) in [("a", "1"), ("b", "2")] {
        bench.arrives(message(id, subject, NOW));
    }
    let messages = vec![bench.id("a"), bench.id("b")];
    let mut actions = mail_actions(&bench.list()[0].rule).unwrap();
    actions.extend([
        MailAction::Read(true),
        MailAction::Flag(my_mail_model::FlagChange::Set),
    ]);
    let acted = bench.db(|db| actions::rule_step(db, &messages, &actions, None, at(NOW)));
    let done = acted.done.unwrap();
    // Two messages, though each was moved and flagged.
    assert!(done.undo && done.messages == 2);
    assert!(matches!(done.kind, my_mail_model::ActionKind::Move { .. }));
    let undone = bench.db(|db| actions::undo(db, None)).unwrap();
    assert_eq!(undone.messages, 2);
    let _ = rule;
}

#[test]
fn copying_and_importance_cannot_be_done_here() {
    let folder = |id| RuleFolder {
        id,
        server: None,
        name: FolderName::new("x"),
    };
    let known = FolderId::from_raw(3);
    let one = |action| mail_actions(&rule("n", "x", vec![action]));
    assert_eq!(one(RuleAction::CopyTo(folder(known))), None);
    assert_eq!(one(RuleAction::SetImportance(Importance::High)), None);
    assert_eq!(one(RuleAction::MoveTo(folder(None))), None);
    assert_eq!(
        one(RuleAction::MoveTo(folder(known))),
        Some(vec![MailAction::MoveTo(known.unwrap())])
    );
    let names = |names: &[&str]| {
        RuleAction::<RuleFolder>::Categorise(names.iter().map(|name| (*name).to_owned()).collect())
    };
    let Some(all) = mail_actions(&rule("n", "x", vec![names(&["A", "b"]), names(&["a"])])) else {
        panic!()
    };
    assert!(matches!(&all[..], [MailAction::Categories { add, .. }] if add.len() == 2));
}

// ----- Any history -----

#[derive(Debug, Clone)]
enum Event {
    /// A new message comes.
    Arrives,
    /// The folder is numbered anew: every message has another id, and all are read again.
    Renumbered,
    /// The first `n` that wait have their turn; `true`: the computer stops before it is written.
    Runs(usize, bool),
    /// The same, and the user changes the rule after the messages were looked at: from moving to flagging, or the other way.
    RunsWhileEdited(usize),
    /// Another computer or the user puts a sorted message into the Inbox again.
    PutBack(usize),
    Off,
    On,
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        4 => Just(Event::Arrives),
        2 => Just(Event::Renumbered),
        4 => (1_usize..4, any::<bool>()).prop_map(|(n, stops)| Event::Runs(n, stops)),
        2 => (1_usize..4).prop_map(Event::RunsWhileEdited),
        2 => (0_usize..8).prop_map(Event::PutBack),
        1 => Just(Event::Off),
        1 => Just(Event::On),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever happens, no message has two turns, mail from before the rule has none, and what is done is what the rule says then.
    #[test]
    fn no_history_runs_a_rule_twice(events in proptest::collection::vec(event(), 1..24)) {
        let mut bench = Bench::at("imap");
        let mut turn = 0;
        let mut all: Vec<(String, i64)> = Vec::new();
        for old in 0..2 {
            let received = NOW - HOUR * (old + 1);
            all.push((format!("old{old}"), received));
            bench.arrives(message(&format!("0-old{old}"), &format!("old{old}"), received));
        }
        let rule = bench.save(false, "Here", "x");
        let mut turns: HashMap<String, u32> = HashMap::new();
        let (mut is_on, mut moves) = (true, true);
        // Those that came while the rule was off are nobody's to sort.
        let mut skipped: HashSet<String> = HashSet::new();
        for event in events {
            match event {
                Event::Arrives => {
                    let subject = format!("m{}", all.len());
                    let received = NOW + i64::try_from(all.len()).unwrap() * 60_000;
                    if !is_on { skipped.insert(subject.clone()); }
                    bench.arrives(message(&format!("{turn}-{subject}"), &subject, received));
                    all.push((subject, received));
                }
                Event::Renumbered => {
                    turn += 1;
                    let ids = bench.db(|db| db.all("SELECT server_id, folder_id, subject FROM messages", [], |row|
                        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))));
                    for (id, folder, _) in &ids {
                        let gone = MessageChange::Remove(id.parse().unwrap());
                        bench.page(FolderId::from_raw(*folder).unwrap(), vec![gone]);
                    }
                    for (_, _, subject) in ids {
                        let received = all.iter().find(|(name, _)| *name == subject).unwrap().1;
                        bench.arrives(message(&format!("{turn}-{subject}"), &subject, received));
                    }
                }
                Event::Runs(most, stops) => {
                    let waiting: Vec<String> = bench.waiting().into_iter().take(most).collect();
                    if stops || waiting.is_empty() {
                        continue;
                    }
                    for id in &waiting {
                        let subject = id.split_once('-').unwrap().1.to_owned();
                        *turns.entry(subject).or_default() += 1;
                    }
                    let ids: Vec<&str> = waiting.iter().map(String::as_str).collect();
                    bench.did(rule, &ids);
                    for id in &ids {
                        let folder = bench.folder_of(id);
                        prop_assert_eq!(folder == bench.travel, moves && is_on, "{} is in the wrong place", id);
                    }
                }
                Event::RunsWhileEdited(most) => {
                    let waiting: Vec<String> = bench.waiting().into_iter().take(most).collect();
                    let account = bench.account;
                    let seen = bench.db(|db| sorting(db, account));
                    let messages: Vec<MessageId> = waiting.iter().map(|id| bench.id(id)).collect();
                    let old = [RuleDoes {
                        rule,
                        actions: mail_actions(&bench.list()[0].rule).unwrap(),
                        messages: messages.clone(),
                    }];
                    let look = bench.look(&messages);
                    moves = !moves;
                    let actions = if moves { bench.moves() } else { vec![RuleAction::Flag] };
                    let other = super::tests::rule("Here", "x", actions);
                    bench.db(|db| save(db, account, Some(rule), false, other, at(NOW)));
                    let done = bench.db(|db| did(db, account, &seen, &old, &[], &look, at(NOW)));
                    // Without a rule that sorts there was nothing to be done by an old one.
                    prop_assert_eq!(done.is_none(), is_on);
                    if is_on {
                        let left = bench.waiting();
                        prop_assert!(waiting.iter().all(|id| left.contains(id)), "a message lost its turn");
                    }
                    for id in &waiting {
                        prop_assert_eq!(bench.folder_of(id), bench.inbox, "{} was moved by what the rule said before", id);
                    }
                }
                Event::PutBack(which) => {
                    if let Some((subject, received)) = all.get(which).cloned() {
                        bench.arrives(message(&format!("{turn}-{subject}"), &subject, received));
                    }
                }
                Event::Off if is_on => { bench.switch(rule, false); is_on = false; }
                Event::On if !is_on => { bench.switch(rule, true); is_on = true; }
                Event::Off | Event::On => {}
            }
        }
        for (subject, count) in &turns {
            prop_assert_eq!(*count, 1, "{} had {} turns", subject, count);
            prop_assert!(!subject.starts_with("old"), "old mail was sorted");
            prop_assert!(!skipped.contains(subject), "{} came while it was off", subject);
        }
        // And what is new did wait: the last run of all gets everything that is left.
        if is_on {
            let left: Vec<String> = bench.waiting();
            for (subject, _) in &all {
                let is_new = !subject.starts_with("old") && !skipped.contains(subject);
                let waits = left.iter().any(|id| id.ends_with(&format!("-{subject}")));
                prop_assert!(!is_new || waits || turns.contains_key(subject) || skipped.len() < all.len());
            }
        }
    }
}

#[tokio::test]
async fn the_store_keeps_it_all() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_owned()).await.unwrap();
    let account = store
        .call(|connection, _| Ok(add_account(connection, 1).id))
        .await
        .unwrap();
    assert_eq!(
        store.rule_account(account).await.unwrap(),
        RuleAccount::default()
    );
    store.rule_warning_seen(account).await.unwrap();
    let new = rule("Flags", "x", vec![RuleAction::Flag]);
    let id = store
        .save_rule(account, None, true, new, at(NOW))
        .await
        .unwrap();
    let id = kept(id);
    store.rule_begins(id, vec!["a".to_owned()]).await.unwrap();
    // Only what was there before the first try counts.
    store.rule_begins(id, vec!["b".to_owned()]).await.unwrap();
    let Some(RuleWork::Create {
        before, version, ..
    }) = store.next_rule_work(account, at(NOW)).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(before, Some(vec!["a".to_owned()]));
    let mut made = there("r", "Flags", "x", "travel");
    made.rule = rule("Flags", "x", vec![RuleAction::Flag]);
    let done = RuleSent::Done(boxed(made.clone()));
    assert!(store.rule_sent(id, version, done).await.unwrap());
    store
        .rules_listed(account, vec![made], at(NOW))
        .await
        .unwrap();
    assert!(store.delete_rule(id, at(NOW + 5)).await.unwrap());
    assert!(!store.delete_rule(id, at(NOW + 9)).await.unwrap());
    assert_eq!(store.rules(account).await.unwrap(), []);
    assert!(store.bring_rule_back(id).await.unwrap());
    assert!(!store.bring_rule_back(id).await.unwrap());
    let known = store.rule_account(account).await.unwrap();
    assert!(known.is_warned && known.read_at == Some(at(NOW)));
    let second = rule("Second", "y", vec![RuleAction::Flag]);
    let second = store
        .save_rule(account, None, false, second, at(NOW))
        .await
        .unwrap();
    let second = kept(second);
    assert!(!store.move_rule(second, 0).await.unwrap());
    assert_eq!(store.rules(account).await.unwrap().len(), 2);
    assert_eq!(
        store.rule(second).await.unwrap().unwrap().rule.name,
        "Second"
    );
    // Nobody writes over a version they did not see.
    let version = store.rule(second).await.unwrap().unwrap().version;
    let save = async |seen, word: &str| {
        let rule = rule("Second", word, vec![RuleAction::Flag]);
        let saved = store.save_rule(account, Some(seen), false, rule, at(NOW));
        saved.await.unwrap()
    };
    assert_eq!(save((second, version), "a").await, RuleSaved::Kept(second));
    assert_eq!(
        save((second, version), "b").await,
        RuleSaved::ChangedElsewhere
    );
    let now = store.rule(second).await.unwrap().unwrap();
    assert_eq!(now.problem, Some(RuleProblem::ChangedElsewhere));
    assert_eq!(now.rule.tests, words("a"));
    let nobody = RuleId::from_raw(99).unwrap();
    assert_eq!(save((nobody, 0), "c").await, RuleSaved::Gone);
    let (mail, later) = store.rule_mail(account, 10, at(NOW)).await.unwrap();
    assert!(mail.is_empty() && later.is_none());
    store
        .rules_ordered(account, vec!["r".to_owned()])
        .await
        .unwrap();
}

/// A page is not the only way a new message gets here: in a mailbox with labels it comes with its places, the server can be asked for one
/// nobody knew, and a search can find it before its folder is read.
#[test]
fn new_mail_waits_whichever_way_it_comes() {
    let mut bench = Bench::at("gmail");
    bench.save(false, "Here", "x");
    let account = bench.account;
    let places = |places: &[Place]| Whereabouts::Places(places.iter().copied().collect());
    let upsert = |id: &str, place| MailboxChange::Upsert {
        message: Box::new(message(id, "x", NOW)),
        internet_id: None,
        place,
    };
    let page = MailboxPage {
        changes: vec![
            upsert("new", places(&[Place::Inbox])),
            upsert("archived", places(&[])),
        ],
        cursor: DeltaCursor::Done("c".parse().unwrap()),
    };
    crate::mailbox_sync::apply(&mut bench.connection, path(), account, page, at(NOW)).unwrap();
    assert_eq!(bench.waiting(), ["new"]);
    for (id, place) in [
        ("asked", places(&[Place::Inbox])),
        ("sent", places(&[Place::Sent])),
    ] {
        let answer = queue::Answer::There(Box::new(message(id, "x", NOW)), place);
        let mut touched = Touched::default();
        let id = id.parse().unwrap();
        bench.db(|db| queue::learn(db, account, &id, &answer, at(NOW), &mut touched));
    }
    assert_eq!(bench.waiting(), ["new", "asked"]);
}

#[test]
fn in_another_mailbox_the_rules_of_this_computer_stay_and_leave_its_old_mail_alone() {
    let mut bench = Bench::at("imap");
    let here = bench.save(false, "Here", "x");
    bench.save(true, "There", "y");
    bench.arrives(message("a", "x", NOW));
    bench.did(here, &["a"]);
    let account = bench.account;
    let later = NOW + 400 * DAY;
    bench.db(|db| {
        crate::mailbox::leave(db, account, &crate::Losses::default(), true)?;
        // `leave` takes the time of the clock.
        of_another_mailbox(db, &account.to_string(), at(later))
    });
    let kept = bench.list();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (kept[0].id, kept[0].problem, kept[0].is_on),
        (here, Some(RuleProblem::FolderGone), true)
    );
    let marks = "SELECT count(*) FROM rule_marks";
    let marks = bench.connection.query_row(marks, [], |row| row.get(0));
    assert_eq!(marks, Ok(0));
    let folders = vec![remote_folder("new", FolderRole::Inbox)];
    let inbox = add_folders(&mut bench.connection, account, folders)[0];
    let mails = [("old", later - 1), ("new", later)];
    let mails = mails.map(|(id, received)| MessageChange::Upsert(message(id, "x", received)));
    bench.page(inbox, mails.to_vec());
    assert_eq!(bench.waiting(), ["new"]);
}

#[tokio::test]
async fn new_mail_a_search_finds_first_waits_too() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_owned()).await.unwrap();
    let account = store
        .call(|connection, path| {
            let account = add_account(connection, 1).id;
            let page = FolderPage {
                changes: vec![FolderChange::Upsert(remote_folder(
                    "inbox",
                    FolderRole::Inbox,
                ))],
                cursor: DeltaCursor::Done("f".parse().unwrap()),
            };
            folders::apply(connection, path, account, page, at(NOW)).map(|_| account)
        })
        .await
        .unwrap();
    let new = rule("Flags", "x", vec![RuleAction::Flag]);
    store
        .save_rule(account, None, false, new, at(NOW))
        .await
        .unwrap();
    for (id, received) in [("new", NOW), ("old", NOW - 400 * DAY)] {
        let found = message(id, "x", received);
        let kept = store.keep_found_message(account, "inbox".parse().unwrap(), found);
        kept.await.unwrap().unwrap();
    }
    let (mail, _) = store.rule_mail(account, 10, at(NOW)).await.unwrap();
    let ids: Vec<&str> = mail.iter().map(|mail| mail.server_id.as_str()).collect();
    assert_eq!(ids, ["new"]);
}

#[tokio::test]
async fn a_message_can_be_looked_at_later() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_owned()).await.unwrap();
    let account = store
        .call(|connection, _| Ok(add_account(connection, 1).id))
        .await
        .unwrap();
    store
        .call(move |connection, path| {
            let page = FolderPage {
                changes: vec![FolderChange::Upsert(remote_folder(
                    "inbox",
                    FolderRole::Inbox,
                ))],
                cursor: DeltaCursor::Done("f".parse().unwrap()),
            };
            folders::apply(connection, path, account, page, at(NOW)).map(|_| ())
        })
        .await
        .unwrap();
    let new = rule("Flags", "x", vec![RuleAction::Flag]);
    let rule_id = store.save_rule(account, None, false, new, at(NOW)).await;
    let rule_id = kept(rule_id.unwrap());
    store
        .call(move |connection, path| {
            let inbox = folders::list(connection, path, account)?[0].id;
            let page = MessagePage {
                changes: vec![MessageChange::Upsert(message("a", "Hello", NOW))],
                cursor: DeltaCursor::Done("c".parse().unwrap()),
            };
            messages::apply(connection, path, inbox, page, at(NOW)).map(|_| ())
        })
        .await
        .unwrap();
    let (mail, _) = store.rule_mail(account, 10, at(NOW)).await.unwrap();
    let one = &mail[0];
    assert!(one.is_in_inbox && one.tries == 0 && one.subject.as_str() == "Hello");
    assert_eq!(one.to.len(), 1);
    assert!(!format!("{one:?}").contains("Hello"));
    store
        .rule_mail_later(one.id, true, at(NOW + 9))
        .await
        .unwrap();
    let (none, later) = store.rule_mail(account, 10, at(NOW)).await.unwrap();
    assert_eq!((none.len(), later), (0, Some(at(NOW + 9))));
    let (mail, later) = store.rule_mail(account, 10, at(NOW + 9)).await.unwrap();
    assert_eq!((mail[0].tries, later), (1, None));
    let inbox = store.inbox_for_rules(account).await.unwrap();
    assert_eq!(inbox, [mail[0].id]);
    assert_eq!(store.mails_for_rules(inbox.clone()).await.unwrap().len(), 1);
    let does = vec![RuleDoes {
        rule: rule_id,
        actions: vec![MailAction::Flag(my_mail_model::FlagChange::Set)],
        messages: inbox.clone(),
    }];
    let stamp = store.rule(rule_id).await.unwrap().unwrap().stamp();
    let mut look = RuleLook {
        addresses: store.account_addresses(account).await.unwrap(),
        mails: mail,
    };
    let touched = store
        .rules_did(
            account,
            vec![stamp],
            does.clone(),
            Vec::new(),
            look.clone(),
            at(NOW),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(touched.messages.len(), 1);
    assert!(
        store
            .rules_did(
                account,
                vec![stamp],
                does,
                Vec::new(),
                look.clone(),
                at(NOW)
            )
            .await
            .unwrap()
            .unwrap()
            .is_empty()
    );
    let read = async |look| {
        let actions = vec![MailAction::Read(true)];
        let ran = store.run_rule(stamp, look, actions, at(NOW)).await;
        ran.unwrap()
    };
    let ran = read(look.clone()).await;
    assert_eq!(ran, RuleRun::LookAgain(inbox.clone()), "it is flagged now");
    look.mails = store.mails_for_rules(inbox).await.unwrap();
    let ran = read(look).await;
    assert_eq!(ran, RuleRun::Done(Box::default()), "it was read already");
}

/// Review: every kind of action, at every kind of account, after every kind of change.
#[test]
fn review_no_action_follows_an_old_look() {
    for access in ["", "gmail", "imap"] {
        for which in 0..5 {
            for change in 0..5 {
                let mut bench = if access.is_empty() {
                    Bench::new()
                } else {
                    Bench::at(access)
                };
                let rule = bench.save(false, "Here", "x");
                bench.arrives(message("a", "x", NOW));
                let (account, id, travel) = (bench.account, bench.id("a"), bench.travel);
                let action = match which {
                    0 => MailAction::Delete,
                    1 => MailAction::MoveTo(travel),
                    2 => MailAction::Flag(my_mail_model::FlagChange::Set),
                    3 => MailAction::Read(true),
                    _ => MailAction::Categories {
                        add: vec![CategoryName::new("Rule").unwrap()],
                        remove: vec![],
                    },
                };
                let stamps = bench.db(|db| sorting(db, account));
                let look = bench.look(&[id]);
                let inbox = bench.inbox;
                let mut now = message("a", "x", NOW);
                match change {
                    0 => {
                        let add = vec![CategoryName::new("Keep").unwrap()];
                        let keep = MailAction::Categories {
                            add,
                            remove: vec![],
                        };
                        bench.db(|db| rule_step(db, &[id], &[keep], None, at(NOW)));
                    }
                    1 => now.importance = Importance::High,
                    2 => now.has_attachments = true,
                    3 => now.categories = vec![CategoryName::new("Keep").unwrap()],
                    _ => now.subject = Subject::new("other"),
                }
                if change > 0 {
                    bench.page(inbox, vec![MessageChange::Upsert(now)]);
                }
                let before = bench.look(&[id]);
                let does = [RuleDoes {
                    rule,
                    actions: vec![action.clone()],
                    messages: vec![id],
                }];
                let done = bench.db(|db| did(db, account, &stamps, &does, &[], &look, at(NOW)));
                let what = format!("{access} action {which} change {change}");
                assert!(done.unwrap().is_empty(), "{what}");
                let ran = bench
                    .db(|db| run(db, stamps[0], &look, std::slice::from_ref(&action), at(NOW)));
                assert_eq!(ran, RuleRun::LookAgain(vec![id]), "{what}");
                assert_eq!(bench.look(&[id]), before, "{what}");
                assert_eq!(bench.waiting(), ["a"], "{what}");
                // By what is known now it is done, once.
                let done = bench.db(|db| did(db, account, &stamps, &does, &[], &before, at(NOW)));
                assert!(done.is_some(), "{what}");
                assert_eq!(bench.waiting(), Vec::<String>::new(), "{what}");
            }
        }
    }
}
