//! Several changes of one contact wait one behind the other, and somebody else writes between any two steps: what they wrote is never
//! gone without a question, and nobody is asked about what they wrote themselves.

use std::collections::BTreeSet;

use my_mail_model::{ContactCard, ContactField, ContactWish, ContactWork};
use proptest::prelude::*;

use super::super::*;
use super::world::{Fate, Kind, Somebody, World, card, email};
use crate::calendars::outcomes::GONE;
use crate::{ItemCall, ItemState, ItemsAdded, fields_changed_elsewhere};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Name,
    Address,
    Notes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    Of(Part),
    Both(Part, Part),
    Delete,
}

#[derive(Debug, Clone, Copy)]
enum Between {
    Elsewhere(Part),
    /// The user wishes the next one of theirs.
    Wish,
    Ask(Fate),
    Round,
    Restart,
}

fn text_of(card: &ContactCard, part: Part) -> String {
    match part {
        Part::Name => card.name.full(),
        Part::Address => card.emails.iter().map(|one| one.address.clone()).collect(),
        Part::Notes => card.notes.clone(),
    }
}

const PARTS: [Part; 3] = [Part::Name, Part::Address, Part::Notes];

const fn part_of(field: ContactField) -> Option<Part> {
    match field {
        ContactField::Name => Some(Part::Name),
        ContactField::Emails => Some(Part::Address),
        ContactField::Notes => Some(Part::Notes),
        _ => None,
    }
}

/// A history of one contact. Everything anybody writes is different from everything else, and whose it is can be read off it.
struct Story {
    world: World,
    person: String,
    wishes: Vec<Wish>,
    number: usize,
    /// What the user saw, or was asked about.
    seen: BTreeSet<String>,
    questions: usize,
}

impl Story {
    async fn new(kind: Kind, is_new: bool, wishes: Vec<Wish>) -> Self {
        let mut world = World::new(&[kind]).await;
        let mut person = String::new();
        if is_new {
            let work = ContactWork::Create {
                key: world.key(),
                card: Box::new(card("Mine 0", &["mine-0@example.com".to_owned()], "m0")),
                groups: Vec::new(),
            };
            world.add(vec![(0, "main", work, None)], false).await;
        } else {
            let mut ann = Somebody::new(0, "Ann Lee", &["ann@example.com"]);
            ann.notes = "a".to_owned();
            person = world.servers[0].add(ann);
            world.sync().await;
        }
        Self {
            world,
            person,
            wishes,
            number: 0,
            seen: BTreeSet::new(),
            questions: 0,
        }
    }

    fn there(&self) -> Option<(String, ContactCard)> {
        let mut all = self.world.servers[0].there.people.iter();
        let (name, one) = all.next()?;
        Some((name.clone(), card(&one.name, &one.emails, &one.notes)))
    }

    async fn on_the_screen(&self) -> Option<OpenContact> {
        let all = self.world.everybody(0).await;
        let one = all.first()?;
        Some(self.world.open(*one).await)
    }

    fn elsewhere(&mut self, part: Part) {
        let Some((name, _)) = self.there() else {
            return;
        };
        self.number += 1;
        let number = self.number;
        self.world.servers[0].change(&name, |one| match part {
            Part::Name => one.name = format!("Theirs {number}"),
            Part::Address => one.emails = vec![format!("theirs-{number}@example.com")],
            Part::Notes => one.notes = format!("t{number}"),
        });
        self.person = name;
    }

    async fn wish(&mut self) {
        if self.wishes.is_empty() {
            return;
        }
        let Some(open) = self.on_the_screen().await else {
            return;
        };
        let next = self.wishes.remove(0);
        for part in PARTS {
            self.seen.insert(text_of(&open.record.card, part));
        }
        self.number += 1;
        let number = self.number;
        let mut wish = ContactWish::default();
        let mut write = |part: Part| match part {
            Part::Name => wish.name = Some(card(&format!("Mine {number}"), &[], "").name),
            Part::Address => wish.emails = Some(vec![email(&format!("mine-{number}@example.com"))]),
            Part::Notes => wish.notes = Some(format!("m{number}")),
        };
        match next {
            Wish::Of(part) => write(part),
            Wish::Both(one, other) => {
                write(one);
                write(other);
            }
            Wish::Delete => {}
        }
        let id = open.record.id.clone();
        let work = if next == Wish::Delete {
            ContactWork::Delete { id }
        } else {
            let wish = Box::new(wish);
            ContactWork::Change { id, wish }
        };
        let added = self
            .world
            .add(vec![(0, "main", work, open.kept)], false)
            .await;
        assert!(matches!(added, ItemsAdded::Step(_)), "{added:?}");
    }

