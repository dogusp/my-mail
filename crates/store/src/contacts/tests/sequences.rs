//! Whatever happens to a change, and in whatever order, somebody is saved once and a group made once. Every sequence of answers,
//! failures, decisions, losses and restarts up to [`LENGTH`] steps is gone through, as for calendars.
//!
//! The server here is a blind one: what is asked as something new it does, however often. Only what is asked as something that may
//! have been done is looked for first. So the count of what it did says whether the store ever took the one for the other.

use std::collections::BTreeSet;

use my_mail_model::{
    ContactCall, ContactNews, ContactOutcome, ContactRecord, ContactSaved, ContactWish,
    ContactWork, GroupRecord, ItemChangeId, Kept, StoredContact, Timestamp,
};

use super::cases::break_files;
use super::world::{Kind, LATER, World, card, id, moment, page};
use crate::calendars::changes::MOST_TRIES;
use crate::{
    AskedItem, ItemCall, ItemEnd, ItemOutcome, ItemState, ItemsAdded, NewItemChange, WaitingItem,
};

/// So many steps, before what is left is brought to its end, which takes some more.
const LENGTH: usize = 4;
/// Later than everything: whatever waits for its time is due.
const LATE: i64 = 9_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    New,
    NewGroup,
    Changed,
    Deleted,
}

/// What becomes of the call when the server is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// It does it, and says so.
    Done,
    /// The connection is lost, before or after it did it.
    Lost { is_done: bool },
    /// my-mail dies, before or after it did it.
    Died { is_done: bool },
    /// It answers with an error until the change is given up. The first time it did it, or never.
    GivenUp { is_done: bool },
    /// It says no, which proves nothing about an earlier time.
    Refused,
    /// It says that somebody changed the contact meanwhile, or asks something else.
    Asks,
    /// It says that the contact is not there.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Ask(Then),
    /// The user has another call take its place.
    Replace,
    /// The same, with nothing kept of the contact at hand.
    ReplaceWithoutWords,
    Retry,
    LetGo,
    Undo,
    Restart,
    /// The files with what is kept break.
    Break,
    /// The texts are gone from the database.
    Forget,
    /// A list of the server is read.
    Read,
}

const STEPS: [Step; 19] = [
    Step::Ask(Then::Done),
    Step::Ask(Then::Lost { is_done: false }),
    Step::Ask(Then::Lost { is_done: true }),
    Step::Ask(Then::Died { is_done: false }),
    Step::Ask(Then::Died { is_done: true }),
    Step::Ask(Then::GivenUp { is_done: false }),
    Step::Ask(Then::GivenUp { is_done: true }),
    Step::Ask(Then::Refused),
    Step::Ask(Then::Asks),
    Step::Ask(Then::Gone),
    Step::Replace,
    Step::ReplaceWithoutWords,
    Step::Retry,
    Step::LetGo,
    Step::Undo,
    Step::Restart,
    Step::Break,
    Step::Forget,
    Step::Read,
];

/// A change, the server it is asked of, and what is known to have been handed out.
struct Course {
    world: World,
    what: What,
    call: ItemCall,
    is_done: bool,
    times: u32,
    is_handed_out: bool,
    /// The user took it back or let it go.
    is_dropped: bool,
    texts: u32,
    /// When the change is asked for and answered.
    now: i64,
}

impl Course {
    async fn new(what: What) -> Self {
        let mut world = World::new(&[Kind::Items]).await;
        let work = match what {
            What::New => ContactWork::Create {
                key: world.key(),
                card: Box::new(card("Ann Lee", &[], "")),
                groups: Vec::new(),
            },
            What::NewGroup => ContactWork::CreateGroup {
                key: world.key(),
                name: "board".to_owned(),
                members: Vec::new(),
            },
            What::Changed => ContactWork::Change {
                id: id("ann"),
                wish: Box::new(ContactWish {
                    name: Some(card("Ann Fox", &[], "").name),
                    ..ContactWish::default()
                }),
            },
            What::Deleted => ContactWork::Delete { id: id("ann") },
        };
        let call = ItemCall::Contact(ContactCall {
            place: id("main"),
            work,
            at: world.tick(),
        });
        Self {
            world,
            what,
            call,
            is_done: false,
            times: 0,
            is_handed_out: false,
            is_dropped: false,
            texts: 0,
            now: LATE,
        }
    }