    /// Asks the server, and looks at what became of what others wrote.
    async fn ask(&mut self, fate: Fate) -> bool {
        let before = self.there();
        let has_asked = self.world.ask(0, fate).await;
        let after = self.there().map(|(_, card)| card);
        if let Some((_, before)) = before {
            for part in PARTS {
                let was = text_of(&before, part);
                let is = after.as_ref().map(|card| text_of(card, part));
                let is_theirs = was.starts_with(['T', 't']);
                assert!(
                    is.as_ref() == Some(&was) || !is_theirs || self.seen.contains(&was),
                    "{was} is gone, and nobody was asked"
                );
            }
        }
        self.answer().await;
        has_asked
    }

    /// The user reads the question, sees what is there now, and wants theirs all the same.
    async fn answer(&mut self) {
        for waiting in self.world.store.waiting_items().await.unwrap() {
            if waiting.state != ItemState::Question {
                continue;
            }
            let problem = waiting.problem.clone().unwrap();
            let fields = fields_changed_elsewhere(&problem).unwrap();
            let open = self.on_the_screen().await;
            let now = self.there().map(|(_, card)| card).unwrap();
            let asked = fields.iter().filter_map(|field| part_of(*field));
            let asked: Vec<_> = asked.map(|part| text_of(&now, part)).collect();
            assert!(
                asked.iter().any(|text| text.starts_with(['T', 't'])),
                "asked about their own: {asked:?}"
            );
            self.questions += 1;
            let ItemCall::Contact(call) = &waiting.call else {
                panic!("{:?}", waiting.call)
            };
            let kept = open.as_ref().and_then(|open| open.kept.clone());
            if kept.is_some() {
                self.seen.extend(PARTS.map(|part| text_of(&now, part)));
            } else {
                // A deletion that waits after it hides the contact: the question alone says what it is about.
                self.seen.extend(asked);
            }
            let call = ItemCall::Contact(call.clone());
            let store = &self.world.store;
            assert!(
                store
                    .replace_item_change(waiting.id, call, kept)
                    .await
                    .unwrap()
            );
        }
    }

    async fn step(&mut self, step: Between) {
        match step {
            Between::Elsewhere(part) => self.elsewhere(part),
            Between::Wish => self.wish().await,
            Between::Ask(fate) => {
                self.ask(fate).await;
            }
            Between::Round => {
                self.world.page(0, 0, 3).await;
            }
            Between::Restart => self.world.restart().await,
        }
    }

    async fn end(&mut self) {
        while !self.wishes.is_empty() && self.on_the_screen().await.is_some() {
            self.wish().await;
        }
        for _ in 0..100 {
            if !self.ask(Fate::Fine).await {
                break;
            }
        }
        for waiting in self.world.store.waiting_items().await.unwrap() {
            // They deleted it, and had changed it where a list showed it a second time.
            assert_eq!(self.there(), None, "{waiting:?}");
            assert_eq!(waiting.problem.as_deref(), Some(GONE), "{waiting:?}");
            let store = &self.world.store;
            store.let_item_change_go(waiting.id).await.unwrap();
        }
        assert_eq!(self.world.store.waiting_items().await.unwrap(), []);
        self.world.check().await;
    }
}

fn part() -> impl Strategy<Value = Part> {
    prop_oneof![Just(Part::Name), Just(Part::Address), Just(Part::Notes)]
}

fn wish() -> impl Strategy<Value = Wish> {
    prop_oneof![
        4 => part().prop_map(Wish::Of),
        1 => (part(), part()).prop_map(|(one, other)| Wish::Both(one, other)),
        2 => Just(Wish::Delete),
    ]
}