    const fn is_something_new(&self) -> bool {
        matches!(self.what, What::New | What::NewGroup)
    }

    /// From the beginning, in the same database: with a time for Undo, or without.
    async fn begin(&mut self, is_held: bool) {
        let clean = self.world.store.step(|db| {
            for table in [
                "item_changes",
                "handed_out",
                "item_notices",
                "contacts",
                "contact_groups",
                "contact_deletions",
            ] {
                db.run(&format!("DELETE FROM {table}"), [])?;
            }
            Ok(())
        });
        clean.await.unwrap();
        self.world.store.drop_loose_contents().await.unwrap();
        (self.is_done, self.is_handed_out, self.is_dropped) = (false, false, false);
        self.times = 0;
        // The end of the way before was later. With its time no standing would ever be the same as another one, and none left out.
        self.now = LATE;
        self.read().await;
        let change = NewItemChange {
            account: self.world.accounts[0],
            call: self.call.clone(),
            kept: (!self.is_something_new()).then(|| self.kept()),
        };
        let until = is_held.then(|| moment(LATE - 1));
        let added = self.world.store.add_item_changes(vec![change], until);
        assert!(matches!(added.await.unwrap(), ItemsAdded::Step(_)));
    }

    /// A text that is a file, though it is small, and one that was never there before.
    fn kept(&mut self) -> Kept {
        self.texts += 1;
        Kept::new(format!("\0{}", self.texts))
    }

    /// What the server has now of what the change is about.
    fn news(&mut self) -> Vec<ContactNews> {
        let kept = self.kept();
        let person = |name: &str, called: &str| {
            let card = card(called, &[], "");
            ContactNews::Contact(Box::new(StoredContact {
                contact: ContactRecord {
                    id: id(name),
                    uid: None,
                    shown_name: card.shown_name(),
                    card,
                    groups: Vec::new(),
                    is_favourite: false,
                    in_part: Vec::new(),
                    more: Vec::new(),
                    written_at: None,
                },
                kept,
            }))
        };
        match (self.what, self.is_done) {
            (What::New | What::NewGroup, false) => Vec::new(),
            (What::New, true) => vec![person("made", "Ann Lee")],
            (What::NewGroup, true) => vec![ContactNews::Group(Box::new(GroupRecord {
                id: id("made"),
                name: "board".to_owned(),
                members: None,
            }))],
            (What::Changed, true) => vec![person("ann", "Ann Fox")],
            (What::Deleted, true) => vec![ContactNews::Removed(id("ann"))],
            (What::Changed | What::Deleted, false) => vec![person("ann", "Ann Lee")],
        }
    }

    async fn read(&mut self) {
        self.read_at(moment(1)).await;
    }

    async fn read_at(&mut self, now: Timestamp) {
        let news = page(self.news(), "d0".to_owned(), false, false);
        let place = self.world.store.contact_places().await.unwrap()[0].id;
        let put = self.world.store.apply_contact_page(place, news, now);
        assert!(put.await.unwrap());
    }

    async fn waiting(&self) -> Option<WaitingItem> {
        let mut waiting = self.world.store.waiting_items().await.unwrap();
        assert!(waiting.len() < 2);
        waiting.pop()
    }

    /// Hands the change out, when it is its turn. **What it is handed out as is the whole question.**
    async fn hand_out(&mut self) -> Option<(ItemChangeId, AskedItem)> {
        let store = self.world.store.clone();
        let due = store
            .contact_changes_to_ask(moment(self.now))
            .await
            .unwrap()
            .pop()?;
        let asked = store
            .ask_item_change(due.id, moment(self.now))
            .await
            .unwrap()?;
        let is_new = !self.is_handed_out;
        assert_eq!(asked.last_at.is_none(), is_new, "asked as something new");
        assert_eq!(due.is_open, !is_new);
        self.is_handed_out = true;
        Some((due.id, asked))
    }

    async fn ask(&mut self, then: Then) {
        let store = self.world.store.clone();
        let mut rounds = 0;
        while let Some((change, asked)) = self.hand_out().await {
            let is_done = match then {
                Then::Done => true,
                Then::Lost { is_done } | Then::Died { is_done } => is_done,
                Then::GivenUp { is_done } => is_done && rounds == 0,
                Then::Refused | Then::Asks | Then::Gone => false,
            };
            if is_done && (asked.last_at.is_none() || !self.is_done) {
                self.is_done = true;
                self.times += 1;
            }
            let outcome = match then {
                Then::Done => ContactOutcome::Done(ContactSaved {
                    news: self.news(),
                    is_as_wished: true,
                    missing: Vec::new(),
                }),
                Then::Lost { .. } => {
                    let again = store.item_change_again(change, moment(0), None, false);
                    assert_eq!(again.await.unwrap(), Some(ItemState::Ready));
                    break;
                }
                Then::Died { .. } => {
                    let after = store.contact_changes_after_start(self.world.accounts[0]);
                    assert_eq!(after.await.unwrap(), 1);
                    break;
                }
                Then::GivenUp { .. } => {
                    rounds += 1;
                    let why = Some("500".to_owned());
                    let again = store.item_change_again(change, moment(0), why, true);
                    if again.await.unwrap() == Some(ItemState::Ready) {
                        assert!(rounds < MOST_TRIES);
                        continue;
                    }
                    break;
                }
                Then::Refused => {
                    let failed = store.item_change_failed(change, "refused".to_owned());
                    failed.await.unwrap();
                    break;
                }
                Then::Asks | Then::Gone if self.is_something_new() => {
                    let question = store.item_change_question(change, "which".to_owned());
                    question.await.unwrap();
                    break;
                }
                Then::Asks => ContactOutcome::ChangedElsewhere {
                    news: self.news(),
                    fields: Vec::new(),
                },
                Then::Gone => {
                    // To a deletion that is as good as done.
                    self.is_done |= self.what == What::Deleted;
                    ContactOutcome::Gone
                }
            };
            let outcome = ItemOutcome::Contact(outcome);
            let end = store.item_change_done(change, outcome, None, moment(self.now));
            assert_ne!(end.await.unwrap(), ItemEnd::Unknown);
            break;
        }
    }

    async fn replace(&mut self, has_words: bool) {
        let Some(one) = self.waiting().await else {
            return;
        };
        let kept = (has_words && !self.is_something_new()).then(|| self.kept());
        let store = self.world.store.clone();
        let is_replaced = store.replace_item_change(one.id, self.call.clone(), kept);
        let is_stopped = matches!(one.state, ItemState::Question | ItemState::Failed);
        assert_eq!(is_replaced.await.unwrap(), is_stopped);
    }

    async fn take(&mut self, step: Step) {
        let store = self.world.store.clone();
        let waiting = self.waiting().await;
        match (step, waiting) {
            (Step::Ask(then), _) => self.ask(then).await,
            (Step::Replace, _) => self.replace(true).await,
            (Step::ReplaceWithoutWords, _) => self.replace(false).await,
            (Step::Retry, Some(one)) => store.retry_item_change(one.id).await.unwrap(),
            (Step::LetGo, Some(one)) => {
                self.is_dropped |= store.let_item_change_go(one.id).await.unwrap();
            }
            (Step::Undo, Some(one)) => {
                if store.undo_item_step(one.step).await.unwrap() {
                    assert!(!self.is_handed_out, "nobody can take back what was asked");
                    self.is_dropped = true;
                }
            }
            (Step::Restart, _) => {
                let account = self.world.accounts[0];
                store.contact_changes_after_start(account).await.unwrap();
            }
            // Of a group nothing is kept.
            (Step::Break, _) if self.what == What::NewGroup => {}
            (Step::Break, _) => break_files(&self.world),
            (Step::Forget, _) => {
                let forget = store.step(|db| db.run("DELETE FROM change_kept", []));
                forget.await.unwrap();
            }
            (Step::Read, _) => self.read().await,
            (Step::Retry | Step::LetGo | Step::Undo, None) => {}
        }
    }