fn between() -> impl Strategy<Value = Between> {
    let fate = prop_oneof![
        3 => Just(Fate::Fine),
        1 => Just(Fate::LostAnswer),
        1 => Just(Fate::LostRequest),
    ];
    prop_oneof![
        4 => part().prop_map(Between::Elsewhere),
        4 => Just(Between::Wish),
        4 => fate.prop_map(Between::Ask),
        2 => Just(Between::Round),
        1 => Just(Between::Restart),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn what_somebody_else_wrote_is_never_gone_without_a_question(
        kind in prop_oneof![Just(Kind::Names), Just(Kind::Items), Just(Kind::Files)],
        is_new in any::<bool>(),
        wishes in proptest::collection::vec(wish(), 2..4),
        steps in proptest::collection::vec(between(), 1..16),
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let mut story = Story::new(kind, is_new, wishes).await;
            for step in steps {
                story.step(step).await;
            }
            story.end().await;
        });
    }
}

/// The name waits, then the note or everything; the note is changed elsewhere before the first is done.
#[tokio::test]
async fn a_later_change_is_compared_with_what_the_user_saw() {
    for kind in [Kind::Names, Kind::Items, Kind::Files] {
        for later in [Wish::Of(Part::Notes), Wish::Delete] {
            let wishes = vec![Wish::Of(Part::Name), later];
            let mut story = Story::new(kind, false, wishes).await;
            story.wish().await;
            story.wish().await;
            story.elsewhere(Part::Notes);
            story.ask(Fate::Fine).await;
            assert_eq!(story.questions, 0);
            story.ask(Fate::Fine).await;
            assert_eq!(story.questions, 1, "{kind:?} {later:?}");
            story.end().await;
            assert_eq!(story.questions, 1);
        }
    }
}

/// Nobody else wrote: the later one goes through, whatever the first made of the contact.
#[tokio::test]
async fn nobody_is_asked_about_their_own() {
    for is_new in [false, true] {
        let wishes = [
            vec![Wish::Of(Part::Name), Wish::Of(Part::Name), Wish::Delete],
            vec![Wish::Both(Part::Name, Part::Notes), Wish::Of(Part::Notes)],
        ];
        for wishes in wishes {
            let mut story = Story::new(Kind::Files, is_new, wishes).await;
            story.end().await;
            assert_eq!(story.questions, 0);
        }
    }
}

/// Two of the user's own changes of one address wait, somebody else writes it before the first and again after the second was sent and its answer
/// was lost.
#[tokio::test]
async fn an_answer_that_was_lost_hides_nothing_somebody_else_wrote() {
    let wishes = vec![Wish::Of(Part::Address), Wish::Of(Part::Address)];
    let mut story = Story::new(Kind::Names, false, wishes).await;
    for step in [
        Between::Elsewhere(Part::Address),
        Between::Wish,
        Between::Ask(Fate::Fine),
        Between::Ask(Fate::LostAnswer),
        Between::Elsewhere(Part::Address),
        Between::Round,
    ] {
        story.step(step).await;
    }
    story.end().await;
}

/// What an own change hid stays hidden when that change is refused and let go, and when it goes out again by another answer than the one about
/// what somebody else wrote.
#[tokio::test]
async fn what_was_hidden_stays_so_however_the_change_ends() {
    for kind in [Kind::Names, Kind::Items, Kind::Files] {
        for later in [Wish::Of(Part::Name), Wish::Delete] {
            for is_replaced in [false, true] {
                let what = format!("{kind:?} {later:?} replaced {is_replaced}");
                let mut story = Story::new(kind, false, vec![Wish::Of(Part::Name), later]).await;
                story.wish().await;
                story.elsewhere(Part::Name);
                story.step(Between::Round).await;
                story.wish().await;
                let there = &story.world.store;
                let first = there.waiting_items().await.unwrap().remove(0);
                there
                    .item_change_failed(first.id, "no".to_owned())
                    .await
                    .unwrap();
                if is_replaced {
                    let now = there.item_kept(first.id).await.unwrap();
                    let decided = there.replace_item_change(first.id, first.call, now).await;
                    assert!(decided.unwrap(), "{what}");
                } else {
                    let gone = there.let_item_change_go(first.id).await;
                    assert!(gone.unwrap(), "{what}");
                }
                // It looks at every step that theirs is not gone before it was asked about.
                story.end().await;
                assert!(story.questions > 0, "{what}");
            }
        }
    }
}