    /// Everything goes well from here on, and the user wants the change: it ends, and is done.
    async fn bring_to_its_end(&mut self) {
        for _ in 0..12 {
            let Some(one) = self.waiting().await else {
                break;
            };
            if matches!(one.state, ItemState::Question | ItemState::Failed) {
                self.replace(true).await;
            }
            self.ask(Then::Done).await;
            // A deletion of what is not there waits for a list that is late enough to name another id.
            self.now += LATER;
            self.read_at(moment(self.now)).await;
        }
        assert_eq!(self.waiting().await, None, "it never ends");
        assert!(self.is_dropped || self.is_done);
        assert!(self.times <= 1);
        if self.is_something_new() && !self.is_dropped {
            self.is_there_once().await;
        }
    }

    /// What was made is shown once, whatever of its row was there before.
    async fn is_there_once(&self) {
        let store = &self.world.store;
        assert_eq!(self.times, 1);
        let people = store.contact_counts().await.unwrap().all;
        let groups = store.contact_groups().await.unwrap().len();
        let is_group = self.what == What::NewGroup;
        assert_eq!(
            (people, groups),
            (u32::from(!is_group), usize::from(is_group))
        );
    }

    /// All that the next step can depend on.
    async fn standing(&self, is_broken: bool) -> String {
        let rows = self.world.store.step(|db| {
            let texts: Vec<String> = db.all(
                "SELECT json_array(0, file IS NULL, text IS NULL) FROM change_kept UNION ALL \
                 SELECT json_array(1, kept_file IS NULL, kept IS NULL) FROM contact_texts ORDER BY 1",
                [],
                |row| row.get(0),
            )?;
            let changes: Vec<String> = db.all(
                "SELECT json_array(state, began, tries, problem, due_at, retry_at, contact_id IS NULL, \
                    group_id IS NULL) FROM item_changes",
                [],
                |row| row.get(0),
            )?;
            let there: Vec<String> = db.all(
                "SELECT json_array(remote_id, name, to_read, is_hidden, waits, \
                    EXISTS (SELECT 1 FROM contact_texts WHERE contact_id = id)) FROM contacts UNION ALL \
                 SELECT json_array(remote_id, name, record) FROM contact_groups ORDER BY 1",
                [],
                |row| row.get(0),
            )?;
            // How a deletion goes on depends on these.
            let since: Vec<String> = db.all(
                "SELECT json_array(remote_id, at) FROM contact_deletions UNION ALL \
                 SELECT json_array(remote_id, synced_at) FROM contact_places ORDER BY 1",
                [],
                |row| row.get(0),
            )?;
            Ok(format!("{texts:?} {changes:?} {there:?} {since:?}"))
        });
        let kept = rows.await.unwrap();
        let known = (
            self.is_done,
            self.times,
            self.is_handed_out,
            self.is_dropped,
        );
        format!("{known:?} {is_broken} {kept}")
    }
}

/// Goes through everything that can be reached in [`LENGTH`] steps. Two ways that lead to the same standing are followed on once: what
/// comes after it is the same.
async fn go_through(what: What) {
    let mut course = Course::new(what).await;
    let mut seen = BTreeSet::new();
    let mut ways: Vec<(bool, Vec<Step>)> = vec![(false, Vec::new()), (true, Vec::new())];
    for _ in 0..LENGTH {
        let mut next = Vec::new();
        for (is_held, way) in ways {
            for step in STEPS {
                let mut way = way.clone();
                way.push(step);
                course.begin(is_held).await;
                for step in &way {
                    course.take(*step).await;
                }
                assert!(course.times <= 1, "{what:?} {is_held} {way:?}");
                if seen.insert(course.standing(way.contains(&Step::Break)).await) {
                    course.bring_to_its_end().await;
                    next.push((is_held, way));
                }
            }
        }
        ways = next;
    }
    // Fewer, and something was not gone through; many more, and equal ones are not known as such any more: it would take hours.
    assert!(
        (20..2_000).contains(&seen.len()),
        "{what:?}: {}",
        seen.len()
    );
}

#[tokio::test]
async fn a_new_contact_is_made_once() {
    go_through(What::New).await;
}

#[tokio::test]
async fn a_new_group_is_made_once() {
    go_through(What::NewGroup).await;
}

#[tokio::test]
async fn a_contact_is_changed_once() {
    go_through(What::Changed).await;
}

#[tokio::test]
async fn a_contact_is_deleted_once() {
    go_through(What::Deleted).await;
}
